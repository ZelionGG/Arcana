use crate::app_state::{save_settings_noticing, AppState};
use crate::gamepad::{send_key, send_text, PadAction};
use crate::{KeyboardAction, KeyboardKey, KeyboardLayout, KeyboardPage, MainWindow};
use i_slint_core::{
    item_tree::{ItemRc, ItemWeak},
    items::TextInput,
    window::WindowInner,
};
use slint::{platform::Key, ComponentHandle, Model, ModelRc, SharedString, VecModel};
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

const COLUMNS: i32 = 10;

fn layout(qwerty: bool, upper: bool, page: KeyboardPage) -> KeyboardLayout {
    use KeyboardAction::*;
    let chars = match page {
        KeyboardPage::Symbols if upper => r##"~`^|\<>$"'{};:#@+=?!⇧%&*()/_-⌫"##,
        KeyboardPage::Symbols => "1234567890@#%&*+-=!?⇧/()[]:._⌫",
        KeyboardPage::Accents => "éèêëàâäçœæîïôöùûüÿñá⇧íóúßãõøå⌫",
        KeyboardPage::Letters if qwerty => "qwertyuiopasdfghjkl;⇧zxcvbnm,⌫",
        KeyboardPage::Letters => "azertyuiopqsdfghjklm⇧wxcvbn,-⌫",
    };
    let mut keys = Vec::new();
    for (i, c) in chars.chars().enumerate() {
        let i = i as i32;
        keys.push(KeyboardKey {
            action: match c {
                '⇧' => Shift,
                '⌫' => Backspace,
                _ => TypeText,
            },
            label: if upper {
                c.to_uppercase().collect::<String>()
            } else {
                c.to_string()
            }
            .into(),
            row: i / COLUMNS,
            column: i % COLUMNS,
            span: 1,
        });
    }
    let row = keys.len() as i32 / COLUMNS;
    let mut column = 0;
    for (action, span) in [
        (Symbols, 1),
        (Accents, 1),
        (Space, 4),
        (Cancel, 2),
        (Confirm, 2),
    ] {
        keys.push(KeyboardKey {
            action,
            row,
            column,
            span,
            ..Default::default()
        });
        column += span;
    }
    KeyboardLayout {
        keys: ModelRc::new(VecModel::from(keys)),
        columns: COLUMNS,
        rows: row + 1,
    }
}

fn neighbor(grid: &KeyboardLayout, index: i32, direction: PadAction) -> Option<i32> {
    let key = grid.keys.row_data(index as usize)?;
    let center = key.column + key.span / 2;
    let (row, column) = match direction {
        PadAction::Left => (key.row, key.column - 1),
        PadAction::Right => (key.row, key.column + key.span),
        PadAction::Up => (key.row - 1, center),
        PadAction::Down => (key.row + 1, center),
        _ => return None,
    };
    grid.keys
        .iter()
        .position(|k| k.row == row && (k.column..k.column + k.span).contains(&column))
        .map(|i| i as i32)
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
    ui.on_keyboard_layout(layout);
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
        ui.set_keyboard_page(KeyboardPage::Letters);
        ui.set_keyboard_selected(COLUMNS + COLUMNS / 2);
        ui.set_keyboard_open(true);
        true
    });
    let weak = ui.as_weak();
    let state = state.clone();
    ui.on_keyboard_press(move |action, text| {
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
        use KeyboardAction::*;
        match action {
            TypeText => send_text(&ui, text),
            Shift => ui.set_keyboard_upper(!ui.get_keyboard_upper()),
            Backspace => send_key(&ui, Key::Backspace),
            Symbols | Accents => {
                let page = if action == Symbols {
                    KeyboardPage::Symbols
                } else {
                    KeyboardPage::Accents
                };
                ui.set_keyboard_page(if ui.get_keyboard_page() == page {
                    KeyboardPage::Letters
                } else {
                    page
                });
            }
            Space => send_text(&ui, " ".into()),
            Cancel | Confirm => {
                let old = original.take().unwrap();
                ui.set_keyboard_open(false);
                if action == Cancel {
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
        }
    });
}

pub(crate) fn handle(ui: &MainWindow, state: &AppState, action: PadAction) {
    use PadAction::*;
    let i = ui.get_keyboard_selected();
    let press = |action| ui.invoke_keyboard_press(action, SharedString::new());
    match action {
        Left | Right | Up | Down => {
            if let Some(next) = neighbor(&ui.get_keyboard_grid(), i, action) {
                ui.set_keyboard_selected(next);
            }
        }
        Confirm => {
            if let Some(key) = ui.get_keyboard_grid().keys.row_data(i as usize) {
                ui.invoke_keyboard_press(key.action, key.label);
            }
        }
        Back => press(KeyboardAction::Cancel),
        Fullscreen => press(KeyboardAction::Confirm),
        Options => press(KeyboardAction::Backspace),
        Favorite => press(KeyboardAction::Space),
        FilterNext => press(KeyboardAction::Shift),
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

#[cfg(test)]
mod tests {
    use super::*;
    use KeyboardPage::*;

    #[test]
    fn layouts_keep_the_same_grid_across_pages_and_case_changes() {
        for (page, qwerty, lower, upper) in [
            (Letters, false, "a", "A"),
            (Letters, true, "q", "Q"),
            (Symbols, false, "1", "~"),
            (Accents, false, "é", "É"),
        ] {
            for (shift, expected) in [(false, lower), (true, upper)] {
                let grid = layout(qwerty, shift, page);
                assert_eq!(grid.keys.row_data(0).unwrap().label, expected);
                for row in 0..grid.rows {
                    let mut column = 0;
                    for key in grid.keys.iter().filter(|k| k.row == row) {
                        assert_eq!(key.column, column);
                        column += key.span;
                    }
                    assert_eq!(column, grid.columns);
                }
            }
        }
    }

    #[test]
    fn wide_keys_cover_their_columns_and_return_to_the_center() {
        use KeyboardAction::*;
        let grid = layout(false, false, KeyboardPage::Letters);
        for (column, (action, center)) in [
            (Symbols, 0),
            (Accents, 1),
            (Space, 4),
            (Space, 4),
            (Space, 4),
            (Space, 4),
            (Cancel, 7),
            (Cancel, 7),
            (Confirm, 9),
            (Confirm, 9),
        ]
        .into_iter()
        .enumerate()
        {
            let from = 2 * grid.columns + column as i32;
            let index = neighbor(&grid, from, PadAction::Down).unwrap();
            assert_eq!(grid.keys.row_data(index as usize).unwrap().action, action);
            assert_eq!(
                neighbor(&grid, index, PadAction::Up),
                Some(2 * grid.columns + center)
            );
            assert_eq!(neighbor(&grid, index, PadAction::Down), None);
        }
    }
}
