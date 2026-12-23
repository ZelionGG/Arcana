use super::*;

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
