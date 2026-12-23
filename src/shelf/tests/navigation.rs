use super::*;
use crate::gamepad::{apply_pad, PadAction};
use crate::test_home::isolated;
use slint::platform::Key;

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

#[test]
fn game_menu_right_click_keeps_the_hero_and_changes_only_the_target() {
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    let open = || menu_click(&ui, 250., 120., PointerEventButton::Right);
    open();
    assert_eq!(ui.get_mode(), AppMode::GameMenu);
    assert_eq!(ui.get_menu_game().id, "blue");
    assert_eq!(ui.get_selected(), 0);
    assert_eq!(ui.get_current_title(), "Amber");
    menu_click(&ui, 325., 227., PointerEventButton::Left);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    assert!(state.shared().library.games[1].favorite);
    assert!(state.shared().library.games[0].favorite);
    open();
    for _ in 0..3 {
        press(&ui, Key::DownArrow);
    }
    press(&ui, Key::RightArrow);
    settle(&ui);
    press(&ui, Key::Return);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    assert_eq!(state.shared().library.games[1].categories, ["Adventure"]);
    open();
    menu_click(&ui, 1020., 550., PointerEventButton::Left);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    open();
    ui.invoke_game_action(crate::GameAction::Hide, "".into());
    let saved = arcana::import::load_library(&state.shared().library_path).unwrap();
    assert!(saved.games[1].hidden);
    assert!(!saved.games[0].hidden);
    assert_eq!(state.ui().visible_ids, ["amber"]);
    assert_eq!(ui.get_current_title(), "Amber");
}

#[test]
fn game_menu_edit_categories_opens_manager_on_target_category() {
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    state.shared().library.games[1]
        .categories
        .push("Puzzle".into());
    publish(&ui, &state);
    settle(&ui);
    menu_click(&ui, 250., 120., PointerEventButton::Right);
    for _ in 0..3 {
        press(&ui, Key::DownArrow);
    }
    press(&ui, Key::RightArrow);
    press(&ui, Key::UpArrow);
    press(&ui, Key::Return);
    settle(&ui);
    assert_eq!(ui.get_mode(), AppMode::CategoryManager);
    assert_eq!(ui.global::<crate::Categories>().get_name(), "Puzzle");
    press(&ui, Key::Escape);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    assert_eq!(ui.get_current_title(), "Amber");
}

#[test]
fn game_menu_options_and_removal_keep_the_target_id() {
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    let sheet = ui.global::<SheetBridge>();
    menu_click(&ui, 100., 120., PointerEventButton::Right);
    assert_eq!(ui.get_menu_game().id, "amber");
    press(&ui, Key::Escape);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    ui.invoke_request_game_menu("blue".into());
    ui.invoke_game_action(crate::GameAction::Play, "".into());
    assert_eq!(ui.get_mode(), AppMode::Options);
    assert!(sheet.get_edit_native());
    assert!(!sheet.get_edit_store());
    assert_eq!(sheet.get_edit_title(), "Blue");
    let exe = arcana::paths::home_dir().join("blue");
    std::fs::write(&exe, []).unwrap();
    sheet.set_edit_path(exe.to_str().unwrap().into());
    sheet.set_edit_title("Blue 2".into());
    sheet.invoke_save_options();
    assert_eq!(state.shared().library.games[1].title, "Blue 2");
    assert_eq!(ui.get_current_title(), "Amber");
    ui.invoke_request_game_menu("blue".into());
    ui.invoke_game_action(crate::GameAction::Remove, "".into());
    assert!(sheet.get_delete_ask());
    assert_eq!(sheet.get_original_title(), "Blue 2");
    assert_eq!(state.shared().library.games.len(), 2);
    sheet.invoke_confirm_remove(false);
    assert_eq!(state.ui().visible_ids, ["amber"]);
    assert_eq!(ui.get_current_title(), "Amber");
}

#[test]
fn game_menu_opens_files_to_the_left_and_stop_requires_confirmation() {
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    slint::select_bundled_translation("fr").unwrap();
    {
        let mut app = state.shared();
        for n in 2..9 {
            app.library
                .games
                .push(row_game(&format!("tile{n}"), "Autre jeu", false, ""));
        }
        let game = app.library.games.last_mut().unwrap();
        game.path = std::env::current_exe().unwrap().display().to_string();
        game.title = "Méridien".into();
        game.prefix = arcana::paths::home_dir().display().to_string();
        app.live.insert(
            "tile8".into(),
            LiveSession {
                started: Instant::now(),
                launched_at: now_unix(),
                pgid: None,
                pre_pgid: None,
                prev_last_played: String::new(),
                cancelled: false,
            },
        );
    }
    publish(&ui, &state);
    settle(&ui);
    ui.set_scroll_target(-80.);
    settle(&ui);
    let shift = ui.get_rail_shift();
    menu_click(&ui, 1132., 135., PointerEventButton::Right);
    assert_eq!(ui.get_rail_shift(), shift);
    assert_eq!(ui.get_mode(), AppMode::GameMenu);
    assert_eq!(ui.get_menu_game().id, "tile8");
    assert!(ui.get_menu_game().running);
    assert!(ui.get_menu_game().has_prefix);
    assert!(!ui.get_menu_game().has_log);
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(PadAction::Up);
    pad(PadAction::Right);
    settle(&ui);
    // The first file action is on the left of the clamped menu.
    let frame = ui.window().take_snapshot().unwrap();
    let label = frame.as_slice().chunks_exact(1360).skip(455).take(32);
    assert!(
        label
            .flat_map(|r| &r[840..1040])
            .filter(|p| p.r > 150)
            .count()
            > 80
    );
    pad(PadAction::Down);
    pad(PadAction::Down);
    pad(PadAction::Confirm);
    assert_eq!(ui.get_mode(), AppMode::GameMenu);
    pad(PadAction::Back);
    pad(PadAction::Down);
    pad(PadAction::Confirm);
    assert_eq!(ui.get_mode(), AppMode::GameMenu);
    assert!(!ui.get_confirm_stop());
    pad(PadAction::Back);
    assert_eq!(ui.get_mode(), AppMode::GameMenu);
    pad(PadAction::Back);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    assert_eq!(ui.get_current_title(), "Amber");
}

#[test]
fn game_menu_store_options_are_independent_of_the_selected_windows_game() {
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    for kind in [GameKind::Steam, GameKind::Epic] {
        state.shared().library.games[1].kind = kind;
        ui.invoke_request_game_menu("blue".into());
        let target = ui.get_menu_game();
        assert!(target.store && !target.windows && !target.missing);
        ui.invoke_game_action(crate::GameAction::Options, "".into());
        let sheet = ui.global::<SheetBridge>();
        assert!(sheet.get_edit_store());
        assert!(!sheet.get_edit_native());
        ui.invoke_close_panel();
        assert_eq!(ui.get_current_title(), "Amber");
    }
}

#[test]
fn game_menu_hover_follows_the_pointer_without_pressing() {
    if !isolated() {
        return;
    }
    let (ui, _state) = game_menu_fixture();
    menu_click(&ui, 250., 120., PointerEventButton::Right);
    let hover = |y| {
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(340., y),
        });
        settle(&ui);
        ui.window().take_snapshot().unwrap()
    };
    let favorite = hover(228.);
    let categories = hover(264.);
    let red = |frame: &slint::SharedPixelBuffer<slint::Rgba8Pixel>, y: usize| {
        frame.as_slice()[y * 1360 + 490].r
    };
    assert!(red(&favorite, 228) > red(&categories, 228) + 24);
    assert!(red(&categories, 264) > red(&favorite, 264) + 24);
    // Compare the horizontal centers of F, the two chevrons, O and V.
    for y in [228, 264, 348, 384, 456] {
        let mut columns = (500..530).filter(|x| {
            (y - 10..y + 10).any(|line: usize| categories.as_slice()[line * 1360 + *x].r > 140)
        });
        let center = (columns.next().unwrap() + columns.next_back().unwrap()) / 2;
        assert!((514..=517).contains(&center), "row {y}, center {center}");
    }
}

#[test]
fn game_menu_launch_shows_target_art_then_restores_selection() {
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    state.shared().library.games[1].banner = "blue.png".into();
    crate::stage::set_hero_smooth(
        &ui,
        "amber.png",
        sample_card(0).cover,
        sample_card(0).cover,
        true,
    );
    ui.set_current_has_logo(true);
    ui.invoke_request_game_menu("blue".into());
    let app = state.shared();
    let fp = crate::stage_cache::fingerprint_of(&app.library.games[1]);
    let bucket = app.loader.bucket();
    assert!(app.loader.queue.lock().unwrap().prefetch.first() == Some(&fp));
    drop(app);
    assert_eq!(ui.get_current_title(), "Amber");
    let launch = ui.global::<LaunchBridge>();
    launch.set_launching_id("blue".into());
    launch.set_launching_title("Blue".into());
    ui.set_mode(AppMode::Launching);
    advance_ms(16);
    advance_ms(32);
    assert!(ui.get_launch_t() > 0.0);
    assert!(!ui.get_current_has_logo());
    settle(&ui);

    let pixel = || {
        let frame = ui.window().take_snapshot().unwrap();
        frame.as_slice()[420 * frame.width() as usize + 900]
    };
    let before = pixel();
    assert!(before.r > before.b);
    crate::stage_cache::detail_lru_put(crate::app_state::CachedDetail {
        fp,
        bucket,
        hero: sample_card(3).cover,
        blurred_hero: sample_card(3).cover,
        has_hero: true,
        logo: Default::default(),
        has_logo: false,
        shots: vec![],
        shot_videos: vec![],
    });
    launch.invoke_sync_launch_art();
    advance_ms(40);
    let mid = pixel();
    settle(&ui);
    let after = pixel();
    assert!(
        before.r > mid.r && mid.r > after.r,
        "{before:?} {mid:?} {after:?}"
    );
    assert!(
        before.b < mid.b && mid.b < after.b,
        "{before:?} {mid:?} {after:?}"
    );
    assert_eq!(ui.get_launch_t(), 1.0);
    assert_eq!(ui.get_current_title(), "Blue");
    assert!(!ui.get_current_has_logo());
    assert_eq!(ui.get_selected(), 0);
    ui.set_mode(AppMode::Shelf);
    settle(&ui);
    assert_eq!(ui.get_current_title(), "Amber");

    launch.set_launching_id("blue".into());
    ui.set_mode(AppMode::Launching);
    advance_ms(16);
    let cached = pixel();
    assert!(cached.b > 90 && cached.r < 80, "{cached:?}");
}

#[test]
fn game_menu_play_opens_launch_before_runtime_progress() {
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    let exe = arcana::paths::home_dir().join("blue");
    std::fs::write(&exe, []).unwrap();
    std::fs::write(arcana::paths::umu_bin(), []).unwrap();
    {
        let mut app = state.shared();
        app.settings.umu_auto_update = false;
        app.library.games[1].path = exe.to_string_lossy().into_owned();
        app.library.games[1].runtime.clear();
    }
    ui.invoke_request_game_menu("blue".into());
    ui.invoke_game_action(crate::GameAction::Play, "".into());
    let launch = ui.global::<LaunchBridge>();
    assert_eq!(ui.get_mode(), AppMode::Launching);
    assert_eq!(launch.get_launching_id(), "blue");
    assert_eq!(launch.get_launching_title(), "Blue");
    assert!(!launch.get_launch_fetch());
    advance_ms(16);
    advance_ms(16);
    assert!(ui.get_launch_t() > 0.0);
    launch.invoke_cancel_launch();
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    settle(&ui);
    assert_eq!(ui.get_current_title(), "Amber");
}

#[test]
fn game_menu_edits_keep_the_scrolled_rail_in_place() {
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    for n in 2..16 {
        let id = format!("tile{n}");
        state
            .shared()
            .library
            .games
            .push(row_game(&id, &id, false, ""));
    }
    publish(&ui, &state);
    settle(&ui);
    ui.set_scroll_target(-408.);
    settle(&ui);
    let shift = ui.get_rail_shift();
    assert!(shift < 0.);
    for action in [crate::GameAction::Favorite, crate::GameAction::Category] {
        ui.invoke_request_game_menu("tile8".into());
        ui.invoke_game_action(action, "Adventure".into());
        settle(&ui);
        assert_eq!(ui.get_rail_shift(), shift);
        assert_eq!(ui.get_selected(), 0);
    }
    let app = state.shared();
    let game = app.library.games.iter().find(|g| g.id == "tile8").unwrap();
    assert!(game.favorite);
    assert_eq!(game.categories, ["Adventure"]);
}

#[test]
fn category_menu_keeps_shortcuts_small_and_manager_saves_filtered_edits() {
    use crate::{Categories, CategoryAction::*};
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    crate::art_panel::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    {
        let mut app = state.shared();
        app.settings.empty_categories = (0..100).map(|i| format!("Arcade {i:03}")).collect();
        app.settings.pinned_categories = vec!["Coop".into()];
        app.library.games[0].categories = vec!["Coop".into(), "Détente".into()];
        let mut hidden = row_game("hidden", "Secret", false, "Détente");
        hidden.hidden = true;
        app.library.games.push(hidden);
        app.save_library().unwrap();
    }
    publish(&ui, &state);
    settle(&ui);
    let b = ui.global::<Categories>();
    let act = |a, text: &str| b.invoke_act(a, 0, text.into());
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    assert_eq!(ui.get_extra_filters().row_count(), 1);
    pad(PadAction::FilterPrev);
    settle(&ui);
    assert_eq!(ui.get_mode(), AppMode::Categories);
    assert_eq!(b.get_rows().row_count(), 102);
    assert_eq!(b.get_rows().row_data(0).unwrap().name, "Coop");
    pad(PadAction::Down);
    pad(PadAction::Confirm);
    settle(&ui);
    assert_eq!(state.ui().filter, LibraryFilter::Category("Coop".into()));
    pad(PadAction::FilterNext);
    settle(&ui);
    act(Search, "detente");
    let row = b.get_rows().row_data(0).unwrap();
    assert_eq!(row.count, 1);
    b.invoke_act(Pick, row.index, SharedString::new());
    assert_eq!(b.get_current(), "Détente");
    assert_eq!(state.ui().visible_ids, ["amber"]);
    pad(PadAction::FilterPrev);
    assert_eq!(state.ui().filter, LibraryFilter::Category("Coop".into()));
    pad(PadAction::FilterNext);
    act(Manage, "");
    settle(&ui);
    assert_eq!(b.get_games().row_count(), 1);
    act(Create, "Coop");
    assert!(b.get_invalid());
    act(Create, "Jeux du soir");
    act(Pin, "");
    act(Toggle, "amber");
    act(SearchGames, "xyz");
    assert_eq!(b.get_games().row_count(), 0);
    act(SearchGames, "amb");
    assert!(b.get_games().row_data(0).unwrap().checked);
    act(Rename, "Soirée");
    act(Create, "Plus tard");
    act(Save, "");
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    let saved = arcana::import::load_settings(&state.shared().settings_path).unwrap();
    assert!(saved.empty_categories.contains(&"Plus tard".into()));
    assert_eq!(saved.pinned_categories, ["Coop", "Soirée"]);
    let library = arcana::import::load_library(&state.shared().library_path).unwrap();
    assert_eq!(library.games[0].categories, ["Coop", "Détente", "Soirée"]);
    assert_eq!(library.games[1].categories, ["Détente"]);
    act(Open, "");
    act(Manage, "");
    act(Remove, "");
    settle(&ui);
    press(&ui, Key::Escape);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    assert_eq!(
        state.shared().library.games[0].categories,
        library.games[0].categories
    );
}

#[test]
fn category_icons_keep_both_edges_and_fall_back_to_initials() {
    use crate::{Categories, CategoryAction};
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    let path = arcana::paths::home_dir().join("icon.png");
    let mut icon = image::RgbImage::from_pixel(100, 100, image::Rgb([20, 20, 20]));
    for (x, _, pixel) in icon.enumerate_pixels_mut() {
        if x < 10 {
            *pixel = image::Rgb([255, 0, 0]);
        } else if x >= 90 {
            *pixel = image::Rgb([0, 255, 0]);
        } else {
            *pixel = image::Rgb([if x % 2 == 0 { 0 } else { 255 }; 3]);
        }
    }
    icon.save(&path).unwrap();
    {
        let mut app = state.shared();
        app.library.games[0].cover = path.display().to_string();
        let mut blue = row_game("b", "Blue Sky", false, "Test");
        blue.icon = path.display().to_string();
        blue.cover_mode = arcana::model::ArtMode::None;
        app.library.games.push(blue);
    }
    publish(&ui, &state);
    settle(&ui);
    let bridge = ui.global::<Categories>();
    bridge.invoke_act(CategoryAction::Open, 0, SharedString::new());
    bridge.invoke_act(CategoryAction::Manage, 0, SharedString::new());
    settle(&ui);
    let blue = bridge.get_games().row_data(1).unwrap();
    assert_eq!(blue.initial, ui.get_cards().row_data(1).unwrap().initial);
    assert!(blue.cover_path.is_empty());
    let cover = bridge.get_games().row_data(0).unwrap().cover_path;
    for edge in [44, 66] {
        let pixels = bridge
            .invoke_thumbnail(cover.clone(), edge)
            .to_rgba8()
            .unwrap();
        assert_eq!(pixels.width(), edge as u32);
        let width = edge as usize;
        assert!(pixels.as_slice()[width / 3..2 * width / 3]
            .iter()
            .all(|p| (110..=145).contains(&p.r)));
    }
    let frame = ui.window().take_snapshot().unwrap();
    let rows = frame.as_slice().chunks_exact(frame.width() as usize);
    let colored_rows = rows
        .into_iter()
        .filter(|row| {
            row.windows(44).any(|tile| {
                tile[1].r > 220 && tile[1].g < 30 && tile[42].g > 220 && tile[42].r < 30
            })
        })
        .count();
    assert!((28..=44).contains(&colored_rows));
}

#[test]
fn manager_system_lists_stage_flags_and_keep_uncategorized_read_only() {
    use crate::{Categories, CategoryAction::*, CategoryView};
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    let b = ui.global::<Categories>();
    let act = |action, index, text: &str| b.invoke_act(action, index, text.into());
    act(Open, 0, "");
    act(Manage, 0, "");
    act(Uncategorized, 0, "");
    assert_eq!(b.get_uncategorized(), 1);
    assert_eq!(b.get_games().row_count(), 1);
    assert_eq!(b.get_games().row_data(0).unwrap().id, "blue");
    act(Toggle, 0, "blue");
    act(Pin, 0, "");
    act(Remove, 0, "");
    assert_eq!(b.get_rows().row_count(), 1);
    assert!(!b.get_rows().row_data(0).unwrap().pinned);
    assert_eq!(b.get_view(), CategoryView::Uncategorized);
    act(Favorites, 0, "");
    act(Toggle, 0, "amber");
    act(Toggle, 1, "blue");
    assert!(!b.get_games().row_data(0).unwrap().checked);
    assert!(b.get_games().row_data(1).unwrap().checked);
    act(Hidden, 0, "");
    act(Toggle, 0, "amber");
    assert_eq!(b.get_hidden(), 1);
    assert!(!state.shared().library.games[0].hidden);
    act(Cancel, 0, "");
    assert!(state.shared().library.games[0].favorite);
    assert!(!state.shared().library.games[0].hidden);
    act(Open, 0, "");
    act(Manage, 0, "");
    act(Favorites, 0, "");
    act(Toggle, 0, "amber");
    act(Toggle, 1, "blue");
    act(Hidden, 0, "");
    act(Toggle, 0, "amber");
    act(Toggle, 1, "blue");
    assert_eq!(b.get_hidden(), 2);
    assert_eq!(b.get_favorites(), 0);
    assert_eq!(b.get_uncategorized(), 0);
    act(Save, 0, "");
    let saved = arcana::import::load_library(&state.shared().library_path).unwrap();
    assert!(saved.games.iter().all(|game| game.hidden));
    assert!(!saved.games[0].favorite);
    assert!(saved.games[1].favorite);
    assert_eq!(saved.games[0].categories, ["Adventure"]);
    assert!(saved.games[1].categories.is_empty());
    act(Open, 0, "");
    act(Manage, 0, "");
    act(Hidden, 0, "");
    act(SearchGames, 0, "blue");
    act(Toggle, 0, "blue");
    act(Save, 0, "");
    assert_eq!(state.ui().visible_ids, ["blue"]);
}

#[test]
fn manager_hidden_pin_guards_count_search_and_relock() {
    use crate::{Categories, CategoryAction::*, CategoryView};
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    crate::hidden_lock::attach(&ui, &state);
    {
        let mut app = state.shared();
        app.settings.hidden_pin = "configured".into();
        app.settings.hidden_relock = HiddenRelock::LeaveHidden;
        app.library.games[1].hidden = true;
        app.save_library().unwrap();
    }
    publish(&ui, &state);
    let b = ui.global::<Categories>();
    let pin = ui.global::<HiddenPinBridge>();
    let act = |action, text: &str| b.invoke_act(action, 0, text.into());
    act(Open, "");
    act(Manage, "");
    settle(&ui);
    assert!(b.get_locked());
    assert_eq!(b.get_hidden(), 0);
    act(SearchGames, "blue");
    assert_eq!(b.get_games().row_count(), 0);
    act(Hidden, "");
    settle(&ui);
    assert!(pin.get_open());
    assert!(matches!(
        state.ui().hidden_pin_pending,
        HiddenPinPending::ManageHidden
    ));
    assert_eq!(b.get_games().row_count(), 0);
    pin.invoke_cancel();
    assert_eq!(b.get_view(), CategoryView::Custom);
    let unlock = || {
        state.ui_mut().hidden_unlocked = true;
        state.ui_mut().hidden_unlocked_at = Some(Instant::now());
        act(Hidden, "");
        assert!(!b.get_locked());
        assert_eq!(b.get_hidden(), 1);
    };
    unlock();
    assert!(b.get_games().row_data(0).unwrap().checked);
    act(Favorites, "");
    assert!(b.get_locked());
    assert_eq!(b.get_hidden(), 0);
    assert_eq!(b.get_games().row_count(), 1);
    state.shared().settings.hidden_relock = HiddenRelock::After5Min;
    unlock();
    act(SearchGames, "blue");
    state.ui_mut().hidden_unlocked_at = Some(Instant::now() - Duration::from_secs(301));
    crate::hidden_lock::tick_relock(&ui, &state);
    assert!(b.get_locked());
    assert_eq!(b.get_hidden(), 0);
    assert_eq!(b.get_games().row_data(0).unwrap().id, "amber");
    state.shared().settings.hidden_relock = HiddenRelock::SessionLock;
    unlock();
    crate::hidden_lock::on_session_locked(&ui, &state);
    assert!(b.get_locked());
    assert_eq!(b.get_hidden(), 0);
    assert!(b.get_games().iter().all(|row| row.id != "blue"));
    assert_eq!(state.ui().filter, LibraryFilter::All);
}

#[test]
fn settings_category_manager_returns_to_draft_and_tracks_startup_category() {
    use crate::{Categories, CategoryAction};
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    crate::settings::attach(&ui, &state);
    ui.invoke_request_settings();
    let settings = ui.global::<SettingsBridge>();
    settings.set_tab(2);
    settings.set_set_env("FPS=60".into());
    settings.set_set_startup_category(4);
    settle(&ui);
    let open = || {
        menu_click(&ui, 300., 146., PointerEventButton::Left);
        assert_eq!(ui.get_mode(), AppMode::CategoryManager);
    };
    let act = |action, name: &str| ui.global::<Categories>().invoke_act(action, 0, name.into());
    let check = || {
        settle(&ui);
        assert_eq!(ui.get_mode(), AppMode::Settings);
        assert_eq!(settings.get_tab(), 2);
        assert_eq!(settings.get_set_env(), "FPS=60");
        assert_ne!(state.shared().settings.global_env, "FPS=60");
    };
    open();
    act(CategoryAction::Rename, "Discard");
    press(&ui, Key::Escape);
    check();
    assert_eq!(
        settings.get_startup_category_names().row_data(4).unwrap(),
        "Adventure"
    );
    press(&ui, Key::Return);
    settle(&ui);
    assert_eq!(ui.get_mode(), AppMode::CategoryManager);
    act(CategoryAction::Rename, "Zen");
    act(CategoryAction::Create, "Action");
    act(CategoryAction::Save, "");
    check();
    assert_eq!(settings.get_set_startup_category(), 5);
    assert_eq!(
        settings.get_startup_category_names().row_data(5).unwrap(),
        "Zen"
    );
    assert_eq!(
        state.shared().settings.startup_category,
        arcana::model::StartupCategory::All
    );
    open();
    ui.global::<Categories>()
        .invoke_act(CategoryAction::Select, 1, "".into());
    act(CategoryAction::Remove, "");
    act(CategoryAction::Save, "");
    check();
    assert_eq!(settings.get_set_startup_category(), 0);
}

#[test]
fn optional_filter_chips_keep_pinned_shortcuts_independent() {
    if !isolated() {
        return;
    }
    let (ui, state) = game_menu_fixture();
    crate::settings::attach(&ui, &state);
    crate::hidden_lock::attach(&ui, &state);
    {
        let mut app = state.shared();
        app.settings.pinned_categories = vec!["Adventure".into()];
        app.settings.language = "fr".into();
    }
    slint::select_bundled_translation("fr").unwrap();
    publish(&ui, &state);
    ui.invoke_pick_filter(1);
    let sb = ui.global::<SettingsBridge>();
    let open = || {
        ui.invoke_request_settings();
        sb.set_tab(2);
        settle(&ui);
    };
    let shown = || sb.get_visible_filters().iter().collect::<Vec<_>>();
    open();
    menu_click(&ui, 110., 200., PointerEventButton::Left);
    assert!(!sb.get_set_show_favorites());
    menu_click(&ui, 110., 295., PointerEventButton::Left);
    settle(&ui);
    assert_eq!(sb.get_disable_count(), 0);
    press(&ui, Key::Escape);
    assert_eq!(sb.get_disable_count(), -1);
    assert!(sb.get_set_hidden_enabled());
    press(&ui, Key::Escape);
    assert_eq!(shown(), [0, 1, 2, 3, 4]);
    open();
    assert!(sb.get_set_show_favorites() && sb.get_set_hidden_enabled());
    sb.set_set_show_favorites(false);
    sb.invoke_toggle_hidden();
    sb.invoke_finish_disable(true);
    sb.set_set_show_uncategorized(false);
    sb.invoke_save_settings();
    settle(&ui);
    assert_eq!(shown(), [0, 2]);
    assert_eq!(state.ui().filter, LibraryFilter::All);
    let saved = arcana::import::load_settings(&state.shared().settings_path).unwrap();
    assert!(!saved.filter_visibility.hidden_enabled);
    ui.invoke_step_filter(1);
    assert_eq!(state.ui().filter, LibraryFilter::RecentlyPlayed);
    apply_pad(&ui.as_weak(), &state, PadAction::FilterNext);
    assert_eq!(
        state.ui().filter,
        LibraryFilter::Category("Adventure".into())
    );
    open();
    sb.set_set_show_recent(false);
    sb.invoke_save_settings();
    assert_eq!(shown(), [0]);
    apply_pad(&ui.as_weak(), &state, PadAction::FilterPrev);
    assert_eq!(state.ui().filter, LibraryFilter::All);
}

#[test]
fn disabling_hidden_requires_pin_and_confirmation_and_keeps_membership() {
    use crate::{Categories, CategoryAction, CategoryView};
    if !isolated() {
        return;
    }
    let events = super::archives::event_queue();
    let (ui, state) = game_menu_fixture();
    crate::settings::attach(&ui, &state);
    crate::hidden_lock::attach(&ui, &state);
    let hash = arcana::hidden_pin::hash_pin("3141").unwrap();
    {
        let mut app = state.shared();
        app.settings.hidden_pin = hash.clone();
        app.settings.hidden_relock = HiddenRelock::After10Min;
        app.settings.language = "fr".into();
        app.library.games[1].hidden = true;
        app.library.games[1].favorite = true;
        app.save_library().unwrap();
    }
    slint::select_bundled_translation("fr").unwrap();
    publish(&ui, &state);
    let sb = ui.global::<SettingsBridge>();
    let pin = ui.global::<HiddenPinBridge>();
    let open = || {
        ui.invoke_request_settings();
        sb.set_tab(2);
        settle(&ui);
    };
    let enter = |digits: &str| {
        assert!(pin.get_open());
        assert_eq!(sb.get_disable_count(), -1);
        for d in digits.chars() {
            pin.invoke_digit(d.to_string().into());
        }
        events.recv_timeout(Duration::from_secs(8)).unwrap()();
        settle(&ui);
    };
    open();
    sb.invoke_toggle_hidden();
    enter("0000");
    assert!(pin.get_wrong());
    assert_eq!(sb.get_disable_count(), -1);
    pin.invoke_cancel();
    assert!(sb.get_set_hidden_enabled());
    sb.invoke_toggle_hidden();
    enter("3141");
    assert_eq!(sb.get_disable_count(), 1);
    apply_pad(&ui.as_weak(), &state, PadAction::Back);
    assert!(sb.get_set_hidden_enabled());
    sb.invoke_toggle_hidden();
    enter("3141");
    apply_pad(&ui.as_weak(), &state, PadAction::Right);
    apply_pad(&ui.as_weak(), &state, PadAction::Confirm);
    settle(&ui);
    assert!(!sb.get_set_hidden_enabled());
    assert_eq!(state.ui().visible_ids, ["amber"]);
    sb.invoke_save_settings();
    settle(&ui);
    assert_eq!(state.ui().visible_ids, ["amber", "blue"]);
    let settings = arcana::import::load_settings(&state.shared().settings_path).unwrap();
    let library = arcana::import::load_library(&state.shared().library_path).unwrap();
    assert!(library.games[1].hidden);
    assert_eq!(settings.hidden_pin, hash);
    assert_eq!(settings.hidden_relock, HiddenRelock::After10Min);
    assert!(!settings.filter_visibility.hidden_enabled);
    assert_eq!(
        settings
            .library_row(&library.games, &LibraryFilter::All, "blue", 0)
            .len(),
        1
    );
    assert_eq!(
        settings
            .library_row(&library.games, &LibraryFilter::Favorites, "", 0)
            .len(),
        2
    );
    assert_eq!(
        settings
            .library_row(&library.games, &LibraryFilter::Uncategorized, "", 0)
            .len(),
        1
    );
    let b = ui.global::<Categories>();
    b.invoke_act(CategoryAction::Open, 0, "".into());
    b.invoke_act(CategoryAction::Manage, 0, "".into());
    b.invoke_act(CategoryAction::Hidden, 0, "".into());
    assert_ne!(b.get_view(), CategoryView::Hidden);
    assert_eq!(b.get_games().row_count(), 2);
    b.invoke_act(CategoryAction::Save, 0, "".into());
    ui.invoke_pick_filter(3);
    assert!(!pin.get_open());
    assert_eq!(state.ui().filter, LibraryFilter::All);
    open();
    sb.invoke_toggle_hidden();
    sb.invoke_save_settings();
    settle(&ui);
    assert_eq!(state.ui().visible_ids, ["amber"]);
    ui.invoke_pick_filter(3);
    assert!(pin.get_open());
    assert_eq!(state.shared().settings.hidden_pin, hash);
}

#[test]
fn keyboard_search_keeps_focus_and_restores_selection() {
    use PadAction::*;
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    state
        .shared()
        .library
        .games
        .push(row_game("haze", "Haze", false, ""));
    publish(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.on_play(|| panic!("keyboard must not launch"));
    ui.window().set_size(PhysicalSize::new(1280, 720));
    settle(&ui);
    ui.invoke_select(0);
    crate::gamepad::send_text(&ui, "s".into());
    settle(&ui);
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(Confirm);
    assert!(ui.get_keyboard_open());
    settle(&ui);
    menu_click(&ui, 684., 503., PointerEventButton::Left);
    assert_eq!(ui.get_search_text(), "h");
    assert_eq!(card_ids(&ui), ["haze"]);
    for lang in ["fr", "en"] {
        slint::select_bundled_translation(lang).unwrap();
        for (w, h) in [(1280, 720), (1360, 800)] {
            ui.window().set_size(PhysicalSize::new(w, h));
            settle(&ui);
            let image = ui.window().take_snapshot().unwrap();
            let header = image
                .as_slice()
                .chunks_exact(w as usize)
                .skip(h as usize - 424)
                .take(50)
                .flatten();
            assert!(header.filter(|pixel| pixel.r > 150).count() > 80);
            assert_eq!(ui.invoke_keyboard_preview(), "h│");
        }
    }
    pad(Confirm);
    assert!(card_ids(&ui).is_empty());
    pad(Back);
    assert!(ui.get_search_focused());
    assert_eq!(ui.get_search_text(), "");
    assert_eq!(selected_card_id(&ui), "amber");
    pad(Confirm);
    pad(FilterPrev);
    pad(FilterNext);
    pad(Up);
    pad(Confirm);
    assert_eq!(ui.get_search_text(), "Y");
    pad(Options);
    pad(Favorite);
    pad(Options);
    ui.invoke_keyboard_press(crate::KeyboardAction::Accents, SharedString::new());
    ui.set_keyboard_selected(0);
    pad(Confirm);
    assert_eq!(ui.get_search_text(), "É");
    pad(Fullscreen);
    assert!(!ui.get_keyboard_open());
    assert_eq!(ui.get_search_text(), "É");
    crate::keyboard::handle(&ui, &state, Sort);
    pad(Confirm);
    assert_eq!(ui.invoke_keyboard_preview(), "⟦É⟧");
    pad(Sort);
    pad(Confirm);
    assert_eq!(ui.get_search_text(), "h");
    assert!(ui.get_keyboard_qwerty());
    press(&ui, Key::Escape);
    assert!(!ui.get_keyboard_open());
    assert_eq!(ui.get_search_text(), "É");
    assert_eq!(ui.invoke_keyboard_preview(), "⟦É⟧");
    assert!(ui.get_search_focused());
}

#[test]
fn keyboard_masks_the_settings_key_and_cancels_only_the_edit() {
    if !isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::attach(&ui, &state);
    crate::settings::attach(&ui, &state);
    ui.window().set_size(PhysicalSize::new(1280, 720));
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let pad = |action| apply_pad(&ui.as_weak(), &state, action);
    pad(PadAction::Settings);
    let settings = ui.global::<SettingsBridge>();
    settings.set_tab(2);
    settle(&ui);
    for _ in 0..40 {
        press(&ui, Key::Tab);
        if ui.invoke_keyboard_start() {
            pad(PadAction::Confirm);
            if !settings.get_edit_sgdb_key().is_empty() {
                assert!(ui.invoke_keyboard_preview().contains('•'));
                assert!(!ui.invoke_keyboard_preview().contains('h'));
                pad(PadAction::Back);
                assert!(settings.get_edit_sgdb_key().is_empty());
                assert_eq!(ui.get_mode(), AppMode::Settings);
                return;
            }
            pad(PadAction::Back);
        }
    }
    panic!("API key field unreachable");
}
