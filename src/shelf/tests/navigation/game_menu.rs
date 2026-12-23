use super::*;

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
