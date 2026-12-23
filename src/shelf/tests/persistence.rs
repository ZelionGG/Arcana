use super::*;
use arcana::{import, paths};
use std::fs;

use crate::test_home::isolated;
pub(super) fn fixture() -> (MainWindow, AppState) {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().unwrap();
    let library_path = paths::library_path();
    let state = AppState::new(
        UiState::default(),
        SharedState {
            saved_library: arcana::model::Library::empty(),
            library_path,
            settings_path: paths::settings_path(),
            settings: arcana::model::AppSettings::default(),
            attempted_auto: HashSet::new(),
            loading_art: HashSet::new(),
            library: arcana::model::Library {
                version: 1,
                games: vec![row_game("amber", "Amber", true, "")],
            },
            live: HashMap::new(),
            steam_client: None,
            launching: None,
            protons: Vec::new(),
            tools: discover_tools(),
            lang: "en",
            loader: DetailLoader::new(),
            vis_async: VisualsAsync::new(),
            install: None,
            proton_cancel: None,
        },
    );

    state.shared().save_library().unwrap();
    state.ui_mut().visible_ids.push("amber".into());
    crate::panels::attach(&ui, &state);
    (ui, state)
}

#[test]
fn remove_retry() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    let prefix = paths::home_dir().join("prefix");
    state.shared().library.games[0].prefix = prefix.display().to_string();
    let path = paths::library_path();
    let files = [
        prefix.join("save"),
        paths::artwork_dir().join("amber-tile.png"),
        import::shortcut_path(&paths::applications_dir(), "amber"),
    ];
    for file in &files {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"keep").unwrap();
    }
    state.shared().save_library().unwrap();
    let sheet = ui.global::<SheetBridge>();
    super::attach(&ui, &state);
    ui.set_search_open(true);
    ui.invoke_search_edited("Amber".into());
    sheet.invoke_request_remove();
    let obstacle = path.with_extension("json.tmp");
    fs::create_dir(&obstacle).unwrap();
    sheet.invoke_confirm_remove(true);
    assert_eq!(ui.get_notice(), crate::NoticeKind::Save);
    assert!(files.iter().all(|p| p.is_file()));
    assert_eq!(selected_id(&state.ui()).as_deref(), Some("amber"));
    assert!(sheet.get_delete_ask());
    assert_eq!(state.shared().library, import::load_library(&path).unwrap());
    fs::remove_dir(obstacle).unwrap();
    sheet.invoke_confirm_remove(true);
    assert!(files.iter().all(|p| !p.exists()));
    assert_eq!(ui.get_notice(), crate::NoticeKind::None);
    assert!(import::load_library(&path).unwrap().games.is_empty());
    assert!(ui.get_library_empty());
    assert!(!ui.get_search_open());
    assert!(!ui.get_search_active());
    assert!(selected_id(&state.ui()).is_none());
}

#[test]
fn shared_prefix() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    let prefix = paths::home_dir().join("shared");
    fs::create_dir(&prefix).unwrap();
    {
        let mut app = state.shared();
        app.library.games.push(row_game("blue", "Blue", false, ""));
        for game in &mut app.library.games {
            game.prefix = prefix.display().to_string();
        }
        app.live.insert(
            "amber".into(),
            LiveSession {
                started: Instant::now(),
                launched_at: now_unix(),
                pgid: None,
                pre_pgid: None,
                prev_last_played: String::new(),
                cancelled: false,
            },
        );
        app.save_library().unwrap();
    }
    let sheet = ui.global::<SheetBridge>();
    sheet.invoke_confirm_remove(true);
    assert_eq!(ui.get_notice(), crate::NoticeKind::Running);
    assert_eq!(
        import::load_library(&paths::library_path())
            .unwrap()
            .games
            .len(),
        2
    );
    state.shared().live.clear();
    sheet.invoke_request_remove();
    sheet.invoke_confirm_remove(true);
    assert!(prefix.is_dir());
    assert_eq!(
        import::load_library(&paths::library_path())
            .unwrap()
            .games
            .len(),
        1
    );
}

#[test]
fn remove_keeps_unchecked_prefix() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    let prefix = paths::home_dir().join("prefix");
    fs::create_dir(&prefix).unwrap();
    state.shared().library.games[0].prefix = prefix.display().to_string();
    let path = paths::library_path();
    state.shared().save_library().unwrap();
    let sheet = ui.global::<SheetBridge>();
    sheet.invoke_request_remove();
    sheet.invoke_confirm_remove(false);
    assert!(prefix.is_dir());
    assert!(import::load_library(&path).unwrap().games.is_empty());
}

#[test]
fn favorite_after_external_session() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    ui.set_mode(AppMode::Shelf);
    let mut external = state.shared().library.clone();
    external.games[0].playtime_seconds = 37;
    external.games[0].last_session_seconds = 37;
    import::save_library(&paths::library_path(), &external).unwrap();
    toggle_favorite(&ui, &state);
    external.games[0].favorite = false;
    assert_eq!(
        import::load_library(&paths::library_path()).unwrap(),
        external
    );
    assert_eq!(state.shared().library, external);
}

#[test]
fn concurrent_add_keeps_the_existing_shortcut() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    ui.set_mode(AppMode::Add);
    state.shared().settings.auto_create_shortcuts = true;
    let mut external = state.shared().library.clone();
    external.games.push(row_game("blue", "External", false, ""));
    import::save_library(&paths::library_path(), &external).unwrap();
    let shortcut = import::shortcut_path(&paths::applications_dir(), "blue");
    fs::create_dir_all(shortcut.parent().unwrap()).unwrap();
    fs::write(&shortcut, "external").unwrap();
    crate::add_game::commit_new_game(&ui.as_weak(), &state, row_game("blue", "Draft", false, ""));
    assert_eq!(fs::read_to_string(shortcut).unwrap(), "external");
    assert_eq!(ui.get_mode(), AppMode::Add);
    assert_eq!(ui.get_notice(), crate::NoticeKind::Save);
}

#[test]
fn equal_length_sessions_still_replace_the_external_duration() {
    if !isolated() {
        return;
    }
    let (_, state) = fixture();
    let mut app = state.shared();
    app.library.games[0].last_session_seconds = 7;
    app.save_library().unwrap();
    let mut external = app.library.clone();
    note_session(&mut external.games[0], 13);
    import::save_library(&paths::library_path(), &external).unwrap();
    save_session(&app.library_path, "amber", 7, now_unix()).unwrap();
    let saved = import::load_library(&paths::library_path()).unwrap();
    assert_eq!(saved.games[0].playtime_seconds, 20);
    assert_eq!(saved.games[0].last_session_seconds, 7);
}

#[test]
fn settings_retry() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    crate::settings::attach(&ui, &state);
    ui.set_mode(AppMode::Settings);
    let sb = ui.global::<SettingsBridge>();
    sb.set_set_autostart(true);
    let obstacle = paths::settings_path().with_extension("json.tmp");
    fs::create_dir(&obstacle).unwrap();
    sb.invoke_save_settings();
    assert!(!paths::autostart_desktop_path().exists());
    assert!(!state.shared().settings.autostart);
    assert_eq!(ui.get_mode(), AppMode::Settings);
    fs::remove_dir(obstacle).unwrap();
    sb.invoke_save_settings();
    assert!(paths::autostart_desktop_path().exists());
    assert!(
        import::load_settings(&paths::settings_path())
            .unwrap()
            .autostart
    );
}

#[test]
fn favorite_retry() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    attach(&ui, &state);
    ui.set_mode(AppMode::Shelf);
    state.ui_mut().filter = LibraryFilter::Favorites;
    let obstacle = paths::library_path().with_extension("json.tmp");
    fs::create_dir(&obstacle).unwrap();
    ui.invoke_toggle_favorite();
    assert_eq!(selected_id(&state.ui()).as_deref(), Some("amber"));
    assert!(state.shared().library.games[0].favorite);
    fs::remove_dir(obstacle).unwrap();
    ui.invoke_toggle_favorite();
    assert!(!import::load_library(&paths::library_path()).unwrap().games[0].favorite);
}

#[test]
fn visual_retry() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    crate::art_panel::attach(&ui, &state);
    ui.set_mode(AppMode::Visuals);
    let mut session =
        crate::art_session::visuals_session_for_game(&state.shared().library.games[0]);
    session.decisions[0] = SlotDecision::None;
    state.ui_mut().visuals = Some(session);
    let obstacle = paths::library_path().with_extension("json.tmp");
    fs::create_dir(&obstacle).unwrap();
    ui.global::<ArtBridge>().invoke_save();
    assert!(state.ui().visuals.is_some());
    assert_eq!(ui.get_mode(), AppMode::Visuals);
    fs::remove_dir(obstacle).unwrap();
    ui.global::<ArtBridge>().invoke_save();
    assert_eq!(
        import::load_library(&paths::library_path()).unwrap().games[0].cover_mode,
        arcana::model::ArtMode::None
    );
}

#[test]
fn import_retry_after_each_write() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    crate::onboarding::attach(&ui, &state);
    state.ui_mut().onboarding.active = true;
    let ob = ui.global::<crate::OnboardingBridge>();
    ob.set_open(true);
    let library = paths::library_path();
    let settings = paths::settings_path();
    let imported = row_game("blue", "Blue", false, "");
    for path in [&library, &settings] {
        let obstacle = path.with_extension("json.tmp");
        fs::create_dir(&obstacle).unwrap();
        import::merge_onboarding_games(&mut state.shared().library, vec![imported.clone()], &[]);
        ob.invoke_confirm_skip();
        assert!(ob.get_open());
        assert!(!state.shared().settings.onboarding_done);
        assert!(crate::onboarding::needs_setup(
            &import::load_settings(&settings).unwrap()
        ));
        let mut app = state.shared();
        app.library = import::load_library(&library).unwrap();
        app.saved_library = app.library.clone();
        app.settings = import::load_settings(&settings).unwrap();
        assert_eq!(
            import::load_library(&library).unwrap().games.len(),
            if path == &library { 1 } else { 2 }
        );
        fs::remove_dir(obstacle).unwrap();
    }
    import::merge_onboarding_games(&mut state.shared().library, vec![imported], &[]);
    ob.invoke_confirm_skip();
    assert!(!ob.get_open());
    assert!(import::load_settings(&settings).unwrap().onboarding_done);
    assert!(!crate::onboarding::needs_setup(
        &import::load_settings(&settings).unwrap()
    ));
    assert_eq!(import::load_library(&library).unwrap().games.len(), 2);
}

#[test]
fn failed_visual_save_preserves_previous_bytes() {
    use arcana::wallpaper::{ArtCandidate, ArtSlot, ArtSource, PreparedArt, RawPixels};
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    crate::art_panel::attach(&ui, &state);
    ui.set_mode(AppMode::Visuals);
    fs::create_dir_all(paths::artwork_dir()).unwrap();
    let logo = paths::artwork_dir().join("amber-logo.png");
    fs::write(&logo, b"original").unwrap();
    let mut session =
        crate::art_session::visuals_session_for_game(&state.shared().library.games[0]);
    session.decisions[2] = SlotDecision::Custom(ArtCandidate {
        key: "custom".into(),
        slot: ArtSlot::Logo,
        source: ArtSource::Local,
        badge: String::new(),
        detail: String::new(),
        thumb_url: String::new(),
        full_url: String::new(),
        is_local: true,
    });
    session.settled_hd[2] = Some((
        "custom".into(),
        PreparedArt::Logo(RawPixels {
            bytes: vec![255; 4],
            width: 1,
            height: 1,
            rgba: true,
        }),
    ));
    state.ui_mut().visuals = Some(session);
    fs::create_dir(paths::library_path().with_extension("json.tmp")).unwrap();
    ui.global::<ArtBridge>().invoke_save();
    assert_eq!(fs::read(&logo).unwrap(), b"original");
}

#[test]
fn reverse_exits_preserve_launch_order_and_steam_total() {
    if !isolated() {
        return;
    }
    let (_, state) = fixture();
    let mut app = state.shared();
    let now = 1_700_000_000u64;
    let edge = now - 30 * 86400;
    app.library.games[0].last_played = (edge + 1).to_string();
    let mut later = row_game("blue", "Blue", false, "");
    later.kind = GameKind::Steam;
    later.playtime_seconds = 600;
    later.last_played = (now - 10).to_string();
    app.library.games.push(later);
    app.save_library().unwrap();
    save_session(&app.library_path, "blue", 5, now - 10).unwrap();
    save_session(&app.library_path, "amber", 20, edge + 1).unwrap();
    let library = import::load_library(&app.library_path).unwrap();
    let recent = |at| {
        arcana::model::visible_games(&library.games, &LibraryFilter::RecentlyPlayed, at)
            .iter()
            .map(|g| g.id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(recent(now), ["blue", "amber"]);
    assert_eq!(recent(now + 1), ["blue"]);
    assert_eq!(library.games[1].playtime_seconds, 600);
    assert_eq!(library.games[1].last_session_seconds, 5);
}

#[test]
fn empty_shelf_confirm_respects_search_filters_and_hidden_games() {
    use crate::gamepad::{apply_pad, PadAction};
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    super::attach(&ui, &state);
    ui.window().set_size(PhysicalSize::new(1280, 720));
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.on_play(|| panic!("must not launch a filtered game"));
    let adds = Rc::new(std::cell::Cell::new(0));
    let seen = adds.clone();
    ui.on_request_add(move || seen.set(seen.get() + 1));
    let confirm = || apply_pad(&ui.as_weak(), &state, PadAction::Confirm);
    state.shared().library.games[0].favorite = false;
    publish(&ui, &state);
    ui.invoke_pick_filter(1);
    assert!(card_ids(&ui).is_empty());
    confirm();
    assert_eq!(card_ids(&ui), ["amber"]);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "s".into() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: "s".into() });
    advance_ms(16);
    assert!(ui.get_search_open());
    assert!(!ui.get_window_focused());
    crate::gamepad::send_text(&ui, "missing".into());
    assert!(card_ids(&ui).is_empty());
    confirm();
    assert!(ui.get_keyboard_open());
    apply_pad(&ui.as_weak(), &state, PadAction::Back);
    assert_eq!(ui.get_search_text(), "missing");
    apply_pad(&ui.as_weak(), &state, PadAction::Back);
    assert!(!ui.get_search_active());
    assert!(!ui.get_search_open());
    advance_ms(16);
    assert_eq!(card_ids(&ui), ["amber"]);
    state.shared().library.games[0].hidden = true;
    publish(&ui, &state);
    assert!(card_ids(&ui).is_empty());
    assert!(ui.get_current_title().is_empty());
    confirm();
    assert_eq!(adds.get(), 1);
    assert!(card_ids(&ui).is_empty());
    assert!(ui.get_current_title().is_empty());
    state.shared().library.games.clear();
    publish(&ui, &state);
    confirm();
    assert_eq!(adds.get(), 2);
    apply_pad(&ui.as_weak(), &state, PadAction::FilterNext);
    assert_eq!(ui.get_filter_index(), 0);
}

#[test]
fn removing_last_hidden_game_relocks_hidden_view() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    super::attach(&ui, &state);
    {
        let mut app = state.shared();
        app.library.games[0].hidden = true;
        app.settings.hidden_pin = "configured".into();
        app.settings.hidden_relock = HiddenRelock::LeaveHidden;
        app.save_library().unwrap();
    }
    state.ui_mut().hidden_unlocked = true;
    ui.invoke_pick_filter(3);
    assert_eq!(card_ids(&ui), ["amber"]);
    let sheet = ui.global::<SheetBridge>();
    sheet.invoke_request_remove();
    sheet.invoke_confirm_remove(false);
    assert!(ui.get_library_empty());
    assert!(!state.ui().hidden_unlocked);
    state
        .shared()
        .library
        .games
        .push(row_game("blue", "Blue", false, ""));
    publish(&ui, &state);
    ui.invoke_pick_filter(3);
    assert!(ui.global::<HiddenPinBridge>().get_open());
    assert_eq!(card_ids(&ui), ["blue"]);
}

#[test]
fn skipping_setup_with_no_games_opens_add_on_return() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    state.shared().library.games.clear();
    state.ui_mut().onboarding.active = true;
    crate::onboarding::attach(&ui, &state);
    crate::add_game::attach(&ui, &state);
    let onboarding = ui.global::<OnboardingBridge>();
    onboarding.set_open(true);
    onboarding.invoke_request_skip();
    onboarding.invoke_confirm_skip();
    advance_ms(16);
    assert!(!onboarding.get_open());
    assert!(ui.get_library_empty());
    assert!(card_ids(&ui).is_empty());
    let text: SharedString = slint::platform::Key::Return.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    assert_eq!(ui.get_mode(), AppMode::Add);
}

#[test]
fn add_artwork_returns_to_the_draft_without_saving() {
    use crate::gamepad::{apply_pad, PadAction};
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    crate::art_panel::attach(&ui, &state);
    crate::add_game::attach(&ui, &state);
    ui.window().set_size(PhysicalSize::new(1280, 720));
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.invoke_request_add();
    let sheet = ui.global::<SheetBridge>();
    let art = ui.global::<ArtBridge>();
    sheet.set_new_title("Blue".into());
    sheet.set_new_path("/games/blue.exe".into());
    advance_ms(800);
    apply_pad(&ui.as_weak(), &state, PadAction::Options);
    advance_ms(300);
    assert!(sheet.get_add_art_open());
    art.invoke_pick_mode(crate::ArtChoiceMode::None);
    art.invoke_pick_tab(crate::ArtTab::Logo);
    assert!(art.get_customized());
    art.invoke_pick_tab(crate::ArtTab::Tile);
    art.set_loading(true);
    apply_pad(&ui.as_weak(), &state, PadAction::Back);
    advance_ms(300);
    assert_eq!(ui.get_mode(), AppMode::Add);
    assert!(!sheet.get_add_art_open());
    assert_eq!(sheet.get_new_title(), "Blue");
    assert_eq!(sheet.get_new_path(), "/games/blue.exe");
    assert_eq!(art.get_choice_mode(), crate::ArtChoiceMode::None);
    assert!(art.get_loading());
    assert_eq!(
        import::load_library(&paths::library_path())
            .unwrap()
            .games
            .len(),
        1
    );
}

#[test]
fn automatic_artwork_add_retries_with_the_file_name_while_loading() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    crate::add_game::attach(&ui, &state);
    ui.invoke_request_add();
    let sheet = ui.global::<SheetBridge>();
    let exe = paths::home_dir().join("Blue.exe");
    fs::write(&exe, []).unwrap();
    sheet.set_new_path(exe.to_string_lossy().as_ref().into());
    ui.global::<ArtBridge>().set_loading(true);
    let path = paths::library_path();
    let obstacle = path.with_extension("json.tmp");
    fs::create_dir(&obstacle).unwrap();
    sheet.invoke_confirm_add();
    assert_eq!(ui.get_notice(), crate::NoticeKind::Save);
    assert_eq!(ui.get_mode(), AppMode::Add);
    assert_eq!(sheet.get_new_path().as_str(), exe.to_str().unwrap());
    assert!(state.ui().visuals.is_some());
    fs::remove_dir(obstacle).unwrap();
    sheet.invoke_confirm_add();
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    let library = import::load_library(&path).unwrap();
    assert_eq!(library.games.len(), 2);
    assert_eq!(library.games[1].title, "Blue");
    assert_eq!(library.games[1].cover_mode, arcana::model::ArtMode::Auto);
}

#[test]
fn close_add_during_artwork_search_cancels_on_first_click() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    crate::art_panel::attach(&ui, &state);
    crate::add_game::attach(&ui, &state);
    let window = ui.window();
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    let click = |x, y| {
        let position = LogicalPosition::new(x, y);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        window.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    };
    let art = ui.global::<ArtBridge>();
    for (width, height, frames) in [(1280, 720, 0), (1280, 720, 4), (1360, 800, 18)] {
        window.set_size(PhysicalSize::new(width, height));
        ui.invoke_request_add();
        advance_ms(16);
        advance_ms(800);
        window.take_snapshot().unwrap();
        click(width as f32 - 280., 266.);
        ui.global::<SheetBridge>()
            .invoke_edit_new_title("Blue".into());
        // Keep catalog discovery offline while the UI event loop is paused.
        art.set_query("".into());
        art.invoke_search();
        assert!(art.get_loading());
        let generation = state.shared().vis_async.search_gen.load(Ordering::SeqCst);
        ui.global::<SheetBridge>().set_add_art_open(frames > 0);
        for _ in 0..frames {
            advance_ms(16);
            window.take_snapshot().unwrap();
        }
        state.ui_mut().visuals.as_mut().unwrap().art_query_linked = true;
        let sheet = ui.global::<SheetBridge>();
        sheet.invoke_edit_new_title("Amber".into());
        assert_eq!(art.get_query(), "Amber");
        sheet.invoke_blur_new_title();
        advance_ms(16);
        assert_eq!(
            state.shared().vis_async.search_gen.load(Ordering::SeqCst),
            generation
        );
        click(width as f32 - 145., height as f32 - 40.);
        assert_eq!(ui.get_mode(), AppMode::Shelf);
        advance_ms(16);
        advance_ms(800);
        assert!(state.shared().vis_async.search_gen.load(Ordering::SeqCst) > generation);
        assert!(state.ui().visuals.is_none());
        assert!(!art.get_loading(), "search restarted after Close");
        assert_eq!(state.shared().library.games.len(), 1);
    }
}

#[test]
fn locate_missing_game_cancel_and_retry_without_launching() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    crate::art_panel::attach(&ui, &state);
    crate::play::attach(&ui, &state);
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    let path = paths::library_path();
    let exe = paths::home_dir().join("found.exe");
    fs::write(&exe, []).unwrap();
    {
        let mut app = state.shared();
        app.library.games[0].path = "/missing/amber.exe".into();
        app.library.games[0].prefix = paths::home_dir().display().to_string();
        app.save_library().unwrap();
    }
    publish(&ui, &state);
    assert!(ui.get_current_locked());
    let sheet = ui.global::<SheetBridge>();
    let text: SharedString = slint::platform::Key::Return.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    assert_eq!(ui.get_mode(), AppMode::Options);
    assert!(sheet.get_edit_path_missing());
    advance_ms(16);
    advance_ms(800);
    ui.window().take_snapshot().unwrap();
    sheet.set_edit_path(exe.to_str().unwrap().into());
    crate::gamepad::apply_pad(&ui.as_weak(), &state, crate::gamepad::PadAction::Back);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    advance_ms(16);
    advance_ms(800);
    assert_eq!(
        import::load_library(&path).unwrap().games[0].path,
        "/missing/amber.exe"
    );
    crate::gamepad::apply_pad(&ui.as_weak(), &state, crate::gamepad::PadAction::Confirm);
    assert_eq!(ui.get_mode(), AppMode::Options);
    assert_eq!(sheet.get_edit_path(), "/missing/amber.exe");
    sheet.set_edit_path(exe.to_str().unwrap().into());
    let obstacle = path.with_extension("json.tmp");
    fs::create_dir(&obstacle).unwrap();
    sheet.invoke_save_options();
    assert_eq!(ui.get_notice(), crate::NoticeKind::Save);
    assert_eq!(ui.get_mode(), AppMode::Options);
    assert_eq!(
        import::load_library(&path).unwrap().games[0].path,
        "/missing/amber.exe"
    );
    assert_eq!(sheet.get_edit_path(), exe.to_str().unwrap());
    fs::remove_dir(obstacle).unwrap();
    sheet.invoke_save_options();
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    assert!(!ui.get_current_locked());
    assert_eq!(
        import::load_library(&path).unwrap().games[0].path,
        exe.to_str().unwrap()
    );
    assert!(state.shared().launching.is_none());
}

#[test]
fn locate_missing_game_native_first_click_and_live_stop() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    crate::play::attach(&ui, &state);
    let window = ui.window();
    window.set_size(PhysicalSize::new(1360, 800));
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    let exe = paths::home_dir().join("amber");
    fs::copy("/bin/true", &exe).unwrap();
    {
        let mut app = state.shared();
        let game = &mut app.library.games[0];
        game.kind = arcana::model::GameKind::Native;
        game.path = "/missing/amber".into();
        game.runtime = "disable-runtime".into();
        app.save_library().unwrap();
    }
    publish(&ui, &state);
    advance_ms(16);
    advance_ms(800);
    window.take_snapshot().unwrap();
    let position = LogicalPosition::new(93., 649.);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    assert_eq!(ui.get_mode(), AppMode::Options);
    advance_ms(16);
    advance_ms(800);
    window.take_snapshot().unwrap();
    let sheet = ui.global::<SheetBridge>();
    let browsed = Rc::new(std::cell::Cell::new(0));
    let count = browsed.clone();
    sheet.on_pick_game_exe(move || count.set(count.get() + 1));
    let text: SharedString = slint::platform::Key::Return.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
    assert_eq!(browsed.get(), 1);
    let confirm =
        || crate::gamepad::apply_pad(&ui.as_weak(), &state, crate::gamepad::PadAction::Confirm);
    confirm();
    assert_eq!(browsed.get(), 2);
    sheet.set_edit_path(exe.to_str().unwrap().into());
    sheet.invoke_refresh_exe_warning();
    confirm();
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    let library = import::load_library(&paths::library_path()).unwrap();
    let game = &library.games[0];
    assert_eq!(game.path, exe.to_str().unwrap());
    assert_eq!(game.runtime, "disable-runtime");
    assert!(game.prefix.is_empty());
    assert!(!ui.get_current_locked());
    fs::remove_file(exe).unwrap();
    state.shared().live.insert(
        "amber".into(),
        LiveSession {
            started: Instant::now(),
            launched_at: now_unix(),
            pgid: None,
            pre_pgid: None,
            prev_last_played: String::new(),
            cancelled: false,
        },
    );
    publish(&ui, &state);
    assert!(ui.get_current_locked() && ui.get_current_running());
    ui.invoke_activate_shelf();
    assert!(ui.get_confirm_stop());
    assert_eq!(ui.get_mode(), AppMode::Shelf);
}

#[test]
fn settings_tabs_keep_the_draft_until_cancel_or_save() {
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    crate::settings::attach(&ui, &state);
    crate::art_panel::attach(&ui, &state);
    ui.invoke_request_settings();
    let sb = ui.global::<SettingsBridge>();
    let original = sb.get_set_verbose();
    sb.set_set_verbose(!original);
    let window = ui.window();
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    advance_ms(16);
    advance_ms(800);
    window.take_snapshot().unwrap();
    let position = LogicalPosition::new(330., 48.);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    assert_eq!(sb.get_tab(), 1);
    sb.set_set_env("FPS=60".into());
    crate::gamepad::apply_pad(&ui.as_weak(), &state, crate::gamepad::PadAction::FilterNext);
    assert_eq!(sb.get_tab(), 2);
    assert_eq!(sb.get_set_verbose(), !original);
    ui.invoke_close_panel();
    ui.invoke_request_settings();
    assert_eq!(sb.get_tab(), 0);
    assert_eq!(sb.get_set_verbose(), original);
    assert!(sb.get_set_env().is_empty());
    sb.set_tab(1);
    sb.set_set_env("FPS=60".into());
    sb.set_tab(2);
    sb.set_set_verbose(!original);
    sb.invoke_save_settings();
    let saved = import::load_settings(&paths::settings_path()).unwrap();
    assert_eq!(saved.verbose_logs, !original);
    assert_eq!(saved.global_env, "FPS=60");
}

#[test]
fn category_save_retries_without_partial_edits_or_lost_playtime() {
    use crate::{Categories, CategoryAction::*};
    if !isolated() {
        return;
    }
    let (ui, state) = fixture();
    super::attach(&ui, &state);
    publish(&ui, &state);
    let bridge = ui.global::<Categories>();
    let act = |action, text: &str| bridge.invoke_act(action, 0, text.into());
    act(Open, "");
    act(Manage, "");
    act(Create, "Coop");
    act(Pin, "");
    act(Toggle, "amber");
    act(Favorites, "");
    act(Toggle, "amber");
    act(Hidden, "");
    act(Toggle, "amber");

    let library = paths::library_path();
    let settings = paths::settings_path();
    let initial = state.shared().library.clone();
    let original_settings = state.shared().settings.clone();
    import::save_settings(&settings, &original_settings).unwrap();
    let external = save_session(&library, "amber", 13, now_unix()).unwrap();
    for path in [&library, &settings] {
        let obstacle = path.with_extension("json.tmp");
        fs::create_dir(&obstacle).unwrap();
        act(Save, "");
        fs::remove_dir(obstacle).unwrap();
        assert_eq!(ui.get_notice(), NoticeKind::Save);
        assert_eq!(ui.get_mode(), AppMode::CategoryManager);
        let app = state.shared();
        assert_eq!(app.library, initial);
        assert_eq!(app.saved_library, initial);
        assert_eq!(app.settings, original_settings);
        assert_eq!(import::load_library(&library).unwrap(), external);
        assert_eq!(import::load_settings(&settings).unwrap(), original_settings);
    }
    act(Save, "");
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    let saved = import::load_library(&library).unwrap();
    let game = &saved.games[0];
    assert_eq!(game.categories, ["Coop"]);
    assert!(!game.favorite);
    assert!(game.hidden);
    assert_eq!(game.playtime_seconds, 13);
    assert_eq!(state.shared().saved_library, saved);
    assert_eq!(
        import::load_settings(&settings).unwrap().pinned_categories,
        ["Coop"]
    );
}
