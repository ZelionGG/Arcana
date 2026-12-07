use std::sync::{Arc, Mutex};

use slint::ComponentHandle;

use arcana::hidden_pin;
use arcana::import;
use arcana::launch::{plan_game_with, plan_tool_with, spawn, PrefixTool};
use arcana::model::{AppSettings, GameKind, HiddenRelock, StartupCategory, StartupGame};
use arcana::paths;

use crate::app_state::*;
use crate::shelf::publish;
use crate::stage::spawn_wallpapers;
use crate::MainWindow;

pub(crate) fn open_settings(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let (settings, protons) = {
        let app = state.lock().expect("library");
        (app.settings.clone(), app.protons.clone())
    };
    ui.set_edit_sgdb_key(settings.steamgriddb_api_key.clone().into());
    ui.set_edit_sgdb_nsfw(settings.steamgriddb_nsfw);
    ui.set_set_prefix(settings.default_prefix.clone().into());
    ui.set_set_prefix_hint(
        paths::default_prefix_root()
            .to_string_lossy()
            .into_owned()
            .into(),
    );
    let proton_index = protons
        .iter()
        .position(|name| name == &settings.default_proton)
        .unwrap_or(0) as i32;
    ui.set_set_proton_index(proton_index);
    ui.set_set_gamemode(settings.default_gamemode);
    ui.set_set_mangohud(settings.default_mangohud);
    ui.set_set_gamescope(settings.default_gamescope);
    ui.set_set_wayland(settings.wayland_driver);
    ui.set_set_wow64(settings.wow64);
    ui.set_set_umu_update(settings.umu_auto_update);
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
    state.lock().expect("library").gpu_slots = slots;
    ui.set_set_gpus(string_model(&names));
    ui.set_set_gpu_index(gpu_index);
    ui.set_set_env(settings.global_env.clone().into());
    ui.set_set_verbose(settings.verbose_logs);
    ui.set_set_language(match settings.language.as_str() {
        "en" => 1,
        "fr" => 2,
        _ => 0,
    });
    ui.set_set_gamepad(settings.gamepad_navigation);
    ui.set_set_close_launch(settings.auto_close_on_launch);
    ui.set_set_quit_steam(settings.quit_steam_on_close);
    ui.set_set_tray(settings.system_tray);
    ui.set_set_minimized(settings.start_minimized);
    ui.set_set_start_fullscreen(settings.start_fullscreen);
    let categories = state.lock().expect("library").categories.clone();
    ui.set_set_startup_game(settings.startup_game.as_index());
    ui.set_startup_category_names(string_model(&startup_category_names(ui, &categories)));
    ui.set_set_startup_category(settings.startup_category.as_combo_index(&categories));
    ui.set_set_autostart(settings.autostart);
    ui.set_set_shortcuts(settings.auto_create_shortcuts);
    ui.set_set_hidden_lock(!settings.hidden_pin.is_empty());
    ui.set_hidden_pin_set(!settings.hidden_pin.is_empty());
    ui.set_set_hidden_relock(settings.hidden_relock.as_index());
    ui.set_set_logs_size(format_bytes(arcana::backup::logs_bytes()).into());
    ui.set_proton_open(false);
    ui.set_mode(MODE_SETTINGS);
    ui.set_notice(0);
}

fn startup_category_names(ui: &MainWindow, categories: &[String]) -> Vec<String> {
    let mut names = Vec::with_capacity(4 + categories.len());
    for index in 0..4 {
        names.push(ui.invoke_startup_category_label(index).to_string());
    }
    names.extend(categories.iter().cloned());
    names
}

fn draft_settings(window: &MainWindow, state: &Arc<Mutex<AppState>>) -> AppSettings {
    let gpu_index = window.get_set_gpu_index().max(0) as usize;
    let gpu = state
        .lock()
        .expect("library")
        .gpu_slots
        .get(gpu_index)
        .cloned()
        .unwrap_or_default();
    let proton_index = window.get_set_proton_index().max(0) as usize;
    let language = match window.get_set_language() {
        1 => "en",
        2 => "fr",
        _ => "",
    };
    let app = state.lock().expect("library");
    let categories = app.categories.clone();
    AppSettings {
        steamgriddb_api_key: window.get_edit_sgdb_key().trim().to_string(),
        steamgriddb_nsfw: window.get_edit_sgdb_nsfw(),
        default_prefix: window.get_set_prefix().trim().to_string(),
        default_proton: app
            .protons
            .get(proton_index)
            .cloned()
            .unwrap_or_else(|| arcana::DEFAULT_PROTON.to_string()),
        default_gamemode: window.get_set_gamemode(),
        default_mangohud: window.get_set_mangohud(),
        default_gamescope: window.get_set_gamescope(),
        wayland_driver: window.get_set_wayland(),
        wow64: window.get_set_wow64(),
        umu_auto_update: window.get_set_umu_update(),
        gpu,
        global_env: window.get_set_env().to_string(),
        verbose_logs: window.get_set_verbose(),
        language: language.to_string(),
        gamepad_navigation: window.get_set_gamepad(),
        auto_close_on_launch: window.get_set_close_launch(),
        quit_steam_on_close: window.get_set_quit_steam(),
        system_tray: window.get_set_tray(),
        start_minimized: window.get_set_minimized() && window.get_set_tray(),
        start_fullscreen: window.get_set_start_fullscreen(),
        startup_game: StartupGame::from_index(window.get_set_startup_game()),
        startup_category: StartupCategory::from_combo_index(
            window.get_set_startup_category(),
            &categories,
        ),
        last_selected_id: app.settings.last_selected_id.clone(),
        onboarding_done: app.settings.onboarding_done,
        autostart: window.get_set_autostart(),
        auto_create_shortcuts: window.get_set_shortcuts(),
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
    Set(String),
}

pub(crate) fn save_settings_panel(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    if window.get_hidden_pin_open() {
        return;
    }
    let current_hash = state.lock().expect("library").settings.hidden_pin.clone();
    let want_lock = window.get_set_hidden_lock();
    if want_lock && current_hash.is_empty() {
        window.set_set_hidden_lock(false);
        commit_settings(&window, state, PinWrite::Keep, true);
        return;
    }
    if !want_lock && !current_hash.is_empty() {
        state.lock().expect("library").hidden_pin_pending =
            HiddenPinPending::SettingsClear { leave: true };
        crate::hidden_lock::open_modal(&window, state);
        return;
    }
    if want_lock && !current_hash.is_empty() {
        commit_settings(&window, state, PinWrite::Keep, true);
        return;
    }
    commit_settings(&window, state, PinWrite::Clear, true);
}

pub(crate) fn toggle_hidden_lock(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    if ui.get_mode() != MODE_SETTINGS || ui.get_hidden_pin_open() {
        return;
    }
    let want = ui.get_set_hidden_lock();
    let has = !state
        .lock()
        .expect("library")
        .settings
        .hidden_pin
        .is_empty();
    if want == has {
        return;
    }
    if want {
        state.lock().expect("library").hidden_pin_pending = HiddenPinPending::SettingsSetup {
            first: String::new(),
            replacing: false,
        };
    } else {
        state.lock().expect("library").hidden_pin_pending =
            HiddenPinPending::SettingsClear { leave: false };
    }
    crate::hidden_lock::open_modal(ui, state);
}

pub(crate) fn change_hidden_pin(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    if ui.get_mode() != MODE_SETTINGS || ui.get_hidden_pin_open() {
        return;
    }
    if state
        .lock()
        .expect("library")
        .settings
        .hidden_pin
        .is_empty()
    {
        return;
    }
    state.lock().expect("library").hidden_pin_pending = HiddenPinPending::SettingsChange;
    crate::hidden_lock::open_modal(ui, state);
}

pub(crate) fn finish_hidden_pin_save(
    window: &MainWindow,
    state: &Arc<Mutex<AppState>>,
    new_pin: Option<String>,
    leave: bool,
) {
    match new_pin {
        None => commit_settings(window, state, PinWrite::Clear, leave),
        Some(pin) => commit_settings(window, state, PinWrite::Set(pin), leave),
    }
}

fn commit_settings(
    window: &MainWindow,
    state: &Arc<Mutex<AppState>>,
    write: PinWrite,
    leave: bool,
) {
    let mut next = draft_settings(window, state);
    next.hidden_relock = HiddenRelock::from_index(window.get_set_hidden_relock());
    match &write {
        PinWrite::Keep => {}
        PinWrite::Clear => {
            next.hidden_pin.clear();
            next.hidden_relock = HiddenRelock::LeaveHidden;
            next.hidden_pin_fails = 0;
            next.hidden_pin_window = 0;
        }
        PinWrite::Set(pin) => match hidden_pin::hash_pin(pin) {
            Ok(hash) => next.hidden_pin = hash,
            Err(_) => return,
        },
    }
    let (art_changed, has_key) = {
        let mut app = state.lock().expect("library");
        let art_changed = app.settings.steamgriddb_api_key != next.steamgriddb_api_key
            || app.settings.steamgriddb_nsfw != next.steamgriddb_nsfw;
        let has_key = !next.steamgriddb_api_key.is_empty();
        match &write {
            PinWrite::Clear => {
                app.hidden_unlocked = false;
                app.hidden_unlocked_at = None;
                app.hidden_pin_tries.clear();
            }
            PinWrite::Set(_) => {
                app.hidden_unlocked = false;
                app.hidden_unlocked_at = None;
                app.hidden_pin_tries.clear();
            }
            PinWrite::Keep => {}
        }
        let (fails, window) = app.hidden_pin_tries.saved();
        next.hidden_pin_fails = fails;
        next.hidden_pin_window = window;
        app.settings = next.clone();
        let _ = import::save_settings(&app.settings_path, &app.settings);
        (art_changed, has_key)
    };
    crate::play::set_gamepad(next.gamepad_navigation);
    let _ = import::sync_autostart(&next);
    crate::tray::apply(window, state);
    if !next.system_tray && !window.window().is_visible() {
        crate::play::reveal_window(window, state);
    }
    window.set_has_sgdb_key(has_key);
    let locked = !next.hidden_pin.is_empty();
    window.set_hidden_pin_set(locked);
    window.set_set_hidden_lock(locked);
    if matches!(write, PinWrite::Set(_)) {
        crate::shelf::relock_hidden(window, state);
    }
    if art_changed {
        spawn_wallpapers(window.as_weak(), state.clone());
    }
    if leave {
        window.set_mode(MODE_SHELF);
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn default_game(settings: &AppSettings, path: &str, arguments: &str) -> arcana::model::Game {
    let prefix = paths::effective_prefix_root(&settings.default_prefix).join("default");
    arcana::model::Game {
        id: "default".into(),
        title: "Default".into(),
        kind: GameKind::Umu,
        path: path.into(),
        prefix: prefix.to_string_lossy().into_owned(),
        proton: String::new(),
        umu_game_id: "umu-arcana-default".into(),
        launch_arguments: String::new(),
        game_arguments: arguments.into(),
        pre_launch: String::new(),
        gamemode: settings.default_gamemode,
        mangohud: settings.default_mangohud,
        gamescope: settings.default_gamescope,
        hidden: false,
        favorite: false,
        categories: Vec::new(),
        cover: String::new(),
        banner: String::new(),
        icon: String::new(),
        logo: String::new(),
        cover_mode: arcana::model::ArtMode::Auto,
        banner_mode: arcana::model::ArtMode::Auto,
        logo_mode: arcana::model::ArtMode::Auto,
        genres: Vec::new(),
        release_year: String::new(),
        screenshots: Vec::new(),
        trailers: Vec::new(),
        trailers_checked: false,
        playtime_seconds: 0,
        last_session_seconds: 0,
        last_played: String::new(),
        runtime: String::new(),
    }
}

pub(crate) fn run_default_tool(
    ui: &slint::Weak<MainWindow>,
    state: &Arc<Mutex<AppState>>,
    tool: PrefixTool,
) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let settings = draft_settings(&window, state);
    let game = default_game(&settings, "", "");
    let _ = std::fs::create_dir_all(&game.prefix);
    let name = arcana::proton::proton_name("", &settings.default_proton);
    let ui_done = ui.clone();
    let state_done = state.clone();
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
                    show_fetch_fail(&window, fail);
                    return;
                }
            };
            window.set_mode(outcome.previous_mode);
            let mut tools = state_done.lock().expect("library").tools.clone();
            tools.umu = ready.umu;
            let plan = plan_tool_with(
                &game,
                &ready.proton,
                &tools,
                tool,
                &crate::launch_defaults(&settings),
            );
            match spawn(&plan) {
                Ok(mut spawned) => {
                    std::thread::spawn(move || {
                        let _ = spawned.child.wait();
                    });
                }
                Err(_) => window.set_notice(NOTICE_START),
            }
        },
    );
}

pub(crate) fn launch_windows_file(path: &std::path::Path) -> Result<(), String> {
    let settings = import::load_settings(&paths::settings_path());
    let (library_path, mut library) = crate::open_library()?;
    let name = arcana::proton::proton_name("", &settings.default_proton);
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let prepared = arcana::runtime::prepare(
        &name,
        arcana::runtime::Prepare {
            refresh: settings.umu_auto_update,
            runtimes: true,
            proton: true,
        },
        &cancel,
        crate::report_fetch,
    )
    .map_err(|stop| crate::prepare_error(stop, &name))?;
    let mut tools = crate::discover_tools();
    tools.umu = prepared.umu;
    run_default_file(&settings, &tools, &mut library, path, &prepared.proton)?;
    import::save_library(&library_path, &library)
}

fn run_default_file(
    settings: &AppSettings,
    tools: &arcana::launch::ToolPaths,
    library: &mut arcana::model::Library,
    path: &std::path::Path,
    proton: &std::path::Path,
) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (exe, args) = if ext == "reg" {
        ("regedit".to_string(), path.to_string_lossy().into_owned())
    } else {
        (path.to_string_lossy().into_owned(), String::new())
    };
    let game = default_game(settings, &exe, &args);
    let _ = std::fs::create_dir_all(&game.prefix);
    let defaults = crate::launch_defaults(settings);
    let plan = plan_game_with(&game, Some(proton), tools, &defaults)?;
    let prefix = std::path::PathBuf::from(&game.prefix);
    let before = if settings.auto_create_shortcuts && ext != "reg" {
        arcana::lnk::list_prefix_shortcuts(&prefix)
    } else {
        Vec::new()
    };
    let mut spawned = spawn(&plan)?;
    let _ = spawned.child.wait();
    if settings.auto_create_shortcuts {
        if let Some(found) = arcana::lnk::newest_game_exe(&prefix, &before) {
            adopt_shortcut(library, settings, &prefix, &found.name, &found.target)?;
        }
    }
    Ok(())
}

fn adopt_shortcut(
    library: &mut arcana::model::Library,
    settings: &AppSettings,
    prefix: &std::path::Path,
    title: &str,
    exe: &std::path::Path,
) -> Result<(), String> {
    let id = arcana::model::unique_id(&arcana::model::slugify(title), &library.ids());
    let mut game = default_game(settings, &exe.to_string_lossy(), "");
    game.id = id.clone();
    game.title = title.to_string();
    game.prefix = prefix.to_string_lossy().into_owned();
    game.proton = String::new();
    game.umu_game_id = format!("umu-arcana-{id}");
    let exe_path = std::env::current_exe().map_err(|error| error.to_string())?;
    let _ = import::write_shortcut(&game, &paths::applications_dir(), &exe_path);
    library.games.push(game);
    Ok(())
}

pub(crate) fn launch_default_from_ui(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(file) = rfd::FileDialog::new()
        .add_filter("Windows", &["exe", "msi", "bat", "reg"])
        .pick_file()
    else {
        return;
    };
    let settings = draft_settings(&window, state);
    let name = arcana::proton::proton_name("", &settings.default_proton);
    let title = file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Windows".into());
    window.set_notice(0);
    let ui_done = ui.clone();
    let state_done = state.clone();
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
                    show_fetch_fail(&window, fail);
                    return;
                }
            };
            window.set_mode(outcome.previous_mode);
            let mut tools = state_done.lock().expect("library").tools.clone();
            tools.umu = ready.umu;
            let proton = ready.proton;
            let ui_worker = ui_done.clone();
            let state_worker = state_done.clone();
            std::thread::spawn(move || {
                let mut library = state_worker.lock().expect("library").library.clone();
                let result = run_default_file(&settings, &tools, &mut library, &file, &proton);
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(window) = ui_worker.upgrade() else {
                        return;
                    };
                    match result {
                        Ok(()) => {
                            let mut app = state_worker.lock().expect("library");
                            app.library = library;
                            let _ = import::save_library(&app.library_path, &app.library);
                            drop(app);
                            publish(&window, &state_worker);
                        }
                        Err(_) => window.set_notice(NOTICE_START),
                    }
                });
            });
        },
    );
}

pub(crate) fn show_fetch_fail(window: &MainWindow, fail: crate::fetch::FetchFail) {
    match fail {
        crate::fetch::FetchFail::Proton => window.set_notice(NOTICE_PROTON),
        crate::fetch::FetchFail::Umu => window.set_notice(NOTICE_UMU),
        crate::fetch::FetchFail::Cancelled => {}
    }
}

pub(crate) fn pick_prefix(ui: &MainWindow) {
    let current = ui.get_set_prefix().to_string();
    let mut dialog = rfd::FileDialog::new();
    if !current.trim().is_empty() {
        dialog = dialog.set_directory(&current);
    }
    if let Some(dir) = dialog.pick_folder() {
        ui.set_set_prefix(dir.to_string_lossy().to_string().into());
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_settings(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_settings(&ui, &ui_state);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_save_settings(move || save_settings_panel(&ui_weak, &ui_state));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_toggle_hidden_lock(move || {
        if let Some(ui) = ui_weak.upgrade() {
            toggle_hidden_lock(&ui, &ui_state);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_change_hidden_pin(move || {
        if let Some(ui) = ui_weak.upgrade() {
            change_hidden_pin(&ui, &ui_state);
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_pick_prefix(move || {
        if let Some(ui) = ui_weak.upgrade() {
            pick_prefix(&ui);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_default_winecfg(move || run_default_tool(&ui_weak, &ui_state, PrefixTool::Winecfg));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_default_winetricks(move || run_default_tool(&ui_weak, &ui_state, PrefixTool::Winetricks));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_default_run(move || launch_default_from_ui(&ui_weak, &ui_state));
    let ui_weak = ui.as_weak();
    ui.on_clear_logs(move || {
        arcana::backup::clear_logs();
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_set_logs_size(format_bytes(0).into());
        }
    });
}
