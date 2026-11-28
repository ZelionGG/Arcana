use std::sync::{Arc, Mutex};

use slint::ComponentHandle;

use arcana::import::{self, save_library};
use arcana::launch::{plan_game_with, plan_tool_with, spawn, PrefixTool};
use arcana::model::{AppSettings, GameKind};
use arcana::paths;

use crate::app_state::*;
use crate::shelf::publish;
use crate::stage::spawn_wallpapers;
use crate::MainWindow;

fn open_options(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let app = state.lock().expect("library");
    let Some(id) = selected_id(&app) else {
        return;
    };
    let Some(game) = app.library.games.iter().find(|game| game.id == id) else {
        return;
    };
    let custom = !game.proton.trim().is_empty();
    let shown = if custom {
        game.proton.as_str()
    } else {
        app.settings.default_proton.as_str()
    };
    let index = app
        .protons
        .iter()
        .position(|name| name == shown)
        .unwrap_or(0) as i32;
    ui.set_edit_proton_custom(custom);
    ui.set_edit_proton_index(index);
    ui.set_runtime_names(string_model(&crate::art_panel::runtime_labels(&app.lang)));
    ui.set_edit_runtime_index(crate::art_panel::runtime_index(&game.runtime));
    ui.set_edit_gamemode(game.gamemode);
    ui.set_edit_mangohud(game.mangohud);
    ui.set_edit_gamescope(game.gamescope);
    ui.set_edit_path(game.path.clone().into());
    ui.set_edit_prefix(game.prefix.clone().into());
    ui.set_edit_path_missing(exe_missing(&game.path));
    ui.set_edit_arguments(game.launch_arguments.clone().into());
    ui.set_edit_prelaunch(game.pre_launch.clone().into());
    ui.set_edit_category(game.categories.join(", ").into());
    ui.set_edit_hidden(game.hidden);
    ui.set_delete_ask(false);
    ui.set_delete_prefix(false);
    ui.set_mode(1);
    ui.set_notice(0);
}

fn save_options(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let id = {
        let app = state.lock().expect("library");
        let Some(id) = selected_id(&app) else {
            return;
        };
        id
    };
    let proton_index = window.get_edit_proton_index().max(0) as usize;
    let steam = window.get_current_steam();
    let edited_path = window.get_edit_path().to_string();
    let edited_prefix = window.get_edit_prefix().to_string();
    window.set_edit_path_missing(exe_missing(&edited_path));
    let decision = {
        let mut app = state.lock().expect("library");
        let proton = if steam {
            None
        } else {
            app.protons.get(proton_index).cloned()
        };
        let running = app.live.contains_key(&id);
        let Some(game) = app.library.games.iter_mut().find(|game| game.id == id) else {
            return;
        };
        let decision = launch_paths(
            game.kind == GameKind::Umu,
            running,
            &game.path,
            &game.prefix,
            &edited_path,
            &edited_prefix,
        );
        if !steam && game.kind != GameKind::Native {
            game.proton = if window.get_edit_proton_custom() {
                proton.unwrap_or_default()
            } else {
                String::new()
            };
        }
        if game.kind == GameKind::Native {
            game.runtime =
                crate::art_panel::runtime_at(window.get_edit_runtime_index()).to_string();
        }
        if !steam {
            game.gamemode = window.get_edit_gamemode();
            game.mangohud = window.get_edit_mangohud();
            game.gamescope = window.get_edit_gamescope();
            game.launch_arguments = window.get_edit_arguments().to_string();
            game.pre_launch = window.get_edit_prelaunch().to_string();
        }
        game.categories = window
            .get_edit_category()
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect();
        game.hidden = window.get_edit_hidden();
        if game.kind == GameKind::Umu {
            game.path = decision.path;
            game.prefix = decision.prefix;
        }
        let keep_open = decision.keep_open;
        let running_notice = decision.running_notice;
        let _ = save_library(&app.library_path, &app.library);
        (keep_open, running_notice)
    };
    let (keep_open, running_notice) = decision;
    if keep_open {
        publish(&window, state);
        return;
    }
    if running_notice {
        window.set_notice(NOTICE_PATHS);
    }
    window.set_mode(0);
    publish(&window, state);
}

struct LaunchPaths {
    path: String,
    prefix: String,
    keep_open: bool,
    running_notice: bool,
}

fn launch_paths(
    windows: bool,
    running: bool,
    previous_path: &str,
    previous_prefix: &str,
    edited_path: &str,
    edited_prefix: &str,
) -> LaunchPaths {
    if !windows {
        return LaunchPaths {
            path: previous_path.to_string(),
            prefix: previous_prefix.to_string(),
            keep_open: false,
            running_notice: false,
        };
    }
    let edited_path = edited_path.trim();
    let edited_prefix = edited_prefix.trim();
    if running {
        let changed =
            edited_path != previous_path.trim() || edited_prefix != previous_prefix.trim();
        return LaunchPaths {
            path: previous_path.to_string(),
            prefix: previous_prefix.to_string(),
            keep_open: false,
            running_notice: changed,
        };
    }
    let prefix_empty = edited_prefix.is_empty();
    LaunchPaths {
        path: edited_path.to_string(),
        prefix: if prefix_empty {
            previous_prefix.to_string()
        } else {
            edited_prefix.to_string()
        },
        keep_open: prefix_empty,
        running_notice: false,
    }
}

fn exe_missing(path: &str) -> bool {
    let path = path.trim();
    path.is_empty() || !std::path::Path::new(path).is_file()
}

fn request_remove(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let app = state.lock().expect("library");
    let Some(id) = selected_id(&app) else {
        return;
    };
    if app.live.contains_key(&id) {
        window.set_notice(NOTICE_RUNNING);
        return;
    }
    let Some(game) = app.library.games.iter().find(|game| game.id == id) else {
        return;
    };
    let has_prefix = game.kind != GameKind::Steam && !game.prefix.trim().is_empty();
    let shared = has_prefix && import::prefix_shared(&app.library.games, &game.prefix, &game.id);
    let path = game.prefix.clone();
    drop(app);
    window.set_notice(0);
    window.set_delete_prefix(false);
    window.set_delete_has_prefix(has_prefix);
    window.set_delete_prefix_shared(shared);
    window.set_delete_prefix_path(path.into());
    window.set_delete_ask(true);
}

fn confirm_remove(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>, drop_prefix: bool) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let removed = {
        let mut app = state.lock().expect("library");
        let Some(id) = selected_id(&app) else {
            return;
        };
        if app.live.contains_key(&id) {
            window.set_notice(NOTICE_RUNNING);
            return;
        }
        let Some(index) = app.library.games.iter().position(|game| game.id == id) else {
            return;
        };
        let prefix = app.library.games[index].prefix.clone();
        app.library.games.remove(index);
        let _ = save_library(&app.library_path, &app.library);
        (id, prefix)
    };
    let (id, prefix) = removed;
    let prefix_path = std::path::PathBuf::from(&prefix);
    let asked = drop_prefix && !prefix.trim().is_empty();
    let cleared = import::forget_game_files(
        &id,
        &paths::artwork_dir(),
        &paths::applications_dir(),
        asked.then_some(prefix_path.as_path()),
    );
    window.set_delete_ask(false);
    window.set_mode(0);
    publish(&window, state);
    if !cleared {
        window.set_notice(NOTICE_PREFIX_LEFT);
    }
}

fn open_settings(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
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
    *gpu_slots().lock().expect("gpus") = slots;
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
    ui.set_set_tray(settings.system_tray);
    ui.set_set_minimized(settings.start_minimized);
    ui.set_set_autostart(settings.autostart);
    ui.set_set_shortcuts(settings.auto_create_shortcuts);
    ui.set_set_logs_size(format_bytes(arcana::backup::logs_bytes()).into());
    ui.set_proton_open(false);
    ui.set_mode(4);
    ui.set_notice(0);
}

fn draft_settings(window: &MainWindow, state: &Arc<Mutex<AppState>>) -> AppSettings {
    let gpu_index = window.get_set_gpu_index().max(0) as usize;
    let gpu = gpu_slots()
        .lock()
        .expect("gpus")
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
        system_tray: window.get_set_tray(),
        start_minimized: window.get_set_minimized() && window.get_set_tray(),
        autostart: window.get_set_autostart(),
        auto_create_shortcuts: window.get_set_shortcuts(),
        preview_volume: app.settings.preview_volume,
        preview_muted: app.settings.preview_muted,
        preview_quality: app.settings.preview_quality,
    }
}

fn save_settings_panel(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let next = draft_settings(&window, state);
    let (art_changed, has_key) = {
        let mut app = state.lock().expect("library");
        let art_changed = app.settings.steamgriddb_api_key != next.steamgriddb_api_key
            || app.settings.steamgriddb_nsfw != next.steamgriddb_nsfw;
        let has_key = !next.steamgriddb_api_key.is_empty();
        app.settings = next.clone();
        let _ = import::save_settings(&app.settings_path, &app.settings);
        (art_changed, has_key)
    };
    crate::play::set_gamepad(next.gamepad_navigation);
    let _ = import::sync_autostart(&next);
    crate::tray::apply(&window, state);
    window.set_has_sgdb_key(has_key);
    if art_changed {
        spawn_wallpapers(ui.clone(), state.clone());
    }
    window.set_mode(0);
}

fn create_shortcut(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let id = {
        let app = state.lock().expect("library");
        let Some(id) = selected_id(&app) else {
            return;
        };
        id
    };
    let game = {
        let app = state.lock().expect("library");
        let Some(game) = app.library.games.iter().find(|game| game.id == id).cloned() else {
            return;
        };
        game
    };
    let Ok(executable) = std::env::current_exe() else {
        window.set_notice(NOTICE_SHORTCUT_FAIL);
        return;
    };
    match import::write_shortcut(&game, &paths::applications_dir(), &executable) {
        Ok(_) => window.set_notice(NOTICE_SHORTCUT),
        Err(error) => {
            eprintln!("{error}");
            window.set_notice(NOTICE_SHORTCUT_FAIL);
        }
    }
}

fn run_tool(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>, tool: PrefixTool) {
    if ui.upgrade().is_none() {
        return;
    }
    let id = {
        let app = state.lock().expect("library");
        let Some(id) = selected_id(&app) else {
            return;
        };
        id
    };
    let game = {
        let app = state.lock().expect("library");
        let Some(game) = app.library.games.iter().find(|game| game.id == id).cloned() else {
            return;
        };
        game
    };
    if game.kind == GameKind::Steam || game.kind == GameKind::Native {
        return;
    }
    let (name, refresh) = {
        let app = state.lock().expect("library");
        (
            arcana::proton::proton_name(&game.proton, &app.settings.default_proton),
            app.settings.umu_auto_update,
        )
    };
    let ui_done = ui.clone();
    let state_done = state.clone();
    crate::fetch::start(
        ui.clone(),
        game.title.clone(),
        name,
        refresh,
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
            let (defaults, mut tools) = {
                let app = state_done.lock().expect("library");
                (crate::launch_defaults(&app.settings), app.tools.clone())
            };
            tools.umu = ready.umu;
            let plan = plan_tool_with(&game, &ready.proton, &tools, tool, &defaults);
            match spawn(&plan) {
                Ok(mut spawned) => {
                    window.set_notice(0);
                    std::thread::spawn(move || {
                        let _ = spawned.child.wait();
                    });
                }
                Err(_) => window.set_notice(NOTICE_START),
            }
        },
    );
}

fn gpu_slots() -> &'static Mutex<Vec<String>> {
    static SLOTS: std::sync::OnceLock<Mutex<Vec<String>>> = std::sync::OnceLock::new();
    SLOTS.get_or_init(|| Mutex::new(Vec::new()))
}

fn proton_rows() -> &'static Mutex<Vec<arcana::proton_manager::ReleaseRow>> {
    static ROWS: std::sync::OnceLock<Mutex<Vec<arcana::proton_manager::ReleaseRow>>> =
        std::sync::OnceLock::new();
    ROWS.get_or_init(|| Mutex::new(Vec::new()))
}

fn proton_cancel() -> &'static Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>> {
    static FLAG: std::sync::OnceLock<Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>>> =
        std::sync::OnceLock::new();
    FLAG.get_or_init(|| Mutex::new(None))
}

fn format_bytes(bytes: u64) -> String {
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

fn run_default_tool(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>, tool: PrefixTool) {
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

fn launch_default_from_ui(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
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

fn show_fetch_fail(window: &MainWindow, fail: crate::fetch::FetchFail) {
    match fail {
        crate::fetch::FetchFail::Proton => window.set_notice(NOTICE_PROTON),
        crate::fetch::FetchFail::Umu => window.set_notice(NOTICE_UMU),
        crate::fetch::FetchFail::Cancelled => {}
    }
}

fn latest_row(variant: usize) -> Option<arcana::proton_manager::ReleaseRow> {
    let variant = arcana::proton_manager::variants().get(variant)?;
    let alias = arcana::proton::alias_by_id(variant.id)?;
    Some(arcana::proton_manager::ReleaseRow {
        name: alias.name.to_string(),
        tag: alias.name.to_string(),
        url: String::new(),
        installed: arcana::proton_manager::find_installed_alias(alias.name).is_some(),
        prerelease: false,
    })
}

fn proton_labels(rows: &[arcana::proton_manager::ReleaseRow]) -> Vec<String> {
    rows.iter()
        .map(|row| {
            if row.installed {
                format!("{}  ·  installed", row.name)
            } else {
                row.name.clone()
            }
        })
        .collect()
}

fn show_proton_progress(ui: &slint::Weak<MainWindow>, event: arcana::proton_manager::InstallEvent) {
    let ui = ui.clone();
    let _ = slint::invoke_from_event_loop(move || {
        let Some(window) = ui.upgrade() else {
            return;
        };
        match event {
            arcana::proton_manager::InstallEvent::Download { received, total } => {
                window.set_proton_phase(1);
                if let Some(total) = total.filter(|total| *total > 0) {
                    let fraction = (received as f32 / total as f32).clamp(0.0, 1.0);
                    window.set_proton_known(true);
                    window.set_proton_progress(fraction);
                    window.set_proton_amount(format!("{}%", (fraction * 100.0) as u32).into());
                } else {
                    window.set_proton_known(false);
                    window.set_proton_amount(format_bytes(received).into());
                }
            }
            arcana::proton_manager::InstallEvent::Extract => {
                window.set_proton_phase(2);
                window.set_proton_known(true);
                window.set_proton_progress(1.0);
            }
        }
    });
}

fn request_proton_list(ui: slint::Weak<MainWindow>, variant: usize) {
    std::thread::spawn(move || {
        let result = match arcana::proton_manager::variants().get(variant) {
            Some(variant) => arcana::proton_manager::list_releases(variant),
            None => Err("variante inconnue".into()),
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = ui.upgrade() else {
                return;
            };
            let mut rows = match result {
                Ok(rows) => {
                    ui.set_proton_status(slint::SharedString::new());
                    rows
                }
                Err(error) => {
                    ui.set_proton_status(error.into());
                    Vec::new()
                }
            };
            if let Some(latest) = latest_row(variant) {
                rows.insert(0, latest);
            }
            let labels = proton_labels(&rows);
            *proton_rows().lock().expect("rows") = rows;
            ui.set_proton_names(string_model(&labels));
        });
    });
}

fn pick_game_exe(ui: &MainWindow) {
    let current = ui.get_edit_path().to_string();
    let mut dialog = rfd::FileDialog::new()
        .add_filter("Windows", &["exe"])
        .add_filter("Tous les fichiers", &["*"]);
    if let Some(parent) = std::path::Path::new(current.trim()).parent() {
        if parent.is_dir() {
            dialog = dialog.set_directory(parent);
        }
    }
    let Some(file) = dialog.pick_file() else {
        return;
    };
    let path = file.to_string_lossy().to_string();
    ui.set_edit_path_missing(exe_missing(&path));
    ui.set_edit_path(path.into());
}

fn pick_game_prefix(ui: &MainWindow) {
    let current = ui.get_edit_prefix().to_string();
    let mut dialog = rfd::FileDialog::new();
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        dialog = dialog.set_directory(trimmed);
    }
    if let Some(dir) = dialog.pick_folder() {
        ui.set_edit_prefix(dir.to_string_lossy().to_string().into());
    }
}

fn pick_prefix(ui: &MainWindow) {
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
    ui.on_request_options(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_options(&ui, &ui_state);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_settings(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_settings(&ui, &ui_state);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_save_options(move || save_options(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_save_settings(move || save_settings_panel(&ui_weak, &ui_state));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_create_shortcut(move || create_shortcut(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_remove(move || request_remove(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_confirm_remove(move |drop_prefix| confirm_remove(&ui_weak, &ui_state, drop_prefix));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_winecfg(move || run_tool(&ui_weak, &ui_state, PrefixTool::Winecfg));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_winetricks(move || run_tool(&ui_weak, &ui_state, PrefixTool::Winetricks));

    let ui_weak = ui.as_weak();
    ui.on_pick_prefix(move || {
        if let Some(ui) = ui_weak.upgrade() {
            pick_prefix(&ui);
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_pick_game_exe(move || {
        if let Some(ui) = ui_weak.upgrade() {
            pick_game_exe(&ui);
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_pick_game_prefix(move || {
        if let Some(ui) = ui_weak.upgrade() {
            pick_game_prefix(&ui);
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_refresh_exe_warning(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_edit_path_missing(exe_missing(&ui.get_edit_path()));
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
    ui.on_open_proton_manager(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_proton_open(true);
            ui.set_proton_variant(0);
            request_proton_list(ui_weak.clone(), 0);
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_close_proton_manager(move || {
        if let Some(flag) = proton_cancel().lock().expect("cancel").take() {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_proton_open(false);
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_pick_proton_variant(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_proton_variant(index);
            request_proton_list(ui.as_weak(), index.max(0) as usize);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_install_proton(move |index| install_proton(&ui_weak, &ui_state, index));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_remove_proton(move |index| remove_proton(&ui_weak, &ui_state, index));
    let ui_weak = ui.as_weak();
    ui.on_clear_logs(move || {
        arcana::backup::clear_logs();
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_set_logs_size(format_bytes(0).into());
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_backup_library(move || backup_library(&ui_weak));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_restore_library(move || restore_library(&ui_weak, &ui_state));
}

fn reload_protons(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let system = arcana::proton::system_proton();
    let dirs = arcana::proton::compatibility_dirs();
    let protons = arcana::proton::list_proton_names(&dirs, system.as_deref());
    state.lock().expect("library").protons = protons.clone();
    ui.set_protons(string_model(&protons));
}

fn install_proton(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>, index: i32) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let row = proton_rows()
        .lock()
        .expect("rows")
        .get(index.max(0) as usize)
        .cloned();
    let Some(row) = row else {
        return;
    };
    if row.installed {
        return;
    }
    let cancel = arcana::proton_manager::cancel_flag();
    *proton_cancel().lock().expect("cancel") = Some(cancel.clone());
    window.set_proton_busy(true);
    window.set_proton_phase(1);
    window.set_proton_known(false);
    window.set_proton_progress(0.0);
    window.set_proton_amount(slint::SharedString::new());
    window.set_proton_status(slint::SharedString::new());
    let variant = window.get_proton_variant().max(0) as usize;
    let ui_done = ui.clone();
    let ui_progress = ui.clone();
    let state = state.clone();
    std::thread::spawn(move || {
        let result = if row.url.is_empty() {
            arcana::proton_manager::ensure_alias(&row.name, true, &cancel, |event| {
                show_proton_progress(&ui_progress, event);
            })
            .map(|_| ())
            .map_err(|stop| match stop {
                arcana::proton_manager::AliasStop::Cancelled => "annulé".into(),
                arcana::proton_manager::AliasStop::Missing => "Proton introuvable".into(),
            })
        } else {
            arcana::proton_manager::install_release(&row.url, &row.name, &cancel, |event| {
                show_proton_progress(&ui_progress, event);
            })
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_done.upgrade() else {
                return;
            };
            window.set_proton_busy(false);
            window.set_proton_phase(0);
            *proton_cancel().lock().expect("cancel") = None;
            if let Err(error) = &result {
                window.set_proton_status(error.into());
            }
            reload_protons(&window, &state);
            request_proton_list(window.as_weak(), variant);
        });
    });
}

fn remove_proton(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>, index: i32) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let row = proton_rows()
        .lock()
        .expect("rows")
        .get(index.max(0) as usize)
        .cloned();
    let Some(row) = row else {
        return;
    };
    let (default_proton, games) = {
        let app = state.lock().expect("library");
        (
            app.settings.default_proton.clone(),
            app.library.games.clone(),
        )
    };
    if arcana::proton_manager::refuse_delete(&row.name, &default_proton, &games).is_some() {
        window.set_notice(NOTICE_PROTON_KEPT);
        return;
    }
    if let Err(error) = arcana::proton_manager::delete_installed(&row.name, &row.tag) {
        window.set_proton_status(error.into());
        return;
    }
    reload_protons(&window, state);
    request_proton_list(
        window.as_weak(),
        window.get_proton_variant().max(0) as usize,
    );
}

fn backup_library(ui: &slint::Weak<MainWindow>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(dest) = rfd::FileDialog::new()
        .set_file_name("arcana-backup.tar.gz")
        .add_filter("tar.gz", &["gz", "tgz"])
        .save_file()
    else {
        return;
    };
    match arcana::backup::write_backup(&dest) {
        Ok(()) => window.set_notice(0),
        Err(error) => {
            eprintln!("{error}");
            window.set_notice(NOTICE_BACKUP);
        }
    }
}

fn restore_library(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(file) = rfd::FileDialog::new()
        .add_filter("tar.gz", &["gz", "tgz"])
        .pick_file()
    else {
        return;
    };
    if let Err(error) = arcana::backup::restore_backup(&file) {
        eprintln!("{error}");
        window.set_notice(NOTICE_RESTORE);
        return;
    }
    let settings = import::load_settings(&paths::settings_path());
    let library = match crate::open_library() {
        Ok((_, library)) => library,
        Err(error) => {
            eprintln!("{error}");
            window.set_notice(NOTICE_RESTORE);
            return;
        }
    };
    let ids: Vec<String> = library.games.iter().map(|game| game.id.clone()).collect();
    {
        let mut app = state.lock().expect("library");
        app.library = library;
        app.settings = settings.clone();
        app.selected = 0;
        app.filter = arcana::model::LibraryFilter::All;
    }
    for id in &ids {
        crate::stage::invalidate_game_caches(id, &[]);
    }
    crate::play::set_gamepad(settings.gamepad_navigation);
    let _ = import::sync_autostart(&settings);
    crate::tray::apply(&window, state);
    reload_protons(&window, state);
    window.set_mode(0);
    publish(&window, state);
    spawn_wallpapers(ui.clone(), state.clone());
}

#[cfg(test)]
mod tests {
    use super::launch_paths;

    #[test]
    fn launch_paths_follow_the_options_rules() {
        let missing = launch_paths(
            true,
            false,
            "/old/game.exe",
            "/old/prefix",
            "/missing/game.exe",
            "/old/prefix",
        );
        assert_eq!(missing.path, "/missing/game.exe");
        assert_eq!(missing.prefix, "/old/prefix");
        assert!(!missing.keep_open);
        assert!(!missing.running_notice);

        let empty = launch_paths(
            true,
            false,
            "/old/game.exe",
            "/old/prefix",
            "/new/game.exe",
            "   ",
        );
        assert_eq!(empty.path, "/new/game.exe");
        assert_eq!(empty.prefix, "/old/prefix");
        assert!(empty.keep_open);
        assert!(!empty.running_notice);

        let fresh = launch_paths(
            true,
            false,
            "/old/game.exe",
            "/old/prefix",
            "/old/game.exe",
            "/not/created/yet",
        );
        assert_eq!(fresh.path, "/old/game.exe");
        assert_eq!(fresh.prefix, "/not/created/yet");
        assert!(!fresh.keep_open);
        assert!(!fresh.running_notice);

        let running = launch_paths(
            true,
            true,
            "/old/game.exe",
            "/old/prefix",
            "/other/game.exe",
            "/other/prefix",
        );
        assert_eq!(running.path, "/old/game.exe");
        assert_eq!(running.prefix, "/old/prefix");
        assert!(!running.keep_open);
        assert!(running.running_notice);

        let untouched = launch_paths(
            true,
            true,
            "/old/game.exe",
            "/old/prefix",
            "/old/game.exe",
            "/old/prefix",
        );
        assert!(!untouched.running_notice);
        assert!(!untouched.keep_open);

        let steam = launch_paths(false, false, "123", "", "/nope.exe", "/pfx");
        assert_eq!(steam.path, "123");
        assert_eq!(steam.prefix, "");
        assert!(!steam.keep_open);
        assert!(!steam.running_notice);
    }
}
