use slint::ComponentHandle;

use arcana::import;
use arcana::launch::PrefixTool;
use arcana::model::{AppSettings, HiddenRelock, StartupCategory, StartupGame};
use arcana::paths;

use crate::app_state::*;
use crate::shelf::publish;
use crate::stage::spawn_wallpapers;
use crate::{AppMode, ArtBridge, HiddenPinBridge, MainWindow, NoticeKind, SettingsBridge};

pub(crate) fn open_settings(ui: &MainWindow, state: &AppState) {
    let (settings, protons) = {
        let app = state.shared();
        (app.settings.clone(), app.protons.clone())
    };
    let sb = ui.global::<SettingsBridge>();
    sb.set_tab(0);
    sb.set_set_show_favorites(settings.filter_visibility.favorites);
    sb.set_set_show_recent(settings.filter_visibility.recently_played);
    sb.set_set_hidden_enabled(settings.filter_visibility.hidden_enabled);
    sb.set_disable_count(-1);
    sb.set_set_show_uncategorized(settings.filter_visibility.uncategorized);
    sb.set_edit_sgdb_key(settings.steamgriddb_api_key.clone().into());
    sb.set_edit_sgdb_nsfw(settings.steamgriddb_nsfw);
    ui.global::<SettingsBridge>()
        .set_set_prefix(settings.default_prefix.clone().into());
    ui.global::<SettingsBridge>().set_set_prefix_hint(
        paths::default_prefix_root()
            .to_string_lossy()
            .into_owned()
            .into(),
    );
    let proton_index = protons
        .iter()
        .position(|name| name == &settings.default_proton)
        .unwrap_or(0) as i32;
    ui.global::<SettingsBridge>()
        .set_set_proton_index(proton_index);
    ui.global::<SettingsBridge>()
        .set_set_gamemode(settings.default_gamemode);
    ui.global::<SettingsBridge>()
        .set_set_mangohud(settings.default_mangohud);
    ui.global::<SettingsBridge>()
        .set_set_gamescope(settings.default_gamescope);
    ui.global::<SettingsBridge>()
        .set_set_wayland(settings.wayland_driver);
    ui.global::<SettingsBridge>().set_set_wow64(settings.wow64);
    ui.global::<SettingsBridge>()
        .set_set_umu_update(settings.umu_auto_update);
    ui.global::<SettingsBridge>()
        .set_set_check_updates(settings.check_updates);
    let gpus = arcana::gpu::scan_gpus();
    let mut names = vec!["Default".to_string()];
    let mut slots = vec![String::new()];
    for gpu in &gpus {
        names.push(format!("{} ({})", gpu.name, gpu.slot));
        slots.push(gpu.slot.clone());
    }
    let gpu_index = slots
        .iter()
        .position(|slot| slot == &settings.gpu)
        .unwrap_or(0) as i32;
    state.ui_mut().gpu_slots = slots;
    ui.global::<SettingsBridge>()
        .set_set_gpus(string_model(&names));
    ui.global::<SettingsBridge>().set_set_gpu_index(gpu_index);
    ui.global::<SettingsBridge>()
        .set_set_env(settings.global_env.clone().into());
    ui.global::<SettingsBridge>()
        .set_set_verbose(settings.verbose_logs);
    ui.global::<SettingsBridge>()
        .set_set_language(match settings.language.as_str() {
            "en" => 1,
            "fr" => 2,
            _ => 0,
        });
    ui.global::<SettingsBridge>()
        .set_set_gamepad(settings.gamepad_navigation);
    ui.global::<SettingsBridge>()
        .set_set_store_badges(settings.show_store_badges);
    ui.global::<SettingsBridge>()
        .set_set_close_launch(settings.auto_close_on_launch);
    ui.global::<SettingsBridge>()
        .set_set_quit_steam(settings.quit_steam_on_close);
    ui.global::<SettingsBridge>()
        .set_set_tray(settings.system_tray);
    ui.global::<SettingsBridge>()
        .set_set_minimized(settings.start_minimized);
    ui.global::<SettingsBridge>()
        .set_set_start_fullscreen(settings.start_fullscreen);
    let categories = state.ui().categories.clone();
    ui.global::<SettingsBridge>()
        .set_set_startup_game(settings.startup_game.as_index());
    set_startup_categories(ui, &categories, &settings.startup_category);
    ui.global::<SettingsBridge>()
        .set_set_autostart(settings.autostart);
    ui.global::<SettingsBridge>()
        .set_set_shortcuts(settings.auto_create_shortcuts);
    ui.global::<SettingsBridge>()
        .set_set_hidden_lock(!settings.hidden_pin.is_empty());
    ui.global::<SettingsBridge>()
        .set_hidden_pin_set(!settings.hidden_pin.is_empty());
    ui.global::<SettingsBridge>()
        .set_set_hidden_relock(settings.hidden_relock.as_index());
    ui.global::<SettingsBridge>()
        .set_set_logs_size(arcana::model::format_bytes(arcana::backup::logs_bytes()).into());
    ui.global::<SettingsBridge>().set_proton_open(false);
    ui.set_mode(AppMode::Settings);
    set_notice(ui, NoticeKind::None, None);
}

pub(crate) fn set_startup_categories(
    ui: &MainWindow,
    categories: &[String],
    selected: &StartupCategory,
) {
    let settings = ui.global::<SettingsBridge>();
    settings.set_startup_category_names(string_model(&startup_category_names(ui, categories)));
    settings.set_set_startup_category(selected.as_combo_index(categories));
}

fn startup_category_names(ui: &MainWindow, categories: &[String]) -> Vec<String> {
    let mut names = Vec::with_capacity(4 + categories.len());
    for index in 0..4 {
        names.push(ui.invoke_startup_category_label(index).to_string());
    }
    names.extend(categories.iter().cloned());
    names
}

fn draft_language(window: &MainWindow) -> &'static str {
    match window.global::<SettingsBridge>().get_set_language() {
        1 => "en",
        2 => "fr",
        _ => "",
    }
}

fn apply_language(window: &MainWindow, state: &AppState, lang: &'static str) {
    if state.shared().lang == lang {
        return;
    }
    if slint::select_bundled_translation(lang).is_err() {
        return;
    }
    state.shared().lang = lang;
    let names = startup_category_names(window, &state.ui().categories);
    window
        .global::<SettingsBridge>()
        .set_startup_category_names(string_model(&names));
    crate::stage::sync_detail_meta(window, state);
    crate::tray::refresh_language();
}

pub(crate) fn apply_saved_language(window: &MainWindow, state: &AppState) {
    let lang = crate::ui_language(&state.shared().settings.language);
    apply_language(window, state, lang);
}

fn draft_settings(window: &MainWindow, state: &AppState) -> AppSettings {
    let gpu_index = window.global::<SettingsBridge>().get_set_gpu_index().max(0) as usize;
    let (gpu, categories) = {
        let ui_st = state.ui();
        (
            ui_st.gpu_slots.get(gpu_index).cloned().unwrap_or_default(),
            ui_st.categories.clone(),
        )
    };
    let proton_index = window
        .global::<SettingsBridge>()
        .get_set_proton_index()
        .max(0) as usize;
    let app = state.shared();
    let sb = window.global::<SettingsBridge>();
    AppSettings {
        filter_visibility: arcana::model::FilterVisibility {
            favorites: sb.get_set_show_favorites(),
            recently_played: sb.get_set_show_recent(),
            hidden_enabled: sb.get_set_hidden_enabled(),
            uncategorized: sb.get_set_show_uncategorized(),
        },
        steamgriddb_api_key: window
            .global::<SettingsBridge>()
            .get_edit_sgdb_key()
            .trim()
            .to_string(),
        steamgriddb_nsfw: window.global::<SettingsBridge>().get_edit_sgdb_nsfw(),
        default_prefix: window
            .global::<SettingsBridge>()
            .get_set_prefix()
            .trim()
            .to_string(),
        default_proton: app
            .protons
            .get(proton_index)
            .cloned()
            .unwrap_or_else(|| arcana::DEFAULT_PROTON.to_string()),
        default_gamemode: window.global::<SettingsBridge>().get_set_gamemode(),
        default_mangohud: window.global::<SettingsBridge>().get_set_mangohud(),
        default_gamescope: window.global::<SettingsBridge>().get_set_gamescope(),
        wayland_driver: window.global::<SettingsBridge>().get_set_wayland(),
        wow64: window.global::<SettingsBridge>().get_set_wow64(),
        umu_auto_update: window.global::<SettingsBridge>().get_set_umu_update(),
        gpu,
        global_env: window.global::<SettingsBridge>().get_set_env().to_string(),
        verbose_logs: window.global::<SettingsBridge>().get_set_verbose(),
        language: draft_language(window).to_string(),
        gamepad_navigation: window.global::<SettingsBridge>().get_set_gamepad(),
        keyboard_qwerty: app.settings.keyboard_qwerty,
        show_store_badges: window.global::<SettingsBridge>().get_set_store_badges(),
        auto_close_on_launch: window.global::<SettingsBridge>().get_set_close_launch(),
        quit_steam_on_close: window.global::<SettingsBridge>().get_set_quit_steam(),
        system_tray: window.global::<SettingsBridge>().get_set_tray(),
        start_minimized: window.global::<SettingsBridge>().get_set_minimized()
            && window.global::<SettingsBridge>().get_set_tray(),
        start_fullscreen: window.global::<SettingsBridge>().get_set_start_fullscreen(),
        startup_game: StartupGame::from_index(
            window.global::<SettingsBridge>().get_set_startup_game(),
        ),
        startup_category: StartupCategory::from_combo_index(
            window.global::<SettingsBridge>().get_set_startup_category(),
            &categories,
        ),
        last_selected_id: app.settings.last_selected_id.clone(),
        onboarding_done: app.settings.onboarding_done,
        pinned_categories: app.settings.pinned_categories.clone(),
        empty_categories: app.settings.empty_categories.clone(),
        game_sort: app.settings.game_sort,
        check_updates: window.global::<SettingsBridge>().get_set_check_updates(),
        autostart: window.global::<SettingsBridge>().get_set_autostart(),
        auto_create_shortcuts: window.global::<SettingsBridge>().get_set_shortcuts(),
        preview_volume: app.settings.preview_volume,
        preview_muted: app.settings.preview_muted,
        preview_quality: app.settings.preview_quality,
        hidden_pin: app.settings.hidden_pin.clone(),
        hidden_relock: app.settings.hidden_relock,
        hidden_pin_fails: app.settings.hidden_pin_fails,
        hidden_pin_window: app.settings.hidden_pin_window,
    }
}

enum PinWrite {
    Keep,
    Clear,
    SetHash(String),
}

pub(crate) fn save_settings_panel(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    if window.global::<SettingsBridge>().get_archive_phase() != crate::ArchivePhase::Idle
        || window.global::<SettingsBridge>().get_disable_count() >= 0
        || window.global::<HiddenPinBridge>().get_open()
    {
        return;
    }
    let current_hash = state.shared().settings.hidden_pin.clone();
    let want_lock = window.global::<SettingsBridge>().get_set_hidden_lock();
    if want_lock && current_hash.is_empty() {
        window.global::<SettingsBridge>().set_set_hidden_lock(false);
        commit_settings(&window, state, PinWrite::Keep, true);
        return;
    }
    if !want_lock && !current_hash.is_empty() {
        state.ui_mut().hidden_pin_pending = HiddenPinPending::SettingsClear { leave: true };
        crate::hidden_lock::open_modal(&window, state);
        return;
    }
    if want_lock && !current_hash.is_empty() {
        commit_settings(&window, state, PinWrite::Keep, true);
        return;
    }
    commit_settings(&window, state, PinWrite::Clear, true);
}

pub(crate) fn confirm_disable_hidden(ui: &MainWindow, state: &AppState) {
    let count = state
        .shared()
        .library
        .games
        .iter()
        .filter(|game| game.hidden)
        .count();
    ui.global::<SettingsBridge>()
        .set_disable_count(count as i32);
}

fn toggle_hidden(ui: &MainWindow, state: &AppState) {
    let sb = ui.global::<SettingsBridge>();
    if ui.get_mode() != AppMode::Settings
        || ui.global::<HiddenPinBridge>().get_open()
        || sb.get_disable_count() >= 0
    {
        return;
    }
    if !sb.get_set_hidden_enabled() || !sb.get_hidden_enabled() {
        sb.set_set_hidden_enabled(!sb.get_set_hidden_enabled());
        return;
    }
    if !state.shared().settings.hidden_pin.is_empty() {
        state.ui_mut().hidden_pin_pending = HiddenPinPending::DisableHidden;
        crate::hidden_lock::open_modal(ui, state);
    } else {
        confirm_disable_hidden(ui, state);
    }
}

pub(crate) fn toggle_hidden_lock(ui: &MainWindow, state: &AppState) {
    if ui.get_mode() != AppMode::Settings || ui.global::<HiddenPinBridge>().get_open() {
        return;
    }
    let want = ui.global::<SettingsBridge>().get_set_hidden_lock();
    let has = !state.shared().settings.hidden_pin.is_empty();
    if want == has {
        return;
    }
    if want {
        state.ui_mut().hidden_pin_pending = HiddenPinPending::SettingsSetup {
            first: String::new(),
            replacing: false,
        };
    } else {
        state.ui_mut().hidden_pin_pending = HiddenPinPending::SettingsClear { leave: false };
    }
    crate::hidden_lock::open_modal(ui, state);
}

pub(crate) fn change_hidden_pin(ui: &MainWindow, state: &AppState) {
    if ui.get_mode() != AppMode::Settings || ui.global::<HiddenPinBridge>().get_open() {
        return;
    }
    if state.shared().settings.hidden_pin.is_empty() {
        return;
    }
    state.ui_mut().hidden_pin_pending = HiddenPinPending::SettingsChange;
    crate::hidden_lock::open_modal(ui, state);
}

pub(crate) fn finish_hidden_pin_save(
    window: &MainWindow,
    state: &AppState,
    new_hash: Option<String>,
    leave: bool,
) {
    match new_hash {
        None => commit_settings(window, state, PinWrite::Clear, leave),
        Some(hash) => commit_settings(window, state, PinWrite::SetHash(hash), leave),
    }
}

fn commit_settings(window: &MainWindow, state: &AppState, write: PinWrite, leave: bool) {
    let mut next = draft_settings(window, state);
    next.hidden_relock =
        HiddenRelock::from_index(window.global::<SettingsBridge>().get_set_hidden_relock());
    match &write {
        PinWrite::Keep => {}
        PinWrite::Clear => {
            next.hidden_pin.clear();
            next.hidden_relock = HiddenRelock::LeaveHidden;
            next.hidden_pin_fails = 0;
            next.hidden_pin_window = 0;
        }
        PinWrite::SetHash(hash) => next.hidden_pin = hash.clone(),
    }
    let reset = !matches!(write, PinWrite::Keep);
    (next.hidden_pin_fails, next.hidden_pin_window) = if reset {
        (0, 0)
    } else {
        state.ui().hidden_pin_tries.saved()
    };
    let (art_changed, has_key, hidden_changed) = {
        let mut app = state.shared();
        // A PIN change can be committed while the language is still a preview.
        if !leave {
            next.language.clone_from(&app.settings.language);
            next.filter_visibility
                .clone_from(&app.settings.filter_visibility);
        }
        let art_changed = app.settings.steamgriddb_api_key != next.steamgriddb_api_key
            || app.settings.steamgriddb_nsfw != next.steamgriddb_nsfw;
        let has_key = !next.steamgriddb_api_key.is_empty();
        if import::save_settings(&app.settings_path, &next).is_err() {
            set_notice(window, NoticeKind::Save, None);
            if reset {
                window
                    .global::<SettingsBridge>()
                    .set_set_hidden_lock(!app.settings.hidden_pin.is_empty());
            }
            return;
        }
        let hidden_changed =
            next.filter_visibility.hidden_enabled != app.settings.filter_visibility.hidden_enabled;
        app.settings = next.clone();
        if reset || hidden_changed {
            let mut ui = state.ui_mut();
            ui.hidden_unlocked = false;
            ui.hidden_unlocked_at = None;
            if reset {
                ui.hidden_pin_tries.clear();
            }
        }
        set_notice(window, NoticeKind::None, None);
        (art_changed, has_key, hidden_changed)
    };
    window
        .global::<SettingsBridge>()
        .set_show_store_badges(next.show_store_badges);
    crate::gamepad::set_gamepad(window, next.gamepad_navigation);
    let _ = import::sync_autostart(&next);
    crate::tray::apply(window, state);
    if !next.system_tray && !window.window().is_visible() {
        crate::play::reveal_window(window, state);
    }
    window.global::<ArtBridge>().set_has_sgdb_key(has_key);
    let locked = !next.hidden_pin.is_empty();
    window.global::<SettingsBridge>().set_hidden_pin_set(locked);
    window
        .global::<SettingsBridge>()
        .set_set_hidden_lock(locked);
    if matches!(write, PinWrite::SetHash(_)) {
        crate::shelf::relock_hidden(window, state);
    }
    if art_changed {
        spawn_wallpapers(window.as_weak(), state.clone());
    }
    if leave {
        crate::shelf::sync_filter_bar(window, &next.filter_visibility);
        if !next.filter_visibility.shows(&state.ui().filter) {
            crate::shelf::request_filter(window, state, 0);
        } else if hidden_changed {
            publish(window, state);
        }
        apply_saved_language(window, state);
        window.set_mode(AppMode::Shelf);
    }
}

pub(crate) fn run_default_tool(ui: &slint::Weak<MainWindow>, state: &AppState, tool: PrefixTool) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let settings = draft_settings(&window, state);
    let game = crate::file_launch::default_game(&settings, "", "");
    let _ = std::fs::create_dir_all(&game.prefix);
    let name = arcana::proton::proton_name("", &settings.default_proton);
    let ui_done = ui.clone();
    let shared_done = state.shared.clone();
    crate::fetch::start(
        ui.clone(),
        game.title.clone(),
        name,
        settings.umu_auto_update,
        move |outcome| {
            let Some(window) = ui_done.upgrade() else {
                return;
            };
            let ready = match outcome.result {
                Ok(ready) => ready,
                Err(fail) => {
                    window.set_mode(outcome.previous_mode);
                    crate::fetch::show_fetch_fail(&window, fail);
                    return;
                }
            };
            window.set_mode(outcome.previous_mode);
            let mut tools = shared_done.lock().expect("shared state").tools.clone();
            tools.umu = ready.umu;
            let defaults = crate::launch_defaults(&settings);
            crate::tool_launch::spawn_prepared_tool(
                &window,
                &game,
                &ready.proton,
                &tools,
                tool,
                &defaults,
                false,
            );
        },
    );
}

pub(crate) fn launch_default_from_ui(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(file) = rfd::FileDialog::new()
        .add_filter("Windows", &["exe", "msi", "bat", "reg"])
        .pick_file()
    else {
        return;
    };
    let Ok(session) = arcana::backup::active_session() else {
        set_notice(&window, NoticeKind::Start, None);
        return;
    };
    let settings = draft_settings(&window, state);
    let name = arcana::proton::proton_name("", &settings.default_proton);
    let title = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Windows".into());
    set_notice(&window, NoticeKind::None, None);
    let ui_done = ui.clone();
    let shared_done = state.shared.clone();
    crate::fetch::start(
        ui.clone(),
        title,
        name,
        settings.umu_auto_update,
        move |outcome| {
            let Some(window) = ui_done.upgrade() else {
                return;
            };
            let ready = match outcome.result {
                Ok(ready) => ready,
                Err(fail) => {
                    window.set_mode(outcome.previous_mode);
                    crate::fetch::show_fetch_fail(&window, fail);
                    return;
                }
            };
            window.set_mode(outcome.previous_mode);
            let mut tools = shared_done.lock().expect("shared state").tools.clone();
            tools.umu = ready.umu;
            let proton = ready.proton;
            let ui_worker = ui_done.clone();
            let shared_worker = shared_done.clone();
            std::thread::spawn(move || {
                let result =
                    crate::file_launch::run_default_file(&settings, &tools, &file, &proton);
                crate::archive_panel::dispatch_write(
                    ui_worker,
                    shared_worker.clone(),
                    move |window| {
                        let _session = session;
                        match result {
                            Ok(Some(adopted)) => {
                                let mut app = shared_worker.lock().expect("shared state");
                                if crate::file_launch::adopt_shortcut(
                                    &mut app.library,
                                    &settings,
                                    &adopted,
                                )
                                .is_ok()
                                {
                                    save_library_noticing(&window, &mut app);
                                }
                                drop(app);
                                with_app_state(&shared_worker, |state| {
                                    publish(&window, state);
                                });
                            }
                            Ok(None) => {}
                            Err(_) => set_notice(&window, NoticeKind::Start, None),
                        }
                    },
                );
            });
        },
    );
}

pub(crate) fn pick_prefix(ui: &MainWindow) {
    let current = ui.global::<SettingsBridge>().get_set_prefix().to_string();
    let mut dialog = rfd::FileDialog::new();
    if !current.trim().is_empty() {
        dialog = dialog.set_directory(&current);
    }
    if let Some(dir) = dialog.pick_folder() {
        ui.global::<SettingsBridge>()
            .set_set_prefix(dir.to_string_lossy().to_string().into());
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_settings(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_settings(&ui, &ui_state);
        }
    });
    let sb = ui.global::<SettingsBridge>();
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_preview_language(move || {
        if let Some(window) = ui_weak.upgrade() {
            apply_language(
                &window,
                &ui_state,
                crate::ui_language(draft_language(&window)),
            );
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_save_settings(move || save_settings_panel(&ui_weak, &ui_state));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_toggle_hidden(move || {
        if let Some(ui) = ui_weak.upgrade() {
            toggle_hidden(&ui, &ui_state);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_toggle_hidden_lock(move || {
        if let Some(ui) = ui_weak.upgrade() {
            toggle_hidden_lock(&ui, &ui_state);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_change_hidden_pin(move || {
        if let Some(ui) = ui_weak.upgrade() {
            change_hidden_pin(&ui, &ui_state);
        }
    });
    let ui_weak = ui.as_weak();
    sb.on_pick_prefix(move || {
        if let Some(ui) = ui_weak.upgrade() {
            pick_prefix(&ui);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_default_winecfg(move || run_default_tool(&ui_weak, &ui_state, PrefixTool::Winecfg));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_default_winetricks(move || run_default_tool(&ui_weak, &ui_state, PrefixTool::Winetricks));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_default_run(move || launch_default_from_ui(&ui_weak, &ui_state));
    let ui_weak = ui.as_weak();
    sb.on_clear_logs(move || {
        arcana::backup::clear_logs();
        if let Some(ui) = ui_weak.upgrade() {
            ui.global::<SettingsBridge>()
                .set_set_logs_size(arcana::model::format_bytes(0).into());
        }
    });
}
