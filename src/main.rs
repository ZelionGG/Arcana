use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use arcana::import::{self, load_or_import, save_library};
use arcana::launch::{
    any_steam_game_running, plan_game_with, shutdown_steam, spawn, steam_client_is_running,
    steam_session_poll, steam_session_should_finish, LaunchDefaults, ToolPaths, STEAM_SESSION_POLL,
};
use arcana::model::{category_names, filter_chip_index, startup_focus, AppSettings, GameKind};
use arcana::paths::{self, which};
use arcana::proton::{compatibility_dirs, list_proton_names, proton_name, system_proton};
use arcana::runtime::{self, FetchEvent, PrepareStop};

use app_state::{
    local_clock, note_session, now_unix, string_model, touch_last_played, AppState, DetailLoader,
    SteamPicks, VisualsAsync,
};

mod add_game;
mod app_state;
mod art_panel;
mod fetch;
mod hidden_lock;
mod install_client;
mod onboarding;
mod panels;
mod play;
mod preview;
mod proton_panel;
mod session_lock;
mod settings;
mod shelf;
mod stage;
mod stage_cache;
mod tray;

slint::include_modules!();

fn main() {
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
        if let Err(error) = settings::launch_windows_file(std::path::Path::new(file)) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    let hidden = args.iter().any(|arg| arg == "--hidden");
    let force_onboarding = args.iter().any(|arg| arg == "--onboarding");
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
    let artwork = paths::artwork_dir();
    let mut library = load_or_import(&library_path, &paths::faugus_games_json(), &artwork)?;
    let tiles = arcana::wallpaper::upgrade_local_tiles(&mut library, &artwork);
    let steam_time = arcana::steam_library::apply_steam_playtime(&mut library);
    if tiles || steam_time {
        let _ = save_library(&library_path, &library);
    }
    Ok((library_path, library))
}

fn headless_launch(id: &str) -> Result<i32, String> {
    if id.is_empty() {
        return Err("usage: arcana --launch <id>".into());
    }
    let (library_path, mut library) = open_library()?;
    let game = library
        .games
        .iter()
        .find(|game| game.id == id)
        .cloned()
        .ok_or_else(|| format!("jeu introuvable : {id}"))?;
    if game.is_locked() {
        return Err("le fichier du jeu est introuvable".into());
    }
    let settings = import::load_settings(&paths::settings_path());
    let (proton, tools) = if game.kind == GameKind::Steam || game.linux_direct() {
        (None, discover_tools())
    } else if game.kind == GameKind::Native {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let prepared = runtime::prepare(
            "",
            runtime::Prepare {
                refresh: settings.umu_auto_update,
                runtimes: false,
                proton: false,
            },
            &cancel,
            report_fetch,
        )
        .map_err(|stop| prepare_error(stop, ""))?;
        let mut tools = discover_tools();
        tools.umu = prepared.umu;
        (None, tools)
    } else {
        let name = proton_name(&game.proton, &settings.default_proton);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let prepared = runtime::prepare(
            &name,
            runtime::Prepare {
                refresh: settings.umu_auto_update,
                runtimes: true,
                proton: true,
            },
            &cancel,
            report_fetch,
        )
        .map_err(|stop| prepare_error(stop, &name))?;
        let mut tools = discover_tools();
        tools.umu = prepared.umu;
        (Some(prepared.proton), tools)
    };
    let plan = plan_game_with(
        &game,
        proton.as_deref(),
        &tools,
        &launch_defaults(&settings),
    )?;
    if !plan.tracks_session {
        touch_last_played(&mut library, id);
        save_library(&library_path, &library)?;
        spawn(&plan)?;
        return Ok(0);
    }
    let started = Instant::now();
    let mut spawned = spawn(&plan)?;
    let code = if game.kind == GameKind::Steam {
        let adopt = !steam_client_is_running();
        wait_steam_session(&game.path, &mut spawned.child);
        let still_ours = adopt && spawned.child.try_wait().ok().flatten().is_none();
        if still_ours && settings.quit_steam_on_close && !any_steam_game_running() {
            shutdown_steam(&tools.steam);
        }
        0
    } else {
        spawned
            .child
            .wait()
            .map_err(|error| error.to_string())?
            .code()
            .unwrap_or(1)
    };
    let elapsed = started.elapsed().as_secs();
    if let Some(game) = library.games.iter_mut().find(|game| game.id == id) {
        note_session(game, elapsed);
    }
    save_library(&library_path, &library)?;
    Ok(code)
}

fn wait_steam_session(app_id: &str, child: &mut std::process::Child) {
    let started = Instant::now();
    let mut seen = false;
    let mut absent_since: Option<Instant> = None;
    loop {
        let _ = child.try_wait();
        let (seen_now, running) = steam_session_poll(app_id, seen);
        seen = seen_now;
        if running {
            absent_since = None;
        } else if seen {
            absent_since.get_or_insert_with(Instant::now);
        }
        let absent_for = absent_since
            .map(|since| since.elapsed())
            .unwrap_or(Duration::ZERO);
        if steam_session_should_finish(seen, running, absent_for, started.elapsed()) {
            return;
        }
        std::thread::sleep(STEAM_SESSION_POLL);
    }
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

fn ui_language(settings: &AppSettings) -> &'static str {
    match settings.language.as_str() {
        "fr" => "fr",
        "en" => "en",
        _ => language_code(),
    }
}

fn run_ui(hidden: bool, force_onboarding: bool) -> Result<(), String> {
    install_launcher();
    let settings_path = paths::settings_path();
    let settings = import::load_settings(&settings_path);
    let lang = ui_language(&settings);
    let _ = slint::select_bundled_translation(lang);
    let library_path = paths::library_path();
    let library_existed = library_path.is_file();
    let show_onboarding = force_onboarding || (!library_existed && !settings.onboarding_done);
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
    let categories = category_names(&library.games);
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
    let state = Arc::new(Mutex::new(AppState {
        library_path,
        settings_path,
        settings,
        attempted_auto: HashSet::new(),
        loading_art: HashSet::new(),
        library,
        filter: startup_filter,
        search: String::new(),
        categories,
        selected: startup_selected,
        visible_ids: Vec::new(),
        live: HashMap::new(),
        steam_client: None,
        launching: None,
        confirm_stop_for: None,
        protons: protons.clone(),
        tools: discover_tools(),
        fullscreen: false,
        fullscreen_pending: start_fullscreen,
        hide_on_launch: false,
        lang,
        loader: loader.clone(),
        vis_async,
        visuals: None,
        steam_picks: SteamPicks::default(),
        install: None,
        gpu_slots: Vec::new(),
        proton_rows: Vec::new(),
        proton_cancel: None,
        onboarding: app_state::OnboardingState::default(),
        hidden_unlocked: false,
        hidden_unlocked_at: None,
        hidden_pin_pending: app_state::HiddenPinPending::None,
        hidden_pin_tries,
    }));

    let ui = MainWindow::new().map_err(|error| error.to_string())?;
    {
        let app = state.lock().expect("library");
        ui.set_preview_volume(app.settings.preview_volume);
        ui.set_preview_muted(app.settings.preview_muted);
        ui.set_preview_quality_choice(app.settings.preview_quality);
    }
    let _ = slint::set_xdg_app_id("arcana");
    let (init_bw, init_bh, init_pct) = stage::window_viewport_bucket(&ui);
    loader.set_viewport(init_bw, init_bh, init_pct);
    ui.set_filter_index(startup_chip);
    ui.set_protons(string_model(&protons));
    ui.set_current_clock(local_clock().into());
    stage::spawn_detail_loader(ui.as_weak(), state.clone(), loader.clone());
    shelf::publish(&ui, &state);
    shelf::attach(&ui, &state);
    stage::attach(&ui, &state, loader);
    play::attach(&ui, &state);
    panels::attach(&ui, &state);
    settings::attach(&ui, &state);
    hidden_lock::attach(&ui, &state);
    session_lock::spawn(ui.as_weak(), state.clone());
    proton_panel::attach(&ui, &state);
    art_panel::attach(&ui, &state);
    add_game::attach(&ui, &state);
    onboarding::attach(&ui, &state);
    if show_onboarding {
        onboarding::start(&ui, &state);
    }
    let timer = stage::start_clock(ui.as_weak(), state.clone());
    play::set_gamepad(gamepad);
    play::spawn_gamepad(ui.as_weak(), state.clone());
    stage::spawn_wallpapers(ui.as_weak(), state.clone());
    tray::apply(&ui, &state);
    if !start_hidden {
        ui.show().map_err(|error| error.to_string())?;
        play::consume_start_fullscreen(&ui, &state);
    }
    slint::run_event_loop_until_quit().map_err(|error| error.to_string())?;
    ui.hide().map_err(|error| error.to_string())?;
    drop(timer);
    Ok(())
}
