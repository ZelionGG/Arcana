use crate::app_state::{save_settings_noticing, AppState};
use crate::gamepad::{send_key, send_text, PadAction};
use crate::MainWindow;
use i_slint_core::{
    item_tree::{ItemRc, ItemWeak},
    items::TextInput,
    window::WindowInner,
};
use slint::{platform::Key, ComponentHandle, Model, ModelRc, SharedString};
use std::cell::RefCell;
use std::rc::Rc;

struct Original {
    field: ItemWeak,
    text: SharedString,
    anchor: i32,
    cursor: i32,
    game: Option<String>,
}

fn focused(ui: &MainWindow) -> Option<ItemRc> {
    WindowInner::from_pub(ui.window())
        .focus_item
        .borrow()
        .upgrade()
}

fn keys(qwerty: bool, upper: bool, page: i32) -> ModelRc<SharedString> {
    let chars = match page {
        1 if upper => r##"~`^|\<>$"'{};:#@+=?!⇧%&*()/_-⌫"##,
        1 => "1234567890@#%&*+-=!?⇧/()[]:._⌫",
        2 => "éèêëàâäçœæîïôöùûüÿñá⇧íóúßãõøå⌫",
        _ if qwerty => "qwertyuiopasdfghjkl;⇧zxcvbnm,⌫",
        _ => "azertyuiopqsdfghjklm⇧wxcvbn,-⌫",
    };
    let mut labels: Vec<SharedString> = chars
        .chars()
        .map(|c| {
            if upper {
                c.to_uppercase().collect::<String>().into()
            } else {
                c.to_string().into()
            }
        })
        .collect();
    labels.resize(35, SharedString::default());
    ModelRc::from(labels.as_slice())
}

fn preview(ui: &MainWindow) -> Option<SharedString> {
    let field = focused(ui)?.downcast::<TextInput>()?;
    let input = field.as_pin_ref();
    let text = input.text();
    let (a, b) = input.selection_anchor_and_cursor();
    let render = |s: &str| {
        if input.is_password() {
            "•".repeat(s.chars().count())
        } else {
            s.replace('\n', "↵")
        }
    };
    let left = render(&text[..a]);
    let right = render(&text[b..]);
    let start = left.char_indices().rev().nth(20).map_or(0, |(i, _)| i);
    let mark = if a == b {
        "│".to_owned()
    } else {
        format!("⟦{}⟧", render(&text[a..b]))
    };
    Some(format!("{}{mark}{right}", &left[start..]).into())
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    ui.on_keyboard_letters(keys);
    let weak = ui.as_weak();
    ui.on_keyboard_preview(move || {
        weak.upgrade()
            .and_then(|ui| preview(&ui))
            .unwrap_or_default()
    });
    let original = Rc::new(RefCell::new(None));
    let session = original.clone();
    let weak = ui.as_weak();
    let app = state.clone();
    ui.on_keyboard_start(move || {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let Some(item) = focused(&ui) else {
            return false;
        };
        let Some(field) = item.downcast::<TextInput>() else {
            return false;
        };
        let input = field.as_pin_ref();
        if !input.enabled() || input.read_only() {
            return false;
        }
        let game = ui
            .get_search_focused()
            .then(|| {
                let st = app.ui();
                st.visible_ids.get(st.selected).cloned()
            })
            .flatten();
        session.replace(Some(Original {
            field: item.downgrade(),
            text: input.text(),
            anchor: input.anchor_position_byte_offset(),
            cursor: input.cursor_position_byte_offset(),
            game,
        }));
        ui.set_keyboard_qwerty(app.shared().settings.keyboard_qwerty);
        ui.set_keyboard_upper(false);
        ui.set_keyboard_page(0);
        ui.set_keyboard_selected(15);
        ui.set_keyboard_open(true);
        true
    });
    let weak = ui.as_weak();
    let state = state.clone();
    ui.on_keyboard_press(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let Some(item) = original
            .borrow()
            .as_ref()
            .and_then(|s| s.field.upgrade())
            .filter(|item| focused(&ui).as_ref() == Some(item))
        else {
            original.take();
            ui.set_keyboard_open(false);
            return;
        };
        match i {
            20 => ui.set_keyboard_upper(!ui.get_keyboard_upper()),
            29 => send_key(&ui, Key::Backspace),
            30 | 31 => ui.set_keyboard_page(if ui.get_keyboard_page() == i - 29 {
                0
            } else {
                i - 29
            }),
            32 => send_text(&ui, " ".into()),
            33 | 34 => {
                let old = original.take().unwrap();
                ui.set_keyboard_open(false);
                if i == 33 {
                    let field = item.downcast::<TextInput>().unwrap();
                    let input = field.as_pin_ref();
                    if input.text() != old.text {
                        input.text.set(old.text);
                        TextInput::FIELD_OFFSETS.edited().apply_pin(input).call(&());
                    }
                    input.set_selection_offsets(
                        &WindowInner::from_pub(ui.window()).window_adapter(),
                        &item,
                        old.anchor,
                        old.cursor,
                    );
                    if let Some(id) = old.game {
                        let index = state.ui().visible_ids.iter().position(|v| *v == id);
                        if let Some(index) = index {
                            ui.invoke_select(index as i32);
                        }
                    }
                }
            }
            _ => {
                let letters = keys(
                    ui.get_keyboard_qwerty(),
                    ui.get_keyboard_upper(),
                    ui.get_keyboard_page(),
                );
                if let Some(text) = letters.row_data(i as usize) {
                    send_text(&ui, text);
                }
            }
        }
    });
}

pub(crate) fn handle(ui: &MainWindow, state: &AppState, action: PadAction) {
    use PadAction::*;
    let i = ui.get_keyboard_selected();
    match action {
        Left if i % 10 != 0 => ui.set_keyboard_selected(i - 1),
        Right if i % 10 != 9 && i < 34 => ui.set_keyboard_selected(i + 1),
        Up if i >= 30 => ui.set_keyboard_selected([20, 21, 24, 27, 29][(i - 30) as usize]),
        Up if i >= 10 => ui.set_keyboard_selected(i - 10),
        Down if i < 20 => ui.set_keyboard_selected(i + 10),
        Down if i < 30 => ui.set_keyboard_selected(match i {
            20 => 30,
            21 => 31,
            22..=25 => 32,
            26..=27 => 33,
            _ => 34,
        }),
        Confirm => ui.invoke_keyboard_press(i),
        Back => ui.invoke_keyboard_press(33),
        Fullscreen => ui.invoke_keyboard_press(34),
        Options => ui.invoke_keyboard_press(29),
        Favorite => ui.invoke_keyboard_press(32),
        FilterNext => ui.invoke_keyboard_press(20),
        FilterPrev => {
            let mut app = state.shared();
            app.settings.keyboard_qwerty = !ui.get_keyboard_qwerty();
            ui.set_keyboard_qwerty(app.settings.keyboard_qwerty);
            save_settings_noticing(ui, &app.settings_path, &app.settings);
        }
        Sort => {
            if let Some(item) = focused(ui) {
                if let Some(field) = item.downcast::<TextInput>() {
                    field
                        .as_pin_ref()
                        .select_all(&WindowInner::from_pub(ui.window()).window_adapter(), &item);
                }
            }
        }
        CursorLeft => send_key(ui, Key::LeftArrow),
        CursorRight => send_key(ui, Key::RightArrow),
        _ => {}
    }
}
