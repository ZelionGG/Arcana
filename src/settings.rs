use slint::ComponentHandle;

use arcana::import;
use arcana::launch::{plan_game_with, plan_tool_with, spawn, PrefixTool};
use arcana::model::{AppSettings, GameKind, HiddenRelock, StartupCategory, StartupGame};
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
    ui.global::<SettingsBridge>()
        .set_startup_category_names(string_model(&startup_category_names(ui, &categories)));
    ui.global::<SettingsBridge>()
        .set_set_startup_category(settings.startup_category.as_combo_index(&categories));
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

fn startup_category_names(ui: &MainWindow, categories: &[String]) -> Vec<String> {
    let mut names = Vec::with_capacity(4 + categories.len());
    for index in 0..4 {
        names.push(ui.invoke_startup_category_label(index).to_string());
    }
    names.extend(categories.iter().cloned());
    names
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
    let language = match window.global::<SettingsBridge>().get_set_language() {
        1 => "en",
        2 => "fr",
        _ => "",
    };
    let app = state.shared();
    AppSettings {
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
        language: language.to_string(),
        gamepad_navigation: window.global::<SettingsBridge>().get_set_gamepad(),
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
    if window.global::<HiddenPinBridge>().get_open() {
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
    let (art_changed, has_key) = {
        let mut app = state.shared();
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
        app.settings = next.clone();
        if reset {
            let mut ui = state.ui_mut();
            ui.hidden_unlocked = false;
            ui.hidden_unlocked_at = None;
            ui.hidden_pin_tries.clear();
        }
        set_notice(window, NoticeKind::None, None);
        (art_changed, has_key)
    };
    window
        .global::<SettingsBridge>()
        .set_show_store_badges(next.show_store_badges);
    crate::gamepad::set_gamepad(next.gamepad_navigation);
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
        window.set_mode(AppMode::Shelf);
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

pub(crate) fn run_default_tool(ui: &slint::Weak<MainWindow>, state: &AppState, tool: PrefixTool) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let settings = draft_settings(&window, state);
    let game = default_game(&settings, "", "");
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
                Err(_) => set_notice(&window, NoticeKind::Start, plan.log_path.as_deref()),
            }
        },
    );
}

struct AdoptedShortcut {
    prefix: std::path::PathBuf,
    title: String,
    exe: std::path::PathBuf,
}

pub(crate) fn launch_windows_file(path: &std::path::Path) -> Result<(), String> {
    let _session = arcana::backup::active_session()?;
    let settings = import::load_settings(&paths::settings_path())?;
    let (library_path, _) = crate::open_library()?;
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
    if let Some(adopted) = run_default_file(&settings, &tools, path, &prepared.proton)? {
        import::update_library(&library_path, |latest| {
            adopt_shortcut(latest, &settings, &adopted)
        })?;
    }
    Ok(())
}

fn run_default_file(
    settings: &AppSettings,
    tools: &arcana::launch::ToolPaths,
    path: &std::path::Path,
    proton: &std::path::Path,
) -> Result<Option<AdoptedShortcut>, String> {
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
            return Ok(Some(AdoptedShortcut {
                prefix,
                title: found.name,
                exe: found.target,
            }));
        }
    }
    Ok(None)
}

fn adopt_shortcut(
    library: &mut arcana::model::Library,
    settings: &AppSettings,
    adopted: &AdoptedShortcut,
) -> Result<(), String> {
    let game = make_adopted_game(library, settings, adopted);
    let exe_path = std::env::current_exe().map_err(|error| error.to_string())?;
    let _ = import::write_shortcut(&game, &paths::applications_dir(), &exe_path);
    library.games.push(game);
    Ok(())
}

fn make_adopted_game(
    library: &arcana::model::Library,
    settings: &AppSettings,
    adopted: &AdoptedShortcut,
) -> arcana::model::Game {
    let id = arcana::model::unique_id(&arcana::model::slugify(&adopted.title), &library.ids());
    let mut game = default_game(settings, &adopted.exe.to_string_lossy(), "");
    game.id = id.clone();
    game.title = adopted.title.clone();
    game.prefix = adopted.prefix.to_string_lossy().into_owned();
    game.proton = String::new();
    game.umu_game_id = format!("umu-arcana-{id}");
    game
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
                let result = run_default_file(&settings, &tools, &file, &proton);
                let _ = slint::invoke_from_event_loop(move || {
                    let _session = session;
                    let Some(window) = ui_worker.upgrade() else {
                        return;
                    };
                    match result {
                        Ok(Some(adopted)) => {
                            let mut app = shared_worker.lock().expect("shared state");
                            if adopt_shortcut(&mut app.library, &settings, &adopted).is_ok() {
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
                });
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
    sb.on_save_settings(move || save_settings_panel(&ui_weak, &ui_state));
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

#[cfg(test)]
mod tests {
    use super::{make_adopted_game, AdoptedShortcut};
    use arcana::model::{AppSettings, Library};
    use std::path::PathBuf;

    #[test]
    fn adopting_shortcut_merges_without_overwriting_concurrent_library_edits() {
        let mut library = Library::empty();
        let mut existing = arcana::import::new_game(
            "Hades",
            std::path::Path::new("/games/hades.exe"),
            std::path::Path::new("/pfx"),
            &library.ids(),
        );
        existing.favorite = true;
        library.games.push(existing);

        let adopted = AdoptedShortcut {
            prefix: PathBuf::from("/pfx/default"),
            title: "Hades".into(),
            exe: PathBuf::from("/pfx/default/drive_c/game.exe"),
        };
        let game = make_adopted_game(&library, &AppSettings::default(), &adopted);
        library.games.push(game);

        assert_eq!(library.games.len(), 2);
        assert!(library.games[0].favorite);
        assert_eq!(library.games[1].id, "hades-2");
        assert_eq!(library.games[1].umu_game_id, "umu-arcana-hades-2");
    }
}
