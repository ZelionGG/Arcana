use super::*;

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
