use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use slint::ComponentHandle;

use arcana::import::{self, load_or_import, save_library};
use arcana::launch::{plan_game, spawn, ToolPaths};
use arcana::model::{category_names, Game, GameKind, LibraryFilter};
use arcana::paths::{self, which};
use arcana::proton::{compatibility_dirs, list_proton_names, resolve_proton, system_proton};

use app_state::{
    local_clock, now_stamp, string_model, touch_last_played, AppState, DetailLoader, VisualsAsync,
};

mod app_state;
mod art_panel;
mod panels;
mod play;
mod shelf;
mod stage;

slint::include_modules!();

fn main() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--launch") {
        let id = args.next().unwrap_or_default();
        match headless_launch(&id) {
            Ok(code) => std::process::exit(code),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    if let Err(error) = run_ui() {
        eprintln!("{error}");
        std::process::exit(1);
    }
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

fn discover_tools() -> ToolPaths {
    ToolPaths {
        umu: which("umu-run").unwrap_or_else(|| PathBuf::from("/usr/bin/umu-run")),
        steam: which("steam").unwrap_or_else(|| PathBuf::from("steam")),
        gamemoderun: which("gamemoderun"),
        mangohud: which("mangohud"),
        gamescope: which("gamescope"),
    }
}

fn open_library() -> Result<(PathBuf, arcana::model::Library), String> {
    let library_path = paths::library_path();
    let artwork = paths::artwork_dir();
    let mut library = load_or_import(&library_path, &paths::faugus_games_json(), &artwork)?;
    if arcana::wallpaper::upgrade_local_tiles(&mut library, &artwork) {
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
    let tools = discover_tools();
    let proton = resolved_proton(&game)?;
    let plan = plan_game(&game, proton.as_deref(), &tools)?;
    if !plan.tracks_session {
        touch_last_played(&mut library, id);
        save_library(&library_path, &library)?;
        spawn(&plan)?;
        return Ok(0);
    }
    let started = Instant::now();
    let mut spawned = spawn(&plan)?;
    let status = spawned.child.wait().map_err(|error| error.to_string())?;
    let elapsed = started.elapsed().as_secs();
    if let Some(game) = library.games.iter_mut().find(|game| game.id == id) {
        game.playtime_seconds += elapsed;
        game.last_session_seconds = elapsed;
        game.last_played = now_stamp();
    }
    save_library(&library_path, &library)?;
    Ok(status.code().unwrap_or(1))
}

fn resolved_proton(game: &Game) -> Result<Option<PathBuf>, String> {
    if game.kind == GameKind::Steam {
        return Ok(None);
    }
    let system = system_proton();
    let dirs = compatibility_dirs();
    resolve_proton(&game.proton, &dirs, system.as_deref())
        .map(Some)
        .ok_or_else(|| format!("Proton introuvable : {}", game.proton))
}

fn run_ui() -> Result<(), String> {
    install_launcher();
    let lang = language_code();
    let _ = slint::select_bundled_translation(lang);
    let (library_path, library) = open_library()?;
    let system = system_proton();
    let dirs = compatibility_dirs();
    let mut protons = list_proton_names(&dirs, system.as_deref());
    for game in &library.games {
        if !game.proton.is_empty() && !protons.iter().any(|name| name == &game.proton) {
            protons.push(game.proton.clone());
        }
    }
    let categories = category_names(&library.games);
    let settings_path = paths::settings_path();
    let settings = import::load_settings(&settings_path);
    let loader = DetailLoader::new();
    let vis_async = VisualsAsync::new();
    let state = Arc::new(Mutex::new(AppState {
        library_path,
        settings_path,
        settings,
        attempted_auto: HashSet::new(),
        library,
        filter: LibraryFilter::All,
        search: String::new(),
        categories,
        selected: 0,
        visible_ids: Vec::new(),
        live: HashMap::new(),
        launching: None,
        confirm_stop_for: None,
        protons: protons.clone(),
        tools: discover_tools(),
        fullscreen: false,
        lang,
        loader: loader.clone(),
        vis_async,
        visuals: None,
    }));

    let ui = MainWindow::new().map_err(|error| error.to_string())?;
    let _ = slint::set_xdg_app_id("arcana");
    let (init_bw, init_bh, init_pct) = stage::window_viewport_bucket(&ui);
    loader.set_viewport(init_bw, init_bh, init_pct);
    ui.set_protons(string_model(&protons));
    ui.set_current_clock(local_clock().into());
    stage::spawn_detail_loader(ui.as_weak(), state.clone(), loader.clone());
    shelf::publish(&ui, &state);
    shelf::attach(&ui, &state);
    stage::attach(&ui, &state, loader);
    play::attach(&ui, &state);
    panels::attach(&ui, &state);
    art_panel::attach(&ui, &state);
    let timer = stage::start_clock(ui.as_weak(), state.clone());
    play::spawn_gamepad(ui.as_weak(), state.clone());
    stage::spawn_wallpapers(ui.as_weak(), state.clone());
    ui.run().map_err(|error| error.to_string())?;
    drop(timer);
    Ok(())
}
