use super::*;
use crate::gamepad::{apply_pad, PadAction};
use crate::test_home::isolated;
use slint::platform::Key;

mod categories;
mod game_menu;
mod keyboard;

fn settle(ui: &MainWindow) {
    advance_ms(16);
    advance_ms(800);
    ui.window().take_snapshot().unwrap();
}

fn press(ui: &MainWindow, k: Key) {
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: k.into() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: k.into() });
    advance_ms(16);
}

#[test]
fn pad_confirmation_never_submits_an_unfocused_panel() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.global::<SheetBridge>()
        .on_save_options(|| panic!("unexpected save"));
    ui.global::<SheetBridge>()
        .on_confirm_add(|| panic!("unexpected add"));
    ui.global::<SettingsBridge>()
        .on_save_settings(|| panic!("unexpected settings save"));
    ui.global::<ArtBridge>()
        .on_save(|| panic!("unexpected artwork save"));
    for mode in [
        AppMode::Options,
        AppMode::Add,
        AppMode::Settings,
        AppMode::Visuals,
    ] {
        ui.set_mode(mode);
        settle(&ui);
        apply_pad(&ui.as_weak(), &state, PadAction::Confirm);
        ui.set_mode(AppMode::Shelf);
        settle(&ui);
    }
}

#[test]
fn pad_back_dismisses_one_layer_at_a_time() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    crate::art_panel::attach(&ui, &state);
    super::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let back = || apply_pad(&ui.as_weak(), &state, PadAction::Back);
    ui.invoke_request_options();
    let sheet = ui.global::<SheetBridge>();
    sheet.invoke_request_remove();
    assert!(sheet.get_delete_ask());
    settle(&ui);
    back();
    assert!(!sheet.get_delete_ask());
    assert_eq!(ui.get_mode(), AppMode::Options);
    settle(&ui);
    apply_pad(&ui.as_weak(), &state, PadAction::Confirm);
    assert!(sheet.get_delete_ask(), "focus returned to Remove");
    settle(&ui);
    apply_pad(&ui.as_weak(), &state, PadAction::Confirm);
    assert!(!sheet.get_delete_ask(), "No is selected by default");
    assert_eq!(ui.get_mode(), AppMode::Options);
    settle(&ui);
    back();
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    settle(&ui);
    ui.set_library_empty(false);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "s".into() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: "s".into() });
    assert!(ui.get_search_open());
    advance_ms(16);
    apply_pad(&ui.as_weak(), &state, PadAction::Favorite);
    apply_pad(&ui.as_weak(), &state, PadAction::Options);
    assert!(state.shared().library.games[0].favorite);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    back();
    assert!(!ui.get_search_open());
    settle(&ui);
    assert!(ui.get_window_focused());
}

#[test]
fn pad_and_keyboard_share_settings_focus_and_pin_priority() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    crate::hidden_lock::attach(&ui, &state);
    crate::settings::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(PadAction::Settings);
    settle(&ui);
    assert_eq!(ui.get_mode(), AppMode::Settings);
    let settings = ui.global::<SettingsBridge>();
    pad(PadAction::Right);
    pad(PadAction::Confirm);
    assert_eq!(settings.get_tab(), 1);
    settle(&ui);
    crate::hidden_lock::open_modal(&ui, &state);
    settle(&ui);
    let pin = ui.global::<HiddenPinBridge>();
    pad(PadAction::FilterNext);
    assert_eq!(settings.get_tab(), 1);
    pad(PadAction::Up);
    pad(PadAction::Confirm);
    assert_eq!(pin.get_digits(), "8");
    pin.set_wait_min(1);
    pad(PadAction::Left);
    pad(PadAction::Confirm);
    assert_eq!(pin.get_pad(), 7);
    assert_eq!(pin.get_digits(), "8");
    pad(PadAction::Back);
    assert!(!pin.get_open());
    assert_eq!(ui.get_mode(), AppMode::Settings);
    press(&ui, Key::RightArrow);
    pad(PadAction::Confirm);
    assert_eq!(settings.get_tab(), 2);
}

#[test]
fn queued_pad_rechecks_focus_and_stop_can_be_cancelled() {
    use crate::gamepad::{dispatch_queued_pad, set_game_running, set_window_active};
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    crate::play::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_search_open(true);
    ui.set_current_running(true);
    ui.set_confirm_stop(true);
    let deliver = || dispatch_queued_pad(&ui.as_weak(), &state.shared, PadAction::Back);
    set_window_active(false);
    deliver();
    assert!(ui.get_confirm_stop());
    set_window_active(true);
    set_game_running(true);
    deliver();
    assert!(ui.get_confirm_stop());
    set_game_running(false);
    deliver();
    assert!(!ui.get_confirm_stop());
    assert!(ui.get_search_open());
}

#[test]
fn typing_in_options_does_not_trigger_shelf_shortcuts() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    crate::art_panel::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_mode(AppMode::Options);
    settle(&ui);
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(PadAction::Down);
    pad(PadAction::Right); // Title spans the row.
    for c in ["s", "f", "o", "v", "q", "e"] {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: c.into() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: c.into() });
    }
    pad(PadAction::Favorite);
    pad(PadAction::Confirm);
    assert!(ui.get_keyboard_open());
    pad(PadAction::CursorLeft);
    pad(PadAction::Confirm);
    assert_eq!(ui.global::<SheetBridge>().get_edit_title(), "sfovqhe");
    pad(PadAction::Back);
    assert_eq!(ui.global::<SheetBridge>().get_edit_title(), "sfovqe");
    press(&ui, Key::DownArrow);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "g".into() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: "g".into() });
    assert_eq!(ui.global::<SheetBridge>().get_edit_path(), "g");
    pad(PadAction::Confirm);
    let path = "/games/été/".repeat(12);
    crate::gamepad::send_text(&ui, path.clone().into());
    ui.invoke_keyboard_press(crate::KeyboardAction::Symbols, SharedString::new());
    pad(PadAction::FilterNext);
    ui.set_keyboard_selected(8);
    pad(PadAction::Confirm);
    assert!(ui.invoke_keyboard_preview().ends_with("été/\"│"));
    pad(PadAction::Options);
    pad(PadAction::Options);
    press(&ui, Key::Return);
    assert!(!ui.get_keyboard_open());
    assert_eq!(
        ui.global::<SheetBridge>().get_edit_path(),
        format!("g{}", path.trim_end_matches('/'))
    );
    assert_eq!(ui.get_mode(), AppMode::Options);
    assert!(!ui.get_search_open());
    assert!(state.shared().library.games[0].favorite);
    pad(PadAction::Back);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    assert_eq!(state.shared().library.games[0].title, "Amber");
}

#[test]
fn returning_to_the_shelf_restores_the_button_that_opened_the_panel() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    crate::art_panel::attach(&ui, &state);
    crate::add_game::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    publish(&ui, &state);
    settle(&ui);
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(PadAction::Down);
    pad(PadAction::Confirm);
    assert_eq!(ui.get_mode(), AppMode::Add);
    settle(&ui);
    pad(PadAction::Back);
    settle(&ui);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    pad(PadAction::Confirm);
    assert_eq!(ui.get_mode(), AppMode::Add);
}

#[test]
fn artwork_shortcut_leaves_the_add_title_alone() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_mode(AppMode::Add);
    settle(&ui);
    let sheet = ui.global::<SheetBridge>();
    for _ in 0..10 {
        press(&ui, Key::Tab);
        if sheet.get_add_editing() {
            break;
        }
    }
    assert!(sheet.get_add_editing());
    apply_pad(&ui.as_weak(), &state, PadAction::Options);
    assert!(!sheet.get_add_art_open());
    assert!(sheet.get_add_editing());
}

#[test]
fn settings_directions_follow_rows_and_columns() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    crate::settings::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(PadAction::Settings);
    let settings = ui.global::<SettingsBridge>();
    for (width, height) in [(1280, 720), (1360, 800)] {
        ui.window().set_size(PhysicalSize::new(width, height));
        settle(&ui);
        let before = settings.get_set_gamepad();
        let language = settings.get_set_language();
        pad(PadAction::Down); // Language
        pad(PadAction::Right); // Open on
        pad(PadAction::Right); // already at the right edge
        pad(PadAction::Down); // Category
        pad(PadAction::Down); // System tray
        let tray = settings.get_set_tray();
        pad(PadAction::Confirm);
        assert_ne!(settings.get_set_tray(), tray);
        pad(PadAction::Confirm);
        pad(PadAction::Up);
        pad(PadAction::Up);
        pad(PadAction::Left);
        press(&ui, Key::DownArrow);
        pad(PadAction::Confirm);
        assert_ne!(settings.get_set_gamepad(), before);
        assert_eq!(settings.get_set_language(), language);
        assert_eq!(settings.get_tab(), 0);
        pad(PadAction::Confirm);
        pad(PadAction::Up);
        pad(PadAction::Up);
    }
}

#[test]
fn options_scroll_to_the_last_field_before_the_footer() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    ui.window().set_size(PhysicalSize::new(1280, 720));
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_mode(AppMode::Options);
    settle(&ui);
    let sheet = ui.global::<SheetBridge>();
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(PadAction::Down);
    pad(PadAction::Down);
    pad(PadAction::Right);
    let count = Rc::new(std::cell::Cell::new(0));
    let calls = count.clone();
    sheet.on_pick_game_exe(move || calls.set(calls.get() + 1));
    pad(PadAction::Confirm);
    assert_eq!(count.get(), 1);
    pad(PadAction::Left);
    for _ in 0..10 {
        pad(PadAction::Down);
        settle(&ui);
    }
    pad(PadAction::Confirm);
    assert!(sheet.get_edit_hidden());
    assert_eq!(ui.get_mode(), AppMode::Options);
}

#[test]
fn pad_vertical_moves_stay_inside_an_open_dropdown() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    crate::settings::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(PadAction::Settings);
    let settings = ui.global::<SettingsBridge>();
    settings.set_set_language(0);
    settle(&ui);
    pad(PadAction::Down);
    pad(PadAction::Confirm);
    settle(&ui);
    pad(PadAction::Right);
    assert_eq!(settings.get_set_language(), 0);
    pad(PadAction::Down);
    assert_eq!(settings.get_set_language(), 1);
    pad(PadAction::Back);
    assert_eq!(ui.get_mode(), AppMode::Settings);
}

#[test]
fn reverse_tab_from_close_reaches_the_footer_without_an_invisible_stop() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    crate::art_panel::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_mode(AppMode::Options);
    settle(&ui);
    press(&ui, Key::Backtab);
    assert!(!ui.get_window_focused());
    apply_pad(&ui.as_weak(), &state, PadAction::Left);
    apply_pad(&ui.as_weak(), &state, PadAction::Confirm);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
}

#[test]
fn the_add_tile_and_the_game_row_are_horizontal_neighbors() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    state
        .shared()
        .library
        .games
        .push(row_game("blue", "Blue", false, ""));
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    publish(&ui, &state);
    settle(&ui);
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    press(&ui, Key::Tab);
    assert!(!ui.get_window_focused());
    pad(PadAction::Left);
    assert!(ui.get_window_focused());
    assert_eq!(ui.get_selected(), 0);
    pad(PadAction::Right);
    assert_eq!(ui.get_selected(), 1);
    pad(PadAction::Right);
    assert!(!ui.get_window_focused());
    press(&ui, Key::LeftArrow);
    assert!(ui.get_window_focused());
    assert_eq!(ui.get_selected(), 1);
    press(&ui, Key::RightArrow);
    assert!(!ui.get_window_focused());
    pad(PadAction::Left);
    pad(PadAction::Left);
    assert_eq!(ui.get_selected(), 0);
}

#[test]
fn holding_a_row_key_repeats_until_release_or_the_last_game() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    for title in ["Blue", "Crimson", "Dune", "Echo", "Frost"] {
        state
            .shared()
            .library
            .games
            .push(row_game(title, title, false, ""));
    }
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    publish(&ui, &state);
    settle(&ui);
    let down = |key: Key| {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: key.into() })
    };
    let up = |key: Key| {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: key.into() })
    };
    down(Key::RightArrow);
    assert_eq!(ui.get_selected(), 1);
    advance_ms(16);
    advance_ms(220);
    assert_eq!(ui.get_selected(), 1);
    advance_ms(160);
    assert_eq!(ui.get_selected(), 2);
    ui.window().dispatch_event(WindowEvent::KeyPressRepeated {
        text: Key::RightArrow.into(),
    });
    assert_eq!(ui.get_selected(), 2);
    advance_ms(150);
    assert_eq!(ui.get_selected(), 3);
    up(Key::RightArrow);
    advance_ms(500);
    assert_eq!(ui.get_selected(), 3);
    down(Key::LeftArrow);
    for _ in 0..10 {
        advance_ms(150);
    }
    up(Key::LeftArrow);
    assert_eq!(ui.get_selected(), 0);
    assert!(ui.get_window_focused());
    press(&ui, Key::RightArrow);
    advance_ms(600);
    assert_eq!(ui.get_selected(), 1);
}

#[test]
fn pad_hold_stops_on_release_focus_loss_and_panel_entry() {
    use crate::gamepad::set_window_active;
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    for title in ["Blue", "Crimson", "Dune", "Echo", "Frost"] {
        state
            .shared()
            .library
            .games
            .push(row_game(title, title, false, ""));
    }
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    set_window_active(true);
    publish(&ui, &state);
    settle(&ui);
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(PadAction::Right);
    advance_ms(16);
    advance_ms(360);
    assert_eq!(ui.get_selected(), 2);
    pad(PadAction::ReleaseRow);
    advance_ms(500);
    assert_eq!(ui.get_selected(), 2);
    pad(PadAction::Right);
    advance_ms(16);
    set_window_active(false);
    advance_ms(400);
    set_window_active(true);
    advance_ms(400);
    assert_eq!(ui.get_selected(), 3);
    pad(PadAction::Left);
    advance_ms(16);
    ui.set_mode(AppMode::Options);
    settle(&ui);
    ui.set_mode(AppMode::Shelf);
    settle(&ui);
    assert_eq!(ui.get_selected(), 2);
}

#[test]
fn long_row_hold_accelerates_and_resets_on_reversal_and_release() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    for i in 0..40 {
        let name = format!("Game {i:02}");
        state
            .shared()
            .library
            .games
            .push(row_game(&name, &name, false, ""));
    }
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    crate::gamepad::set_window_active(true);
    publish(&ui, &state);
    settle(&ui);
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(PadAction::Right);
    advance_ms(16);
    advance_ms(350);
    assert_eq!(ui.get_selected(), 2);
    for expected in 3..=15 {
        advance_ms(90);
        assert_eq!(ui.get_selected(), expected - 1);
        advance_ms(40);
        assert_eq!(ui.get_selected(), expected);
    }
    advance_ms(60);
    assert_eq!(ui.get_selected(), 15);
    advance_ms(3);
    assert_eq!(ui.get_selected(), 16);
    advance_ms(63);
    assert_eq!(ui.get_selected(), 17);
    pad(PadAction::Left);
    assert_eq!(ui.get_selected(), 16);
    advance_ms(150);
    assert_eq!(ui.get_selected(), 16);
    advance_ms(220);
    assert_eq!(ui.get_selected(), 15);
    advance_ms(90);
    assert_eq!(ui.get_selected(), 15);
    pad(PadAction::ReleaseRow);
    advance_ms(500);
    assert_eq!(ui.get_selected(), 15);
    pad(PadAction::Right);
    advance_ms(160);
    assert_eq!(ui.get_selected(), 16);
}

#[test]
fn focus_outline_follows_navigation_without_changing_selection() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    ui.window().set_size(PhysicalSize::new(1280, 720));
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    publish(&ui, &state);
    settle(&ui);
    // The top edge of the selected card gains a dark inner stroke.
    let edge = || ui.window().take_snapshot().unwrap().as_slice()[70 * 1280 + 104];
    let pointer = edge();
    press(&ui, Key::LeftArrow);
    assert!(ui.get_show_focus());
    let keyboard = edge();
    assert_ne!(pointer, keyboard);
    ui.set_show_focus(false);
    assert_eq!(pointer, edge());
    apply_pad(&ui.as_weak(), &state, PadAction::ReleaseRow);
    assert!(!ui.get_show_focus());
    apply_pad(&ui.as_weak(), &state, PadAction::Left);
    assert_eq!(keyboard, edge());
    assert_eq!(ui.get_selected(), 0);
}

#[test]
fn shelf_hints_follow_input_even_when_the_pad_sends_keyboard_events() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    publish(&ui, &state);
    let hints = || {
        advance_ms(16);
        advance_ms(800);
        let frame = ui.window().take_snapshot().unwrap();
        let rows = frame.as_slice().chunks_exact(frame.width() as usize);
        let footer = rows
            .clone()
            .rev()
            .take(40)
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        let filters = rows.take(52).flatten().copied().collect::<Vec<_>>();
        (footer, filters)
    };
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    for lang in ["fr", "en"] {
        slint::select_bundled_translation(lang).unwrap();
        for (width, height) in [(1280, 720), (1360, 800)] {
            ui.window().set_size(PhysicalSize::new(width, height));
            settle(&ui);
            let keyboard = hints();
            pad(PadAction::Back);
            let controller = hints();
            assert!(
                keyboard.0 != controller.0,
                "controller footer {lang} {width}"
            );
            assert!(
                keyboard.1 != controller.1,
                "controller bumpers {lang} {width}"
            );
            pad(PadAction::Down);
            pad(PadAction::Back);
            assert!(hints() == controller);
            press(&ui, Key::Escape);
            assert!(hints() == keyboard);
            pad(PadAction::ReleaseRow);
            assert!(hints() == keyboard);
        }
    }
    use crate::gamepad::{dispatch_queued_pad, set_gamepad, set_window_active};
    set_window_active(false);
    dispatch_queued_pad(&ui.as_weak(), &state.shared, PadAction::Back);
    assert!(!ui.get_pad_hints());
    set_window_active(true);
    dispatch_queued_pad(&ui.as_weak(), &state.shared, PadAction::Back);
    assert!(ui.get_pad_hints());
    set_gamepad(&ui, false);
    assert!(!ui.get_pad_hints());
    dispatch_queued_pad(&ui.as_weak(), &state.shared, PadAction::Back);
    assert!(!ui.get_pad_hints());
}

#[test]
fn language_preview_keeps_the_draft_until_cancel_or_save() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    crate::settings::attach(&ui, &state);
    crate::art_panel::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    slint::select_bundled_translation("en").unwrap();
    state.shared().settings.language = "en".into();
    state.shared().library.games[0].last_played = now_unix().to_string();
    let path = state.shared().settings_path.clone();
    arcana::import::save_settings(&path, &state.shared().settings).unwrap();
    let saved = || arcana::import::load_settings(&path).unwrap().language;
    let sb = ui.global::<SettingsBridge>();
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    for save in [false, true] {
        ui.invoke_request_settings();
        settle(&ui);
        sb.set_set_env("FPS=60".into());
        sb.set_set_startup_category(1);
        pad(PadAction::Down);
        pad(PadAction::Confirm);
        settle(&ui);
        pad(PadAction::Down);
        settle(&ui);
        assert_eq!(sb.get_set_language(), 2);
        assert_eq!(ui.invoke_startup_category_label(0), "Tous");
        assert_eq!(sb.get_startup_category_names().row_data(0).unwrap(), "Tous");
        assert_eq!(sb.get_set_startup_category(), 1);
        assert_eq!(sb.get_set_env(), "FPS=60");
        assert_eq!(ui.get_current_last_played(), "À l'instant");
        assert_eq!(saved(), "en");
        pad(PadAction::Back);
        assert_eq!(ui.get_mode(), AppMode::Settings);
        if save {
            sb.invoke_save_settings();
            assert_eq!(saved(), "fr");
            assert_eq!(state.shared().lang, "fr");
        } else {
            ui.invoke_close_panel();
            assert_eq!(ui.invoke_startup_category_label(0), "All");
            assert_eq!(ui.get_current_last_played(), "Just now");
            assert_eq!(saved(), "en");
        }
        settle(&ui);
    }
}

#[test]
fn filter_chips_resize_when_the_language_changes_in_place() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    ui.window().set_size(PhysicalSize::new(1360, 800));
    publish(&ui, &state);
    ui.set_extra_filters(string_model(&[
        "Launchers".into(),
        "Simulation".into(),
        "Indie".into(),
    ]));
    let chip_width = |lang| {
        ui.set_mode(AppMode::Settings);
        settle(&ui);
        slint::select_bundled_translation(lang).unwrap();
        settle(&ui);
        ui.set_mode(AppMode::Shelf);
        settle(&ui);
        let frame = ui.window().take_snapshot().unwrap();
        // Measure the cream band above the label, clear of the shortcut keys.
        let row = &frame.as_slice()[19 * 1360 + 348..19 * 1360 + 1012];
        row.split(|p| p.r < 225 || p.g < 220 || p.b < 205)
            .map(<[_]>::len)
            .max()
            .unwrap()
    };
    let all = chip_width("en");
    assert!(all > 20);
    assert!(chip_width("fr") > all + 6);
    assert_eq!(chip_width("en"), all);
}

#[test]
fn sort_menu_preserves_selection_and_saves_the_choice() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    state
        .shared()
        .library
        .games
        .push(row_game("a", "A", false, ""));
    super::attach(&ui, &state);
    crate::art_panel::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    publish(&ui, &state);
    settle(&ui);
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(PadAction::Sort);
    settle(&ui);
    assert_eq!(ui.get_mode(), AppMode::Sort);
    pad(PadAction::Down);
    pad(PadAction::Confirm);
    settle(&ui);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    assert_eq!(state.ui().visible_ids, ["a", "amber"]);
    assert_eq!(state.ui().selected, 1);
    let saved = arcana::import::load_settings(&state.shared().settings_path).unwrap();
    assert_eq!(saved.game_sort, GameSort::Title);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "t".into() });
    settle(&ui);
    assert_eq!(ui.get_mode(), AppMode::Sort);
    press(&ui, Key::Escape);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    assert_eq!(ui.get_sort_index(), 1);
}

#[test]
fn sort_labels_and_saved_modes_round_trip_after_reloading_settings() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    publish(&ui, &state);
    let path = state.shared().settings_path.clone();
    let choices = [
        (GameSort::Library, "Date added", "Date d’ajout"),
        (GameSort::Title, "Title", "Titre"),
        (GameSort::LastPlayed, "Last played", "Dernière partie"),
        (GameSort::Playtime, "Playtime", "Temps de jeu"),
        (GameSort::Year, "Release year", "Année de sortie"),
    ];
    for lang in ["fr", "en"] {
        slint::select_bundled_translation(lang).unwrap();
        let labels = ui.get_sort_labels();
        assert_eq!(labels.row_count(), choices.len());
        for (index, (_, en, fr)) in choices.iter().enumerate() {
            assert_eq!(
                labels.row_data(index).unwrap(),
                if lang == "fr" { *fr } else { *en }
            );
        }
    }

    // Visit the default last so every choice requires a write.
    for index in (0..choices.len()).rev() {
        let expected = choices[index].0;
        ui.invoke_choose_sort(index as i32);
        let saved = arcana::import::load_settings(&path).unwrap();
        assert_eq!(saved.game_sort, expected);
        state.shared().settings = saved;
        publish(&ui, &state);
        assert_eq!(ui.get_sort_index(), index as i32);
        assert_eq!(selected_card_id(&ui), "amber");
    }
    ui.invoke_choose_sort(1);
    ui.invoke_open_sort();
    for invalid in [-1, choices.len() as i32] {
        ui.invoke_choose_sort(invalid);
        assert_eq!(ui.get_mode(), AppMode::Sort);
        assert_eq!(ui.get_sort_index(), 1);
        assert_eq!(
            arcana::import::load_settings(&path).unwrap().game_sort,
            GameSort::Title
        );
    }
}

fn game_menu_fixture() -> (MainWindow, AppState) {
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    crate::art_panel::attach(&ui, &state);
    crate::play::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    {
        let mut app = state.shared();
        app.library.games[0].categories.push("Adventure".into());
        let mut game = row_game("blue", "Blue", false, "");
        game.kind = GameKind::Native;
        app.library.games.push(game);
        app.save_library().unwrap();
    }
    publish(&ui, &state);
    settle(&ui);
    (ui, state)
}

fn menu_click(ui: &MainWindow, x: f32, y: f32, button: PointerEventButton) {
    let position = LogicalPosition::new(x, y);
    let window = ui.window();
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed { position, button });
    window.dispatch_event(WindowEvent::PointerReleased { position, button });
    settle(ui);
}
