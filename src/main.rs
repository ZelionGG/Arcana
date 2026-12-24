use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use slint::ComponentHandle;

use arcana::epic::{wait_epic_session, EpicWaitControl};
use arcana::import::{self, load_or_import};
use arcana::launch::{
    any_steam_game_running, plan_game_with, shutdown_steam, spawn, steam_client_is_running,
    wait_steam_session, LaunchDefaults, SteamSessionEnd, SteamWaitControl, ToolPaths,
};
use arcana::model::{
    category_names_with_empty, filter_chip_index, startup_focus, AppSettings, GameKind,
};
use arcana::paths::{self, which};
use arcana::proton::{compatibility_dirs, list_proton_names, system_proton};
use arcana::runtime::{self, FetchEvent, PrepareStop};
use arcana::session::{session_decision, SessionDecision, SessionEnd};
use arcana::steam_library::any_steam_update_running;

use app_state::{
    local_clock, now_unix, string_model, touch_last_played, AppState, DetailLoader, SharedState,
    SteamPicks, UiState, VisualsAsync,
};

mod add_game;
mod app_state;
mod archive_panel;
mod art_panel;
mod art_session;
mod banner_cache;
mod fetch;
mod file_launch;
mod game_menu;
mod gamepad;
mod hidden_lock;
mod install_client;
mod keyboard;
mod navigation;
mod onboarding;
mod panels;
mod play;
mod preview;
mod proton_panel;
mod renderer;
mod session_lock;
mod settings;
mod shelf;
mod stage;
mod stage_cache;
mod tool_launch;
mod tray;
mod updates;

slint::include_modules!();

fn main() {
    if let Err(error) = arcana::backup::recover_pending() {
        eprintln!("arcana: {error}");
        std::process::exit(1);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--launch") {
        let id = args.get(1).map(String::as_str).unwrap_or("");
        match headless_launch(id) {
            Ok(code) => std::process::exit(code),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    if let Some(file) = args.iter().find(|arg| is_windows_file(arg)) {
        if let Err(error) = file_launch::launch_windows_file(std::path::Path::new(file)) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let hidden = args.iter().any(|arg| arg == "--hidden");
    let force_onboarding = cfg!(debug_assertions) && args.iter().any(|arg| arg == "--onboarding");
    if let Err(error) = run_ui(hidden, force_onboarding) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn is_windows_file(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "exe" | "msi" | "bat" | "reg"
            )
        })
}

fn install_launcher() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if let Err(error) = import::install_app_launcher(&paths::data_home(), &exe) {
        eprintln!("arcana: icône du lanceur non installée: {error}");
    }
}

fn language_code() -> &'static str {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let value = value.to_ascii_lowercase();
            if value.starts_with("fr") {
                return "fr";
            }
            if !value.is_empty() && value != "c" && value != "posix" {
                return "en";
            }
        }
    }
    "en"
}

pub(crate) fn discover_tools() -> ToolPaths {
    ToolPaths {
        umu: paths::choose_umu(&paths::umu_bin(), which("umu-run")),
        steam: which("steam").unwrap_or_else(|| PathBuf::from("steam")),
        gamemoderun: which("gamemoderun"),
        mangohud: which("mangohud"),
        gamescope: which("gamescope"),
    }
}

pub(crate) fn open_library() -> Result<(PathBuf, arcana::model::Library), String> {
    let library_path = paths::library_path();
    let _art = arcana::backup::artwork_job()?;
    let artwork = paths::artwork_dir();
    let mut library = load_or_import(&library_path, &paths::faugus_games_json(), &artwork)?;
    let base = library.clone();
    let tiles = arcana::wallpaper::upgrade_local_tiles(&mut library, &artwork);
    let steam_time = arcana::steam_library::apply_steam_playtime(&mut library);
    if tiles || steam_time {
        library = import::commit_library(&library_path, &base, &library)?;
    }
    Ok((library_path, library))
}

fn headless_launch(id: &str) -> Result<i32, String> {
    if id.is_empty() {
        return Err("usage: arcana --launch <id>".into());
    }
    let _session = arcana::backup::active_session()?;
    let (library_path, library) = open_library()?;
    let game = library
        .games
        .iter()
        .find(|game| game.id == id)
        .cloned()
        .ok_or_else(|| format!("jeu introuvable : {id}"))?;
    if game.is_locked() {
        return Err("le fichier du jeu est introuvable".into());
    }
    let settings = import::load_settings(&paths::settings_path())?;
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let (prepared, _) = runtime::prepare_for_game(&game, &settings, &cancel, report_fetch)
        .map_err(|(stop, name)| prepare_error(stop, &name))?;
    let mut tools = discover_tools();
    let proton = match prepared {
        Some(prepared) => {
            tools.umu = prepared.umu;
            (!prepared.proton.as_os_str().is_empty()).then_some(prepared.proton)
        }
        None => None,
    };
    let plan = plan_game_with(
        &game,
        proton.as_deref(),
        &tools,
        &launch_defaults(&settings),
    )?;
    if !plan.tracks_session {
        import::update_library(&library_path, |latest| {
            touch_last_played(latest, id);
            Ok(())
        })?;
        spawn(&plan)?;
        return Ok(0);
    }
    let launched_at = now_unix();
    let started = Instant::now();
    let mut spawned = spawn(&plan)?;
    let (code, end) = if game.kind == GameKind::Steam {
        let adopt = !steam_client_is_running();
        let end = wait_steam_session(&game.path, || {
            let _ = spawned.child.try_wait();
            SteamWaitControl::Continue
        });
        let still_ours = adopt && spawned.child.try_wait().ok().flatten().is_none();
        if still_ours
            && matches!(end, SteamSessionEnd::Exited)
            && settings.quit_steam_on_close
            && !any_steam_game_running()
            && !any_steam_update_running()
        {
            shutdown_steam(&tools.steam);
        }
        let code = match end {
            SteamSessionEnd::TimedOut => 1,
            _ => 0,
        };
        let session_end = match end {
            SteamSessionEnd::TimedOut => SessionEnd::SteamTimedOut,
            SteamSessionEnd::Exited => SessionEnd::Exited,
            SteamSessionEnd::Cancelled { .. } | SteamSessionEnd::Aborted => SessionEnd::Cancelled,
        };
        (code, session_end)
    } else if game.kind == GameKind::Epic {
        let end = wait_epic_session(&game.path, || {
            let _ = spawned.child.try_wait();
            EpicWaitControl::Continue
        });
        let _ = spawned.child.try_wait();
        let session_end = SessionEnd::Epic(end);
        let code = if session_decision(session_end) == SessionDecision::Record {
            0
        } else {
            1
        };
        (code, session_end)
    } else {
        let code = spawned
            .child
            .wait()
            .map_err(|error| error.to_string())?
            .code()
            .unwrap_or(1);
        (code, SessionEnd::Exited)
    };
    if session_decision(end) == SessionDecision::Record {
        let elapsed = started.elapsed().as_secs();
        app_state::save_session(&library_path, id, elapsed, launched_at)?;
    }
    Ok(code)
}

fn prepare_error(stop: PrepareStop, name: &str) -> String {
    match stop {
        PrepareStop::ProtonMissing => format!("Proton introuvable : {name}"),
        PrepareStop::UmuMissing => "umu-run introuvable".into(),
        PrepareStop::Cancelled => "annulé".into(),
    }
}

fn report_fetch(event: FetchEvent) {
    match event {
        FetchEvent::Download {
            label,
            received,
            total,
        } => {
            if let Some(total) = total.filter(|total| *total > 0) {
                eprintln!("{label} {}%", received.saturating_mul(100) / total);
            } else {
                eprintln!("{label} {received} B");
            }
        }
        FetchEvent::Extract { label } => eprintln!("{label} : extraction"),
    }
}

pub(crate) fn launch_defaults(settings: &AppSettings) -> LaunchDefaults {
    let gpus = arcana::gpu::scan_gpus();
    LaunchDefaults {
        wayland: settings.wayland_driver,
        wow64: settings.wow64,
        umu_auto_update: settings.umu_auto_update,
        gpu_env: arcana::gpu::env_for_slot(&settings.gpu, &gpus),
        global_env: arcana::launch::parse_env_lines(&settings.global_env),
        verbose_logs: settings.verbose_logs,
        log_dir: Some(paths::logs_dir()),
    }
}

fn ui_language(language: &str) -> &'static str {
    match language {
        "fr" => "fr",
        "en" => "en",
        _ => language_code(),
    }
}

fn run_ui(hidden: bool, force_onboarding: bool) -> Result<(), String> {
    let Some(instance) = claim_interface(hidden).map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let art_budget = renderer::ArtBudget::startup();
    install_launcher();
    let settings_path = paths::settings_path();
    let settings = import::load_settings(&settings_path)?;
    let lang = ui_language(&settings.language);
    let library_path = paths::library_path();
    let library_existed = library_path.is_file();
    let needs_setup = onboarding::needs_setup(&settings);
    let show_onboarding = force_onboarding || needs_setup;
    let (library_path, library) = if library_existed {
        open_library()?
    } else {
        (library_path, arcana::model::Library::empty())
    };
    let system = system_proton();
    let dirs = compatibility_dirs();
    let mut protons = list_proton_names(&dirs, system.as_deref());
    for game in &library.games {
        if !game.proton.is_empty() && !protons.iter().any(|name| name == &game.proton) {
            protons.push(game.proton.clone());
        }
    }
    let categories = category_names_with_empty(&library.games, &settings.empty_categories);
    let (startup_filter, startup_selected) = startup_focus(&library.games, &settings, now_unix());
    let startup_chip = filter_chip_index(&startup_filter, &categories);
    let _ = import::sync_autostart(&settings);
    let gamepad = settings.gamepad_navigation;
    let start_hidden = hidden && settings.system_tray;
    let start_fullscreen = settings.start_fullscreen;
    let hidden_pin_tries = arcana::hidden_pin::PinTries::from_saved(
        settings.hidden_pin_fails,
        settings.hidden_pin_window,
    );
    let loader = DetailLoader::new();
    let vis_async = VisualsAsync::new();
    let state = AppState::new(
        UiState {
            filter: startup_filter,
            search: String::new(),
            categories,
            selected: startup_selected,
            visible_ids: Vec::new(),
            confirm_stop_for: None,
            fullscreen: false,
            fullscreen_pending: start_fullscreen,
            changelog_pending: updates::changelog_pending(!needs_setup),
            hide_on_launch: false,
            visuals: None,
            steam_picks: SteamPicks::default(),
            gpu_slots: Vec::new(),
            after_archive: Vec::new(),
            restore_archive: None,
            proton_rows: Vec::new(),
            onboarding: app_state::OnboardingState::default(),
            hidden_unlocked: false,
            hidden_unlocked_at: None,
            hidden_pin_pending: app_state::HiddenPinPending::None,
            hidden_pin_tries,
        },
        SharedState {
            saved_library: library.clone(),
            library_path,
            settings_path,
            settings,
            attempted_auto: HashSet::new(),
            loading_art: HashSet::new(),
            library,
            live: HashMap::new(),
            steam_client: None,
            launching: None,
            protons: protons.clone(),
            tools: discover_tools(),
            lang,
            loader: loader.clone(),
            vis_async,
            install: None,
            proton_cancel: None,
        },
    );

    let ui = MainWindow::new().map_err(|error| error.to_string())?;
    renderer::attach_motion(&ui);
    // Slint registers the bundled languages when the first component is created.
    let _ = slint::select_bundled_translation(lang);
    apply_window_settings(&ui, &state.shared().settings);
    let _ = slint::set_xdg_app_id("arcana");
    ui.set_compact_art(art_budget.compact);
    app_state::with_ui_caches(|c| c.art_budget = art_budget);
    let (init_bw, init_bh, init_pct) = stage::window_viewport_bucket(&ui);
    loader.set_viewport(init_bw, init_bh, init_pct);
    ui.set_filter_index(startup_chip);
    ui.set_protons(string_model(&protons));
    updates::attach(&ui, state.shared().settings.check_updates);
    ui.set_app_version(env!("CARGO_PKG_VERSION").into());
    ui.on_open_project(|issues| {
        app_state::open_external(if issues {
            "https://github.com/ZelionGG/Arcana/issues"
        } else {
            "https://github.com/ZelionGG/Arcana"
        });
    });
    ui.set_current_clock(local_clock().into());
    stage::spawn_detail_loader(ui.as_weak(), state.shared.clone(), loader.clone());
    shelf::publish(&ui, &state);
    shelf::attach(&ui, &state);
    stage::attach(&ui, &state, loader);
    play::attach(&ui, &state);
    panels::attach(&ui, &state);
    settings::attach(&ui, &state);
    hidden_lock::attach(&ui, &state);
    session_lock::spawn(ui.as_weak(), state.shared.clone());
    archive_panel::attach(&ui, &state);
    proton_panel::attach(&ui, &state);
    art_panel::attach(&ui, &state);
    add_game::attach(&ui, &state);
    onboarding::attach(&ui, &state);
    if show_onboarding {
        onboarding::start(&ui, &state);
    }
    let timer = stage::start_clock(ui.as_weak(), state.clone(), instance);
    gamepad::set_gamepad(&ui, gamepad);
    gamepad::spawn_gamepad(&ui, state.shared.clone());
    stage::spawn_wallpapers(ui.as_weak(), state.clone());
    tray::apply(&ui, &state);
    if !start_hidden {
        ui.show().map_err(|error| error.to_string())?;
        gamepad::sync_window_active(&ui);
        play::consume_start_fullscreen(&ui, &state);
        updates::show_pending_changelog(&ui, &state);
    }
    slint::run_event_loop_until_quit().map_err(|error| error.to_string())?;
    ui.hide().map_err(|error| error.to_string())?;
    drop(timer);
    Ok(())
}

// The owner keeps this descriptor locked for the event loop's lifetime.
// A nonempty file is one pending Show request, consumed by the existing clock.
fn claim_interface(hidden: bool) -> std::io::Result<Option<std::fs::File>> {
    use std::fs::{self, TryLockError};
    let dir = paths::data_dir();
    fs::create_dir_all(&dir)?;
    let owner = fs::File::options()
        .create(true)
        .append(true)
        .open(dir.join(".ui.lock"))?;
    match owner.try_lock() {
        Ok(()) => {
            owner.set_len(0)?;
            Ok(Some(owner))
        }
        Err(TryLockError::WouldBlock) => {
            if !hidden {
                owner.set_len(1)?;
            }
            Ok(None)
        }
        Err(TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(test)]
mod test_home;

fn apply_window_settings(window: &MainWindow, settings: &AppSettings) {
    shelf::sync_filter_bar(window, &settings.filter_visibility);
    window.set_preview_volume(settings.preview_volume);
    window.set_preview_muted(settings.preview_muted);
    window.set_preview_quality_choice(settings.preview_quality);
    window
        .global::<SettingsBridge>()
        .set_show_store_badges(settings.show_store_badges);
}
