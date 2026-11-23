use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use arcana::import::{self, load_or_import, save_library};
use arcana::launch::{plan_game, plan_tool, spawn, PrefixTool, ToolPaths};
use arcana::model::{
    category_names, format_last_played, format_session, format_total, visible_games, AppSettings, ArtMode, Game,
    GameKind, LibraryFilter,
};
use arcana::paths::{self, which};
use arcana::proton::{compatibility_dirs, list_proton_names, resolve_proton, system_proton};
use arcana::wallpaper::{
    candidate_from_local_file, discover_art_catalog, load_candidate_thumb, load_cover_thumb_rgba, load_hero_rgb,
    load_inlaid_shot_rgba, load_trimmed_logo_rgba, prepare_candidate_art, save_prepared_art, ArtCandidate, ArtSlot,
    ArtSource, CurrentArtPaths, PreparedArt, RawPixels,
};

slint::include_modules!();

const NOTICE_PROTON: i32 = 1;
const NOTICE_UMU: i32 = 2;
const NOTICE_START: i32 = 3;
const NOTICE_SHORTCUT: i32 = 4;
const NOTICE_MISSING: i32 = 5;
const NOTICE_SHORTCUT_FAIL: i32 = 6;
const NOTICE_NEED_FILE: i32 = 7;
const NOTICE_PREFIX: i32 = 8;

const DETAIL_CACHE_LIMIT: usize = 6;

#[derive(Clone, PartialEq, Eq)]
struct AssetFingerprint {
    id: String,
    banner: String,
    logo: String,
    shots: Vec<String>,
}

impl AssetFingerprint {
    fn is_empty(&self) -> bool {
        self.banner.is_empty() && self.logo.is_empty() && self.shots.is_empty()
    }
}

#[derive(Clone)]
struct CachedDetail {
    fp: AssetFingerprint,
    hero: slint::Image,
    has_hero: bool,
    logo: slint::Image,
    has_logo: bool,
    shots: Vec<slint::Image>,
}

struct DecodedDetail {
    fp: AssetFingerprint,
    hero: Option<RawPixels>,
    logo: Option<RawPixels>,
    shots: Vec<RawPixels>,
}

#[derive(Default)]
struct DetailQueue {
    primary: Option<(u64, AssetFingerprint, bool)>,
    prefetch: Vec<AssetFingerprint>,
}

struct DetailLoader {
    generation: AtomicU64,
    queue: Mutex<DetailQueue>,
    cv: Condvar,
}

impl DetailLoader {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            generation: AtomicU64::new(0),
            queue: Mutex::new(DetailQueue::default()),
            cv: Condvar::new(),
        })
    }

    fn set_tasks(&self, primary: Option<(AssetFingerprint, bool)>, prefetch: Vec<AssetFingerprint>) {
        let gen_id = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let mut q = self.queue.lock().expect("detail queue");
        q.primary = primary.map(|(fp, coalesce)| (gen_id, fp, coalesce));
        q.prefetch = prefetch;
        self.cv.notify_one();
    }
}

#[derive(Clone)]
enum SlotDecision {
    KeepOriginal(ArtMode),
    Auto(Option<ArtCandidate>),
    Custom(ArtCandidate),
    None,
}

struct VisualsAsync {
    search_gen: AtomicU64,
    preview_gen: [AtomicU64; 3],
}

impl VisualsAsync {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            search_gen: AtomicU64::new(0),
            preview_gen: [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
        })
    }

    fn cancel_all(&self) {
        self.search_gen.fetch_add(1, Ordering::SeqCst);
        for g in &self.preview_gen {
            g.fetch_add(1, Ordering::SeqCst);
        }
    }
}

struct VisualsSession {
    is_add: bool,
    target_game_id: Option<String>,
    app_id_hint: Option<String>,
    original_title: String,
    current_paths: CurrentArtPaths,
    tab: usize,
    source_filter: i32,
    decisions: [SlotDecision; 3],
    manual_locked: [bool; 3],
    settled_hd: [Option<(String, PreparedArt)>; 3],
}

#[derive(Clone)]
struct LoadedCandUi {
    cand: ArtCandidate,
    thumb: slint::Image,
}

struct AppState {
    library_path: PathBuf,
    settings_path: PathBuf,
    settings: AppSettings,
    attempted_auto: HashSet<(String, String, bool)>,
    library: arcana::model::Library,
    filter: LibraryFilter,
    categories: Vec<String>,
    selected: usize,
    visible_ids: Vec<String>,
    live: HashMap<String, Instant>,
    protons: Vec<String>,
    tools: ToolPaths,
    fullscreen: bool,
    lang: &'static str,
    loader: Arc<DetailLoader>,
    vis_async: Arc<VisualsAsync>,
    visuals: Option<VisualsSession>,
}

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
    let mut child = spawn(&plan)?;
    let status = child.wait().map_err(|error| error.to_string())?;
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

fn touch_last_played(library: &mut arcana::model::Library, id: &str) {
    if let Some(game) = library.games.iter_mut().find(|game| game.id == id) {
        game.last_played = now_stamp();
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn now_stamp() -> String {
    let secs = now_unix();
    if secs == 0 { String::new() } else { secs.to_string() }
}

fn local_clock() -> String {
    let secs = now_unix() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ptr = unsafe { libc::localtime_r(&secs, &mut tm) };
    if ptr.is_null() {
        return String::new();
    }
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

fn run_ui() -> Result<(), String> {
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
        categories,
        selected: 0,
        visible_ids: Vec::new(),
        live: HashMap::new(),
        protons: protons.clone(),
        tools: discover_tools(),
        fullscreen: false,
        lang,
        loader: loader.clone(),
        vis_async,
        visuals: None,
    }));

    let ui = MainWindow::new().map_err(|error| error.to_string())?;
    ui.set_protons(string_model(&protons));
    ui.set_current_clock(local_clock().into());
    spawn_detail_loader(ui.as_weak(), state.clone(), loader);
    publish(&ui, &state);

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_select(move |index| {
        let mut state = ui_state.lock().expect("library");
        let len = state.visible_ids.len() as i32;
        if len == 0 {
            return;
        }
        let next = index.clamp(0, len - 1) as usize;
        if next == state.selected {
            drop(state);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_scroll_target(0.0);
            }
            return;
        }
        state.selected = next;
        let selected = state.selected as i32;
        drop(state);
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_selected(selected);
            sync_selection(&ui, &ui_state, true);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_filter(move |index| {
        let categories = ui_state.lock().expect("library").categories.clone();
        ui_state.lock().expect("library").filter = filter_from_index(index, &categories);
        ui_state.lock().expect("library").selected = 0;
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_filter_index(index);
            publish(&ui, &ui_state);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_step_filter(move |delta| {
        if let Some(ui) = ui_weak.upgrade() {
            shift_filter(&ui, &ui_state, delta);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_open_shot(move |index| {
        let path = {
            let app = ui_state.lock().expect("library");
            let Some(id) = selected_id(&app) else {
                return;
            };
            app.library
                .games
                .iter()
                .find(|game| game.id == id)
                .and_then(|game| game.screenshots.get(index.max(0) as usize))
                .cloned()
        };
        let Some(path) = path else {
            return;
        };
        let preview = load_hero_rgb(&path)
            .map(raw_to_slint_image)
            .or_else(|| {
                let (img, ok) = load_image(&path);
                ok.then_some(img)
            });
        if let Some(image) = preview {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_preview_shot(image);
                ui.set_mode(3);
            }
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_play(move || play_selected(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_options(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_options(&ui, &ui_state);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_add(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_add_panel(&ui, &ui_state);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_visuals(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_visuals_panel(&ui, &ui_state);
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
    ui.on_close_panel(move || {
        if let Some(ui) = ui_weak.upgrade() {
            close_active_panel(&ui, &ui_state);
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
    ui.on_save_visuals(move || save_visuals(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_confirm_add(move || confirm_add(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_edit_new_title(move |text| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_edit_new_title(&ui, &ui_state, text.as_str());
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_search_art(move || {
        if let Some(ui) = ui_weak.upgrade() {
            start_art_search(&ui, &ui_state, ui.get_art_query().to_string());
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_art_tab(move |tab| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_tab(&ui, &ui_state, tab);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_art_source(move |src| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_source(&ui, &ui_state, src);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_art_mode(move |mode_code| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_mode(&ui, &ui_state, mode_code);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_art_item(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_item(&ui, &ui_state, index);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_local_art(move || {
        handle_pick_local_art(&ui_weak, &ui_state);
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_exe(move || {
        let file = rfd::FileDialog::new()
            .add_filter("Windows", &["exe"])
            .add_filter("Tous les fichiers", &["*"])
            .pick_file();
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        let Some(file) = file else {
            return;
        };
        let stem = file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("")
            .to_string();
        ui.set_new_path(file.to_string_lossy().to_string().into());
        if ui.get_new_title().is_empty() && !stem.is_empty() {
            ui.set_new_title(stem.clone().into());
            handle_edit_new_title(&ui, &ui_state, &stem);
        }
        let query = if ui.get_art_query().trim().is_empty() {
            let q = if !ui.get_new_title().is_empty() {
                ui.get_new_title().to_string()
            } else {
                stem
            };
            ui.set_art_query(q.clone().into());
            q
        } else {
            ui.get_art_query().to_string()
        };
        if !query.trim().is_empty() {
            start_art_search(&ui, &ui_state, query);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_create_shortcut(move || create_shortcut(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_winecfg(move || run_tool(&ui_weak, &ui_state, PrefixTool::Winecfg));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_winetricks(move || run_tool(&ui_weak, &ui_state, PrefixTool::Winetricks));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_toggle_fullscreen(move || {
        let mut state = ui_state.lock().expect("library");
        state.fullscreen = !state.fullscreen;
        let enabled = state.fullscreen;
        drop(state);
        if let Some(ui) = ui_weak.upgrade() {
            ui.window().set_fullscreen(enabled);
        }
    });

    let timer_state = state.clone();
    let timer_ui = ui.as_weak();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
        if let Some(ui) = timer_ui.upgrade() {
            sync_tick(&ui, &timer_state.lock().expect("library"));
        }
    });

    spawn_gamepad(ui.as_weak(), state.clone());
    spawn_wallpapers(ui.as_weak(), state.clone());
    ui.run().map_err(|error| error.to_string())?;
    drop(timer);
    Ok(())
}

fn spawn_wallpapers(ui: slint::Weak<MainWindow>, state: Arc<Mutex<AppState>>) {
    let (pending, lang, settings) = {
        let app = state.lock().expect("library");
        let settings = app.settings.clone();
        let key_sig = settings.steamgriddb_api_key.trim().to_string();
        let jobs = arcana::wallpaper::jobs(&app.library)
            .into_iter()
            .filter_map(|mut job| {
                if app
                    .attempted_auto
                    .contains(&(job.id.clone(), key_sig.clone(), settings.steamgriddb_nsfw))
                {
                    job.need_tile = false;
                    job.need_banner = false;
                    job.need_logo = false;
                }
                (job.need_tile || job.need_banner || job.need_logo || job.need_meta || job.need_shots)
                    .then_some(job)
            })
            .collect::<Vec<_>>();
        (jobs, app.lang, settings)
    };
    if pending.is_empty() {
        return;
    }
    let artwork = paths::artwork_dir();
    let steam_cache = paths::steam_library_cache_dir();
    std::thread::spawn(move || {
        let cache_opt = steam_cache.is_dir().then_some(steam_cache.as_path());
        let key_sig = settings.steamgriddb_api_key.trim().to_string();
        for job in pending {
            let id = job.id.clone();
            let had_art_req = job.need_tile || job.need_banner || job.need_logo;
            let fetched = arcana::wallpaper::fetch_metadata(&job, &artwork, cache_opt, lang, &settings);
            let decoded_tile = fetched
                .tile
                .as_ref()
                .and_then(|p| p.to_str())
                .and_then(|s| load_cover_thumb_rgba(s).map(|px| (s.to_string(), px)));
            let (did_change, refresh_selected) = {
                let mut app = state.lock().expect("library");
                if had_art_req {
                    app.attempted_auto
                        .insert((id.clone(), key_sig.clone(), settings.steamgriddb_nsfw));
                }
                let changed = arcana::wallpaper::remember_metadata(&mut app.library, &id, fetched);
                if changed {
                    let _ = save_library(&app.library_path, &app.library);
                }
                let is_sel = selected_id(&app).as_deref() == Some(id.as_str());
                (changed, changed && is_sel)
            };
            if !did_change {
                continue;
            }
            let state = state.clone();
            let ui = ui.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(window) = ui.upgrade() else {
                    return;
                };
                DETAIL_LRU.with(|lru| {
                    lru.borrow_mut().retain(|item| item.fp.id != id);
                });
                let previewing = matches!(window.get_mode(), 2 | 5);
                if let Some((tile_path, raw_px)) = decoded_tile {
                    COVER_CACHE.with(|cache| {
                        cache
                            .borrow_mut()
                            .insert(tile_path, (raw_to_slint_image(raw_px), true));
                    });
                    if !previewing {
                        let row_target = {
                            let app = state.lock().expect("library");
                            app.visible_ids.iter().position(|vid| vid == &id).and_then(|row| {
                                app.library
                                    .games
                                    .iter()
                                    .find(|g| g.id == id)
                                    .cloned()
                                    .map(|fresh| (row, row == app.selected, fresh))
                            })
                        };
                        if let Some((row, row_is_sel, fresh_game)) = row_target {
                            let cards_model = window.get_cards();
                            if row < cards_model.row_count() {
                                cards_model.set_row_data(row, card_from(&fresh_game));
                                if row_is_sel {
                                    window.invoke_sync_shown_card();
                                }
                            }
                        }
                    }
                }
                if refresh_selected && !previewing {
                    invalidate_game_caches(&id, &[]);
                    sync_selection(&window, &state, false);
                }
            });
        }
    });
}

fn spawn_gamepad(ui: slint::Weak<MainWindow>, state: Arc<Mutex<AppState>>) {
    std::thread::spawn(move || {
        let Ok(mut gilrs) = gilrs::Gilrs::new() else {
            return;
        };
        let mut last_stick = Instant::now() - Duration::from_secs(1);
        loop {
            while let Some(gilrs::Event { event, .. }) = gilrs.next_event() {
                let action = match event {
                    gilrs::EventType::ButtonPressed(button, _) => match button {
                        gilrs::Button::DPadLeft => Some(PadAction::Left),
                        gilrs::Button::DPadRight => Some(PadAction::Right),
                        gilrs::Button::South => Some(PadAction::Confirm),
                        gilrs::Button::East => Some(PadAction::Back),
                        gilrs::Button::West => Some(PadAction::Options),
                        gilrs::Button::Start => Some(PadAction::Fullscreen),
                        gilrs::Button::LeftTrigger => Some(PadAction::FilterPrev),
                        gilrs::Button::RightTrigger => Some(PadAction::FilterNext),
                        _ => None,
                    },
                    gilrs::EventType::AxisChanged(gilrs::Axis::LeftStickX, value, _) => {
                        if value.abs() < 0.55 || last_stick.elapsed() < Duration::from_millis(220) {
                            None
                        } else {
                            last_stick = Instant::now();
                            Some(if value < 0.0 { PadAction::Left } else { PadAction::Right })
                        }
                    }
                    _ => None,
                };
                if let Some(action) = action {
                    let ui = ui.clone();
                    let state = state.clone();
                    let _ = slint::invoke_from_event_loop(move || apply_pad(&ui, &state, action));
                }
            }
            gilrs.inc();
            std::thread::sleep(Duration::from_millis(16));
        }
    });
}

enum PadAction {
    Left,
    Right,
    Confirm,
    Back,
    Options,
    Fullscreen,
    FilterPrev,
    FilterNext,
}

fn apply_pad(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>, action: PadAction) {
    let Some(ui) = ui.upgrade() else {
        return;
    };
    match action {
        PadAction::Fullscreen => {
            let mut app = state.lock().expect("library");
            app.fullscreen = !app.fullscreen;
            let enabled = app.fullscreen;
            drop(app);
            ui.window().set_fullscreen(enabled);
        }
        PadAction::Back => ui.invoke_close_panel(),
        PadAction::Left if ui.get_mode() == 0 => ui.invoke_select(ui.get_selected() - 1),
        PadAction::Right if ui.get_mode() == 0 => ui.invoke_select(ui.get_selected() + 1),
        PadAction::Left | PadAction::Right => {}
        PadAction::Confirm => match ui.get_mode() {
            1 => ui.invoke_save_options(),
            2 => ui.invoke_confirm_add(),
            3 => ui.invoke_close_panel(),
            4 => ui.invoke_save_settings(),
            5 => ui.invoke_save_visuals(),
            _ => ui.invoke_play(),
        },
        PadAction::Options => {
            if ui.get_mode() == 0 {
                ui.invoke_request_options();
            }
        }
        PadAction::FilterPrev => shift_filter(&ui, state, -1),
        PadAction::FilterNext => shift_filter(&ui, state, 1),
    }
}

fn shift_filter(ui: &MainWindow, state: &Arc<Mutex<AppState>>, delta: i32) {
    if ui.get_mode() != 0 {
        return;
    }
    let count = 3 + state.lock().expect("library").categories.len() as i32;
    if count == 0 {
        return;
    }
    let mut index = ui.get_filter_index() + delta;
    if index < 0 {
        index = count - 1;
    }
    if index >= count {
        index = 0;
    }
    ui.invoke_pick_filter(index);
}

fn filter_from_index(index: i32, categories: &[String]) -> LibraryFilter {
    match index {
        1 => LibraryFilter::Hidden,
        2 => LibraryFilter::Uncategorized,
        n if n >= 3 => categories
            .get((n - 3) as usize)
            .cloned()
            .map(LibraryFilter::Category)
            .unwrap_or(LibraryFilter::All),
        _ => LibraryFilter::All,
    }
}

fn publish(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let mut app = state.lock().expect("library");
    app.categories = category_names(&app.library.games);
    let visible: Vec<Game> = visible_games(&app.library.games, &app.filter)
        .into_iter()
        .cloned()
        .collect();
    if visible.is_empty() {
        app.selected = 0;
    } else if app.selected >= visible.len() {
        app.selected = visible.len() - 1;
    }
    app.visible_ids = visible.iter().map(|game| game.id.clone()).collect();
    let selected = app.selected as i32;
    let filters: Vec<SharedString> = app.categories.iter().map(|name| name.as_str().into()).collect();
    drop(app);
    preload_covers(&visible);
    let cards: Vec<GameCard> = visible.iter().map(card_from).collect();
    ui.set_rail_fade_on(false);
    ui.set_selected(selected);
    ui.set_cards(ModelRc::new(VecModel::from(cards)));
    ui.set_extra_filters(ModelRc::new(VecModel::from(filters)));
    let ui_weak = ui.as_weak();
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(window) = ui_weak.upgrade() {
            window.set_rail_fade_on(true);
        }
    });
    sync_selection(ui, state, false);
}

fn card_from(game: &Game) -> GameCard {
    let (cover, has_cover) = cached_cover(&game.cover);
    let initial = game
        .title
        .chars()
        .next()
        .map(|ch| ch.to_uppercase().to_string())
        .unwrap_or_else(|| "?".into());
    GameCard {
        id: game.id.clone().into(),
        title: game.title.clone().into(),
        initial: initial.into(),
        cover,
        has_cover,
        locked: game.is_locked(),
    }
}

fn load_image(path: &str) -> (slint::Image, bool) {
    if path.is_empty() {
        return (slint::Image::default(), false);
    }
    match slint::Image::load_from_path(std::path::Path::new(path)) {
        Ok(image) => (image, true),
        Err(_) => (slint::Image::default(), false),
    }
}

fn raw_to_slint_image(raw: RawPixels) -> slint::Image {
    if raw.rgba {
        let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(raw.width, raw.height);
        buf.make_mut_bytes().copy_from_slice(&raw.bytes);
        slint::Image::from_rgba8(buf)
    } else {
        let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(raw.width, raw.height);
        buf.make_mut_bytes().copy_from_slice(&raw.bytes);
        slint::Image::from_rgb8(buf)
    }
}

thread_local! {
    static COVER_CACHE: RefCell<HashMap<String, (slint::Image, bool)>> = RefCell::new(HashMap::new());
    static DETAIL_LRU: RefCell<VecDeque<CachedDetail>> = RefCell::new(VecDeque::new());
    static SHOWN_HERO_KEY: RefCell<Option<String>> = const { RefCell::new(None) };
    static VISUALS_THUMBS: RefCell<[Vec<LoadedCandUi>; 3]> =
        const { RefCell::new([Vec::new(), Vec::new(), Vec::new()]) };
}

fn invalidate_game_caches(game_id: &str, cover_paths: &[&str]) {
    COVER_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        for p in cover_paths {
            if !p.is_empty() {
                map.remove(*p);
            }
        }
    });
    DETAIL_LRU.with(|lru| {
        lru.borrow_mut().retain(|item| item.fp.id != game_id);
    });
    SHOWN_HERO_KEY.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

fn preload_covers(games: &[Game]) {
    let mut missing: Vec<String> = Vec::new();
    COVER_CACHE.with(|cache| {
        let map = cache.borrow();
        for game in games {
            if !game.cover.is_empty()
                && !map.contains_key(&game.cover)
                && !missing.contains(&game.cover)
            {
                missing.push(game.cover.clone());
            }
        }
    });
    if missing.is_empty() {
        return;
    }
    let workers = missing.len().min(4);
    let chunk_size = missing.len().div_ceil(workers);
    let decoded: Vec<(String, Option<RawPixels>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = missing
            .chunks(chunk_size)
            .map(|slice| {
                scope.spawn(move || {
                    slice
                        .iter()
                        .map(|path| (path.clone(), load_cover_thumb_rgba(path)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    COVER_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        for (path, pixels) in decoded {
            let entry = if let Some(raw) = pixels {
                (raw_to_slint_image(raw), true)
            } else {
                load_image(&path)
            };
            map.insert(path, entry);
        }
    });
}

fn cached_cover(path: &str) -> (slint::Image, bool) {
    if path.is_empty() {
        return (slint::Image::default(), false);
    }
    if let Some(entry) = COVER_CACHE.with(|cache| cache.borrow().get(path).cloned()) {
        return entry;
    }
    let entry = load_cover_thumb_rgba(path)
        .map(|raw| (raw_to_slint_image(raw), true))
        .unwrap_or_else(|| load_image(path));
    COVER_CACHE.with(|cache| {
        cache.borrow_mut().insert(path.to_string(), entry.clone());
    });
    entry
}

fn detail_lru_get(fp: &AssetFingerprint) -> Option<CachedDetail> {
    DETAIL_LRU.with(|lru| {
        let mut list = lru.borrow_mut();
        let pos = list.iter().position(|item| &item.fp == fp)?;
        let item = list.remove(pos)?;
        list.push_back(item.clone());
        Some(item)
    })
}

fn detail_lru_contains(fp: &AssetFingerprint) -> bool {
    DETAIL_LRU.with(|lru| lru.borrow().iter().any(|item| &item.fp == fp))
}

fn detail_lru_put(entry: CachedDetail) {
    DETAIL_LRU.with(|lru| {
        let mut list = lru.borrow_mut();
        if let Some(pos) = list.iter().position(|item| item.fp.id == entry.fp.id) {
            list.remove(pos);
        }
        if list.len() >= DETAIL_CACHE_LIMIT {
            list.pop_front();
        }
        list.push_back(entry);
    });
}

fn fingerprint_of(game: &Game) -> AssetFingerprint {
    AssetFingerprint {
        id: game.id.clone(),
        banner: game.banner.clone(),
        logo: game.logo.clone(),
        shots: game.screenshots.iter().take(4).cloned().collect(),
    }
}

fn set_hero_smooth(ui: &MainWindow, key: &str, hero: slint::Image, has_hero: bool) {
    let effective_key = if has_hero { key } else { "" };
    let first_time = SHOWN_HERO_KEY.with(|slot| {
        let mut prev = slot.borrow_mut();
        match prev.as_deref() {
            None => {
                *prev = Some(effective_key.to_string());
                Some(true)
            }
            Some(old) if old == effective_key => None,
            Some(_) => {
                *prev = Some(effective_key.to_string());
                Some(false)
            }
        }
    });
    match first_time {
        Some(true) => {
            ui.set_current_hero(hero);
            ui.set_current_has_hero(has_hero);
        }
        Some(false) => {
            ui.invoke_transition_hero(hero, has_hero);
        }
        None => {}
    }
}

fn apply_cached_detail(ui: &MainWindow, detail: &CachedDetail) {
    ui.set_current_logo(detail.logo.clone());
    ui.set_current_has_logo(detail.has_logo);
    ui.set_current_shots(ModelRc::new(VecModel::from(detail.shots.clone())));
    set_hero_smooth(ui, &detail.fp.banner, detail.hero.clone(), detail.has_hero);
}

fn sync_tick(ui: &MainWindow, state: &AppState) {
    let clock = local_clock();
    if ui.get_current_clock().as_str() != clock {
        ui.set_current_clock(clock.into());
    }
    let Some(id) = state.visible_ids.get(state.selected) else {
        return;
    };
    let Some(started) = state.live.get(id) else {
        return;
    };
    let Some(game) = state.library.games.iter().find(|game| &game.id == id) else {
        return;
    };
    let live_secs = started.elapsed().as_secs();
    ui.set_current_session(format_session(live_secs, true).into());
    ui.set_current_total(format_total(game.playtime_seconds + live_secs).into());
}

fn sync_detail_meta(ui: &MainWindow, state: &AppState) -> Option<Game> {
    let Some(id) = state.visible_ids.get(state.selected) else {
        ui.set_current_title(SharedString::new());
        ui.set_current_locked(false);
        ui.set_current_steam(false);
        ui.set_current_session("—".into());
        ui.set_current_total("0 s".into());
        ui.set_current_last_played("—".into());
        ui.set_current_release_year(SharedString::new());
        ui.set_current_genres(string_model(&[]));
        return None;
    };
    let game = state.library.games.iter().find(|game| &game.id == id)?.clone();
    let live = state.live.get(&game.id).map(|start| start.elapsed().as_secs());
    let session_seconds = live.unwrap_or(game.last_session_seconds);
    let total = game.playtime_seconds + live.unwrap_or(0);
    let genres = if !game.genres.is_empty() {
        &game.genres
    } else {
        &game.categories
    };
    ui.set_current_title(game.title.clone().into());
    ui.set_current_locked(game.is_locked());
    ui.set_current_steam(game.kind == GameKind::Steam);
    ui.set_current_session(format_session(session_seconds, live.is_some()).into());
    ui.set_current_total(format_total(total).into());
    ui.set_current_last_played(format_last_played(&game.last_played, now_unix(), state.lang).into());
    ui.set_current_release_year(game.release_year.clone().into());
    ui.set_current_genres(string_model(genres));
    Some(game)
}

fn sync_selection(ui: &MainWindow, state: &Arc<Mutex<AppState>>, coalesce: bool) {
    let (selected_game, neighbors, loader) = {
        let app = state.lock().expect("library");
        let current = sync_detail_meta(ui, &app);
        let mut near = Vec::new();
        for idx in [app.selected.checked_add(1), app.selected.checked_sub(1)].into_iter().flatten() {
            if let Some(nid) = app.visible_ids.get(idx) {
                if let Some(ng) = app.library.games.iter().find(|g| &g.id == nid) {
                    let nfp = fingerprint_of(ng);
                    if !nfp.is_empty() && !near.contains(&nfp) {
                        near.push(nfp);
                    }
                }
            }
        }
        (current, near, app.loader.clone())
    };

    let Some(game) = selected_game else {
        loader.set_tasks(None, Vec::new());
        ui.set_current_shots(ModelRc::new(VecModel::from(Vec::<slint::Image>::new())));
        ui.set_current_has_logo(false);
        set_hero_smooth(ui, "", slint::Image::default(), false);
        return;
    };

    let fp = fingerprint_of(&game);
    let prefetch: Vec<AssetFingerprint> = neighbors
        .into_iter()
        .filter(|nfp| !detail_lru_contains(nfp))
        .collect();

    if fp.is_empty() {
        loader.set_tasks(None, prefetch);
        ui.set_current_shots(ModelRc::new(VecModel::from(Vec::<slint::Image>::new())));
        ui.set_current_has_logo(false);
        set_hero_smooth(ui, "", slint::Image::default(), false);
        return;
    }

    if let Some(cached) = detail_lru_get(&fp) {
        loader.set_tasks(None, prefetch);
        apply_cached_detail(ui, &cached);
        return;
    }

    ui.set_current_has_logo(false);
    if fp.shots.is_empty() {
        ui.set_current_shots(ModelRc::new(VecModel::from(Vec::<slint::Image>::new())));
    }
    loader.set_tasks(Some((fp, coalesce)), prefetch);
}

fn decode_detail_assets(
    fp: AssetFingerprint,
    abort: impl Fn() -> bool,
) -> Option<DecodedDetail> {
    if abort() {
        return None;
    }
    let hero = load_hero_rgb(&fp.banner);
    if abort() {
        return None;
    }
    let logo = load_trimmed_logo_rgba(&fp.logo);
    if abort() {
        return None;
    }
    let mut shots = Vec::with_capacity(fp.shots.len());
    for shot_path in &fp.shots {
        if abort() {
            return None;
        }
        if let Some(px) = load_inlaid_shot_rgba(shot_path) {
            shots.push(px);
        }
    }
    Some(DecodedDetail { fp, hero, logo, shots })
}

fn spawn_detail_loader(
    ui: slint::Weak<MainWindow>,
    state: Arc<Mutex<AppState>>,
    loader: Arc<DetailLoader>,
) {
    std::thread::spawn(move || loop {
        let task = {
            let mut q = loader.queue.lock().expect("detail queue");
            while q.primary.is_none() && q.prefetch.is_empty() {
                q = loader.cv.wait(q).expect("detail wait");
            }
            if let Some(primary) = q.primary.take() {
                Ok(primary)
            } else {
                Err(q.prefetch.remove(0))
            }
        };

        match task {
            Ok((gen_id, fp, coalesce)) => {
                if coalesce {
                    let q = loader.queue.lock().expect("detail queue");
                    let (q, _) = loader
                        .cv
                        .wait_timeout_while(q, Duration::from_millis(22), |q| {
                            q.primary.is_none() && loader.generation.load(Ordering::SeqCst) == gen_id
                        })
                        .expect("coalesce wait");
                    if q.primary.is_some() || loader.generation.load(Ordering::SeqCst) != gen_id {
                        continue;
                    }
                }
                let Some(decoded) = decode_detail_assets(fp, || {
                    loader.generation.load(Ordering::SeqCst) != gen_id
                }) else {
                    continue;
                };
                if loader.generation.load(Ordering::SeqCst) != gen_id {
                    continue;
                }
                let ui_handle = ui.clone();
                let state_handle = state.clone();
                let loader_handle = loader.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let cached = build_cached_detail(decoded);
                    let id = cached.fp.id.clone();
                    detail_lru_put(cached.clone());
                    let Some(window) = ui_handle.upgrade() else {
                        return;
                    };
                    let still_selected = loader_handle.generation.load(Ordering::SeqCst) == gen_id
                        || selected_id(&state_handle.lock().expect("library")).as_deref()
                            == Some(id.as_str());
                    if still_selected {
                        apply_cached_detail(&window, &cached);
                    }
                });
            }
            Err(prefetch_fp) => {
                let Some(decoded) = decode_detail_assets(prefetch_fp, || {
                    loader.queue.lock().expect("detail queue").primary.is_some()
                }) else {
                    continue;
                };
                let ui_handle = ui.clone();
                let state_handle = state.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let cached = build_cached_detail(decoded);
                    let fp = cached.fp.clone();
                    detail_lru_put(cached.clone());
                    if let Some(window) = ui_handle.upgrade() {
                        let current_matches = {
                            let app = state_handle.lock().expect("library");
                            selected_id(&app)
                                .and_then(|id| app.library.games.iter().find(|g| g.id == id))
                                .map(|g| fingerprint_of(g) == fp)
                                .unwrap_or(false)
                        };
                        if current_matches {
                            apply_cached_detail(&window, &cached);
                        }
                    }
                });
            }
        }
    });
}

fn build_cached_detail(decoded: DecodedDetail) -> CachedDetail {
    let (hero, has_hero) = match decoded.hero {
        Some(raw) => (raw_to_slint_image(raw), true),
        None if !decoded.fp.banner.is_empty() => load_image(&decoded.fp.banner),
        None => (slint::Image::default(), false),
    };
    let (logo, has_logo) = match decoded.logo {
        Some(raw) => (raw_to_slint_image(raw), true),
        None => (slint::Image::default(), false),
    };
    let shots = decoded.shots.into_iter().map(raw_to_slint_image).collect();
    CachedDetail {
        fp: decoded.fp,
        hero,
        has_hero,
        logo,
        has_logo,
        shots,
    }
}

fn selected_id(state: &AppState) -> Option<String> {
    state.visible_ids.get(state.selected).cloned()
}

fn play_selected(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    if window.get_mode() != 0 {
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
    if game.is_locked() {
        window.set_notice(NOTICE_MISSING);
        publish(&window, state);
        return;
    }
    if game.kind == GameKind::Umu && !state.lock().expect("library").tools.umu.is_file() {
        window.set_notice(NOTICE_UMU);
        return;
    }
    let proton = match resolved_proton(&game) {
        Ok(path) => path,
        Err(_) => {
            window.set_notice(NOTICE_PROTON);
            return;
        }
    };
    let plan = match plan_game(&game, proton.as_deref(), &state.lock().expect("library").tools) {
        Ok(plan) => plan,
        Err(_) => {
            window.set_notice(NOTICE_START);
            return;
        }
    };
    let tracks = plan.tracks_session;
    if tracks && state.lock().expect("library").live.contains_key(&id) {
        return;
    }
    match spawn(&plan) {
        Ok(mut child) => {
            window.set_notice(0);
            {
                let mut app = state.lock().expect("library");
                touch_last_played(&mut app.library, &id);
                if tracks {
                    app.live.insert(id.clone(), Instant::now());
                }
                let _ = save_library(&app.library_path, &app.library);
            }
            let _ = sync_detail_meta(&window, &state.lock().expect("library"));
            if tracks {
                watch_game(child, id, ui.clone(), state.clone());
            } else {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
        }
        Err(_) => window.set_notice(NOTICE_START),
    }
}

fn watch_game(mut child: std::process::Child, id: String, ui: slint::Weak<MainWindow>, state: Arc<Mutex<AppState>>) {
    std::thread::spawn(move || {
        let _ = child.wait();
        let _ = slint::invoke_from_event_loop(move || {
            let mut app = state.lock().expect("library");
            let Some(started) = app.live.remove(&id) else {
                return;
            };
            let elapsed = started.elapsed().as_secs();
            if let Some(game) = app.library.games.iter_mut().find(|game| game.id == id) {
                game.playtime_seconds += elapsed;
                game.last_session_seconds = elapsed;
                game.last_played = now_stamp();
            }
            let _ = save_library(&app.library_path, &app.library);
            drop(app);
            if let Some(window) = ui.upgrade() {
                let _ = sync_detail_meta(&window, &state.lock().expect("library"));
            }
        });
    });
}

fn open_options(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let app = state.lock().expect("library");
    let Some(id) = selected_id(&app) else {
        return;
    };
    let Some(game) = app.library.games.iter().find(|game| game.id == id) else {
        return;
    };
    let index = app
        .protons
        .iter()
        .position(|name| name == &game.proton)
        .unwrap_or(0) as i32;
    ui.set_edit_proton_index(index);
    ui.set_edit_gamemode(game.gamemode);
    ui.set_edit_mangohud(game.mangohud);
    ui.set_edit_gamescope(game.gamescope);
    ui.set_edit_arguments(game.launch_arguments.clone().into());
    ui.set_edit_prelaunch(game.pre_launch.clone().into());
    ui.set_edit_category(game.categories.join(", ").into());
    ui.set_edit_hidden(game.hidden);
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
    {
        let mut app = state.lock().expect("library");
        let proton = if steam {
            None
        } else {
            app.protons.get(proton_index).cloned()
        };
        let Some(game) = app.library.games.iter_mut().find(|game| game.id == id) else {
            return;
        };
        if !steam {
            if let Some(proton) = proton {
                game.proton = proton;
            }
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
        let _ = save_library(&app.library_path, &app.library);
    }
    window.set_mode(0);
    publish(&window, state);
}

fn open_settings(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let settings = state.lock().expect("library").settings.clone();
    ui.set_edit_sgdb_key(settings.steamgriddb_api_key.into());
    ui.set_edit_sgdb_nsfw(settings.steamgriddb_nsfw);
    ui.set_mode(4);
    ui.set_notice(0);
}

fn save_settings_panel(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let next = AppSettings {
        steamgriddb_api_key: window.get_edit_sgdb_key().trim().to_string(),
        steamgriddb_nsfw: window.get_edit_sgdb_nsfw(),
    };
    let (changed, has_key) = {
        let mut app = state.lock().expect("library");
        let diff = app.settings != next;
        let has_key = !next.steamgriddb_api_key.is_empty();
        app.settings = next;
        let _ = import::save_settings(&app.settings_path, &app.settings);
        (diff, has_key)
    };
    window.set_has_sgdb_key(has_key);
    window.set_mode(0);
    if changed {
        spawn_wallpapers(ui.clone(), state.clone());
    }
}

fn slot_from_tab(tab: usize) -> ArtSlot {
    match tab {
        1 => ArtSlot::Banner,
        2 => ArtSlot::Logo,
        _ => ArtSlot::Tile,
    }
}

fn draft_initial(title: &str) -> SharedString {
    title
        .trim()
        .chars()
        .next()
        .map(|ch| ch.to_uppercase().to_string())
        .unwrap_or_else(|| "+".into())
        .into()
}

fn purge_visuals_ram(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    {
        let mut app = state.lock().expect("library");
        app.vis_async.cancel_all();
        app.visuals = None;
    }
    VISUALS_THUMBS.with(|store| {
        *store.borrow_mut() = [Vec::new(), Vec::new(), Vec::new()];
    });
    ui.set_art_items(ModelRc::new(VecModel::from(Vec::<ArtItem>::new())));
    ui.set_art_loading(false);
    ui.set_art_picked_key(SharedString::new());
    ui.set_draft_card(GameCard {
        id: SharedString::new(),
        title: SharedString::new(),
        initial: SharedString::new(),
        cover: slint::Image::default(),
        has_cover: false,
        locked: false,
    });
}

fn close_active_panel(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let mode = ui.get_mode();
    let had_visuals = matches!(mode, 2 | 5);
    if had_visuals {
        purge_visuals_ram(ui, state);
    }
    ui.set_draft_stage(false);
    ui.set_notice(0);
    ui.set_mode(0);
    if had_visuals {
        SHOWN_HERO_KEY.with(|slot| *slot.borrow_mut() = None);
        publish(ui, state);
    }
}

fn open_add_panel(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    purge_visuals_ram(ui, state);
    let (has_key, placeholder) = {
        let mut app = state.lock().expect("library");
        let has_key = !app.settings.steamgriddb_api_key.trim().is_empty();
        let placeholder = if app.lang == "fr" { "Nouveau jeu" } else { "New game" };
        app.visuals = Some(VisualsSession {
            is_add: true,
            target_game_id: None,
            app_id_hint: None,
            original_title: String::new(),
            current_paths: CurrentArtPaths::default(),
            tab: 0,
            source_filter: 0,
            decisions: [
                SlotDecision::Auto(Option::None),
                SlotDecision::Auto(Option::None),
                SlotDecision::Auto(Option::None),
            ],
            manual_locked: [false; 3],
            settled_hd: [Option::None, Option::None, Option::None],
        });
        (has_key, placeholder)
    };

    ui.set_new_title(SharedString::new());
    ui.set_new_path(SharedString::new());
    ui.set_art_query(SharedString::new());
    ui.set_art_tab(0);
    ui.set_art_source_filter(0);
    ui.set_art_choice_mode(0);
    ui.set_has_sgdb_key(has_key);
    ui.set_draft_card(GameCard {
        id: "__draft__".into(),
        title: placeholder.into(),
        initial: "+".into(),
        cover: slint::Image::default(),
        has_cover: false,
        locked: false,
    });
    ui.set_draft_stage(true);
    ui.set_current_title(placeholder.into());
    ui.set_current_has_logo(false);
    set_hero_smooth(ui, "__draft_empty__", slint::Image::default(), false);
    ui.set_notice(0);
    ui.set_mode(2);
}

fn open_visuals_panel(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    purge_visuals_ram(ui, state);
    let setup = {
        let mut app = state.lock().expect("library");
        let Some(id) = selected_id(&app) else {
            return;
        };
        let Some(game) = app.library.games.iter().find(|g| g.id == id).cloned() else {
            return;
        };
        let has_key = !app.settings.steamgriddb_api_key.trim().is_empty();
        let app_id_hint = if game.kind == GameKind::Steam
            && !game.path.is_empty()
            && game.path.chars().all(|c| c.is_ascii_digit())
        {
            Some(game.path.clone())
        } else {
            Option::None
        };
        let dec = |m: ArtMode| match m {
            ArtMode::None => SlotDecision::None,
            other => SlotDecision::KeepOriginal(other),
        };
        app.visuals = Some(VisualsSession {
            is_add: false,
            target_game_id: Some(game.id.clone()),
            app_id_hint,
            original_title: game.title.clone(),
            current_paths: CurrentArtPaths {
                tile: game.cover.clone(),
                banner: game.banner.clone(),
                logo: game.logo.clone(),
                local_icon: game.icon.clone(),
            },
            tab: 0,
            source_filter: 0,
            decisions: [
                dec(game.cover_mode),
                dec(game.banner_mode),
                dec(game.logo_mode),
            ],
            manual_locked: [
                game.cover_mode != ArtMode::Auto,
                game.banner_mode != ArtMode::Auto,
                game.logo_mode != ArtMode::Auto,
            ],
            settled_hd: [Option::None, Option::None, Option::None],
        });
        (has_key, game.title)
    };

    ui.set_draft_stage(false);
    ui.set_has_sgdb_key(setup.0);
    ui.set_art_query(setup.1.clone().into());
    ui.set_art_tab(0);
    ui.set_art_source_filter(0);
    ui.set_notice(0);
    ui.set_mode(5);
    sync_art_gallery_ui(ui, state);
    start_art_search(ui, state, setup.1);
}

fn handle_edit_new_title(ui: &MainWindow, state: &Arc<Mutex<AppState>>, text: &str) {
    let trimmed = text.trim();
    let fallback = {
        let app = state.lock().expect("library");
        if app.lang == "fr" { "Nouveau jeu" } else { "New game" }
    };
    let shown = if trimmed.is_empty() { fallback } else { trimmed };
    ui.set_current_title(shown.into());
    let mut card = ui.get_draft_card();
    card.title = shown.into();
    card.initial = draft_initial(trimmed);
    ui.set_draft_card(card);
}

fn choice_mode_code(dec: &SlotDecision) -> (i32, String) {
    match dec {
        SlotDecision::KeepOriginal(ArtMode::Auto) => (0, String::new()),
        SlotDecision::KeepOriginal(ArtMode::Custom) => (1, String::new()),
        SlotDecision::KeepOriginal(ArtMode::None) | SlotDecision::None => (2, String::new()),
        SlotDecision::Auto(cand) => (
            0,
            cand.as_ref().map(|c| c.key.clone()).unwrap_or_default(),
        ),
        SlotDecision::Custom(cand) => (1, cand.key.clone()),
    }
}

fn filtered_thumbs_for(tab: usize, source_filter: i32) -> Vec<LoadedCandUi> {
    VISUALS_THUMBS.with(|store| {
        let borrow = store.borrow();
        let Some(list) = borrow.get(tab) else {
            return Vec::new();
        };
        list.iter()
            .filter(|entry| {
                source_filter == 0 || entry.cand.source.filter_code() == source_filter
            })
            .cloned()
            .collect()
    })
}

fn sync_art_gallery_ui(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let (tab, source_filter, mode_code, mut picked_key) = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        let (mc, pk) = choice_mode_code(&session.decisions[session.tab]);
        (session.tab, session.source_filter, mc, pk)
    };

    let filtered = filtered_thumbs_for(tab, source_filter);
    if picked_key.is_empty() && mode_code != 2 {
        if let Some(current) = filtered.iter().find(|e| e.cand.source == ArtSource::Current) {
            picked_key = current.cand.key.clone();
        }
    }

    let items: Vec<ArtItem> = filtered
        .into_iter()
        .map(|entry| ArtItem {
            key: entry.cand.key.into(),
            badge: entry.cand.badge.into(),
            detail: entry.cand.detail.into(),
            source_code: entry.cand.source.filter_code(),
            thumb: entry.thumb,
            has_thumb: true,
        })
        .collect();

    ui.set_art_tab(tab as i32);
    ui.set_art_source_filter(source_filter);
    ui.set_art_choice_mode(mode_code);
    ui.set_art_picked_key(picked_key.into());
    ui.set_art_items(ModelRc::new(VecModel::from(items)));
}

fn handle_pick_art_tab(ui: &MainWindow, state: &Arc<Mutex<AppState>>, tab: i32) {
    let clamped = tab.clamp(0, 2) as usize;
    {
        let mut app = state.lock().expect("library");
        if let Some(ref mut session) = app.visuals {
            session.tab = clamped;
        }
    }
    sync_art_gallery_ui(ui, state);
}

fn handle_pick_art_source(ui: &MainWindow, state: &Arc<Mutex<AppState>>, src: i32) {
    let clamped = src.clamp(0, 3);
    {
        let mut app = state.lock().expect("library");
        if let Some(ref mut session) = app.visuals {
            session.source_filter = clamped;
        }
    }
    sync_art_gallery_ui(ui, state);
}

fn apply_stage_preview_image(
    ui: &MainWindow,
    state: &Arc<Mutex<AppState>>,
    slot: usize,
    key: &str,
    image: slint::Image,
) {
    let (is_add, target_id) = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        (session.is_add, session.target_game_id.clone())
    };

    match slot {
        0 => {
            if is_add {
                let mut card = ui.get_draft_card();
                card.cover = image;
                card.has_cover = true;
                ui.set_draft_card(card);
            } else if let Some(gid) = target_id {
                let row_opt = {
                    let app = state.lock().expect("library");
                    app.visible_ids.iter().position(|vid| vid == &gid).and_then(|row| {
                        app.library
                            .games
                            .iter()
                            .find(|g| g.id == gid)
                            .cloned()
                            .map(|g| (row, row == app.selected, g))
                    })
                };
                if let Some((row, is_sel, game)) = row_opt {
                    let mut card = card_from(&game);
                    card.cover = image;
                    card.has_cover = true;
                    let model = ui.get_cards();
                    if row < model.row_count() {
                        model.set_row_data(row, card);
                        if is_sel {
                            ui.invoke_sync_shown_card();
                        }
                    }
                }
            }
        }
        1 => {
            set_hero_smooth(ui, key, image, true);
        }
        2 => {
            ui.set_current_logo(image);
            ui.set_current_has_logo(true);
        }
        _ => {}
    }
}

fn apply_stage_preview_clear(ui: &MainWindow, state: &Arc<Mutex<AppState>>, slot: usize) {
    let (is_add, target_id) = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        (session.is_add, session.target_game_id.clone())
    };

    match slot {
        0 => {
            if is_add {
                let mut card = ui.get_draft_card();
                card.cover = slint::Image::default();
                card.has_cover = false;
                ui.set_draft_card(card);
            } else if let Some(gid) = target_id {
                let row_opt = {
                    let app = state.lock().expect("library");
                    app.visible_ids.iter().position(|vid| vid == &gid).and_then(|row| {
                        app.library
                            .games
                            .iter()
                            .find(|g| g.id == gid)
                            .cloned()
                            .map(|g| (row, row == app.selected, g))
                    })
                };
                if let Some((row, is_sel, mut game)) = row_opt {
                    game.cover.clear();
                    let card = card_from(&game);
                    let model = ui.get_cards();
                    if row < model.row_count() {
                        model.set_row_data(row, card);
                        if is_sel {
                            ui.invoke_sync_shown_card();
                        }
                    }
                }
            }
        }
        1 => {
            set_hero_smooth(ui, "", slint::Image::default(), false);
        }
        2 => {
            ui.set_current_has_logo(false);
        }
        _ => {}
    }
}

fn trigger_hd_preview(ui_weak: slint::Weak<MainWindow>, state: Arc<Mutex<AppState>>, slot: usize, cand: ArtCandidate) {
    let (vis_async, gen_id) = {
        let mut app = state.lock().expect("library");
        let vis_async = app.vis_async.clone();
        let gen_id = vis_async.preview_gen[slot].fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(ref mut session) = app.visuals {
            // Release previous HD buffer for this slot immediately before loading next
            session.settled_hd[slot] = Option::None;
        }
        (vis_async, gen_id)
    };

    std::thread::spawn(move || {
        if vis_async.preview_gen[slot].load(Ordering::SeqCst) != gen_id {
            return;
        }
        let Some(prepared) = prepare_candidate_art(&cand) else {
            return;
        };
        if vis_async.preview_gen[slot].load(Ordering::SeqCst) != gen_id {
            return;
        }
        let stage_raw = match &prepared {
            PreparedArt::Tile { stage_thumb, .. } => stage_thumb.clone(),
            PreparedArt::Banner { stage_rgb, .. } => stage_rgb.clone(),
            PreparedArt::Logo(raw) => raw.clone(),
        };
        let key = cand.key.clone();
        {
            let mut app = state.lock().expect("library");
            if app.vis_async.preview_gen[slot].load(Ordering::SeqCst) != gen_id {
                return;
            }
            let Some(ref mut session) = app.visuals else {
                return;
            };
            session.settled_hd[slot] = Some((key.clone(), prepared));
        }
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_weak.upgrade() else {
                return;
            };
            let still_valid = {
                let app = state.lock().expect("library");
                app.visuals.is_some()
                    && app.vis_async.preview_gen[slot].load(Ordering::SeqCst) == gen_id
            };
            if still_valid {
                apply_stage_preview_image(&window, &state, slot, &key, raw_to_slint_image(stage_raw));
            }
        });
    });
}

fn handle_pick_art_mode(ui: &MainWindow, state: &Arc<Mutex<AppState>>, mode_code: i32) {
    let tab = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        session.tab
    };

    if mode_code == 2 {
        {
            let mut app = state.lock().expect("library");
            app.vis_async.preview_gen[tab].fetch_add(1, Ordering::SeqCst);
            if let Some(ref mut session) = app.visuals {
                session.decisions[tab] = SlotDecision::None;
                session.manual_locked[tab] = true;
                session.settled_hd[tab] = Option::None;
            }
        }
        apply_stage_preview_clear(ui, state, tab);
        sync_art_gallery_ui(ui, state);
        return;
    }

    // Automatic mode (`0`): pick the first priority non-Current candidate
    let top_auto = VISUALS_THUMBS.with(|store| {
        store.borrow()[tab]
            .iter()
            .find(|e| e.cand.source != ArtSource::Current)
            .cloned()
    });
    {
        let mut app = state.lock().expect("library");
        app.vis_async.preview_gen[tab].fetch_add(1, Ordering::SeqCst);
        if let Some(ref mut session) = app.visuals {
            session.decisions[tab] = SlotDecision::Auto(top_auto.as_ref().map(|e| e.cand.clone()));
            session.manual_locked[tab] = false;
            session.settled_hd[tab] = Option::None;
        }
    }
    if let Some(entry) = top_auto {
        apply_stage_preview_image(ui, state, tab, &entry.cand.key, entry.thumb);
        trigger_hd_preview(ui.as_weak(), state.clone(), tab, entry.cand);
    } else {
        apply_stage_preview_clear(ui, state, tab);
    }
    sync_art_gallery_ui(ui, state);
}

fn handle_pick_art_item(ui: &MainWindow, state: &Arc<Mutex<AppState>>, index: i32) {
    if index < 0 {
        return;
    }
    let (tab, source_filter) = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        (session.tab, session.source_filter)
    };
    let filtered = filtered_thumbs_for(tab, source_filter);
    let Some(picked) = filtered.get(index as usize).cloned() else {
        return;
    };
    {
        let mut app = state.lock().expect("library");
        if let Some(ref mut session) = app.visuals {
            session.decisions[tab] = SlotDecision::Custom(picked.cand.clone());
            session.manual_locked[tab] = true;
        }
    }
    apply_stage_preview_image(ui, state, tab, &picked.cand.key, picked.thumb);
    trigger_hd_preview(ui.as_weak(), state.clone(), tab, picked.cand);
    sync_art_gallery_ui(ui, state);
}

fn handle_pick_local_art(ui_weak: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let tab = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        session.tab
    };
    let file = rfd::FileDialog::new()
        .add_filter("Images", &["png", "jpg", "jpeg", "webp", "ico"])
        .pick_file();
    let Some(file) = file else {
        return;
    };
    let slot = slot_from_tab(tab);
    let Some(cand) = candidate_from_local_file(slot, &file, ArtSource::Local) else {
        return;
    };
    let Some(raw_thumb) = load_candidate_thumb(&cand) else {
        return;
    };
    let Some(ui) = ui_weak.upgrade() else {
        return;
    };
    let thumb_img = raw_to_slint_image(raw_thumb);
    VISUALS_THUMBS.with(|store| {
        let mut borrow = store.borrow_mut();
        borrow[tab].retain(|e| e.cand.full_url != cand.full_url);
        borrow[tab].insert(
            0,
            LoadedCandUi {
                cand: cand.clone(),
                thumb: thumb_img.clone(),
            },
        );
        if borrow[tab].len() > arcana::wallpaper::MAX_CANDIDATES_PER_SLOT {
            borrow[tab].pop();
        }
    });
    {
        let mut app = state.lock().expect("library");
        if let Some(ref mut session) = app.visuals {
            session.source_filter = 0;
            session.decisions[tab] = SlotDecision::Custom(cand.clone());
            session.manual_locked[tab] = true;
        }
    }
    apply_stage_preview_image(&ui, state, tab, &cand.key, thumb_img);
    trigger_hd_preview(ui.as_weak(), state.clone(), tab, cand);
    sync_art_gallery_ui(&ui, state);
}

fn start_art_search(ui: &MainWindow, state: &Arc<Mutex<AppState>>, query: String) {
    let setup = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        let gen_id = app.vis_async.search_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let use_hint = if arcana::wallpaper::titles_match(&query, &session.original_title) {
            session.app_id_hint.clone()
        } else {
            Option::None
        };
        (
            gen_id,
            app.vis_async.clone(),
            use_hint,
            session.current_paths.clone(),
            app.lang,
            app.settings.clone(),
        )
    };

    ui.set_art_loading(true);
    let ui_weak = ui.as_weak();
    let state_clone = state.clone();

    std::thread::spawn(move || {
        let (gen_id, vis_async, app_id_hint, current_paths, lang, settings) = setup;
        if vis_async.search_gen.load(Ordering::SeqCst) != gen_id {
            return;
        }
        let steam_cache = paths::steam_library_cache_dir();
        let cache_opt = steam_cache.is_dir().then_some(steam_cache.as_path());
        let catalog = discover_art_catalog(
            &query,
            app_id_hint.as_deref(),
            &current_paths,
            cache_opt,
            lang,
            &settings,
        );
        if vis_async.search_gen.load(Ordering::SeqCst) != gen_id {
            return;
        }

        let decode_list = |cands: Vec<ArtCandidate>| -> Vec<(ArtCandidate, RawPixels)> {
            if cands.is_empty() {
                return Vec::new();
            }
            let workers = cands.len().min(4);
            let chunk = cands.len().div_ceil(workers);
            std::thread::scope(|scope| {
                let handles: Vec<_> = cands
                    .chunks(chunk)
                    .map(|slice| {
                        let va = &vis_async;
                        scope.spawn(move || {
                            let mut out = Vec::new();
                            for c in slice {
                                if va.search_gen.load(Ordering::SeqCst) != gen_id {
                                    break;
                                }
                                if let Some(px) = load_candidate_thumb(c) {
                                    out.push((c.clone(), px));
                                }
                            }
                            out
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .flat_map(|h| h.join().unwrap_or_default())
                    .collect()
            })
        };

        let decoded_tiles = decode_list(catalog.tiles);
        if vis_async.search_gen.load(Ordering::SeqCst) != gen_id {
            return;
        }
        let decoded_banners = decode_list(catalog.banners);
        if vis_async.search_gen.load(Ordering::SeqCst) != gen_id {
            return;
        }
        let decoded_logos = decode_list(catalog.logos);
        if vis_async.search_gen.load(Ordering::SeqCst) != gen_id {
            return;
        }

        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_weak.upgrade() else {
                return;
            };
            let valid = {
                let app = state_clone.lock().expect("library");
                app.visuals.is_some()
                    && app.vis_async.search_gen.load(Ordering::SeqCst) == gen_id
            };
            if !valid {
                return;
            }

            let to_ui = |vec: Vec<(ArtCandidate, RawPixels)>| -> Vec<LoadedCandUi> {
                vec.into_iter()
                    .map(|(cand, raw)| LoadedCandUi {
                        cand,
                        thumb: raw_to_slint_image(raw),
                    })
                    .collect()
            };
            let ui_lists = [
                to_ui(decoded_tiles),
                to_ui(decoded_banners),
                to_ui(decoded_logos),
            ];

            let mut auto_previews: Vec<(usize, LoadedCandUi)> = Vec::new();
            {
                let mut app = state_clone.lock().expect("library");
                if let Some(ref mut session) = app.visuals {
                    for slot in 0..3 {
                        if session.manual_locked[slot] {
                            continue;
                        }
                        if matches!(session.decisions[slot], SlotDecision::Auto(_)) {
                            let top = ui_lists[slot]
                                .iter()
                                .find(|e| e.cand.source != ArtSource::Current)
                                .cloned();
                            session.decisions[slot] =
                                SlotDecision::Auto(top.as_ref().map(|e| e.cand.clone()));
                            if let Some(entry) = top {
                                auto_previews.push((slot, entry));
                            } else if session.is_add {
                                // Clear empty auto slot in draft mode
                                session.settled_hd[slot] = Option::None;
                            }
                        }
                    }
                }
            }

            VISUALS_THUMBS.with(|store| {
                *store.borrow_mut() = ui_lists;
            });
            window.set_art_loading(false);

            for (slot, entry) in auto_previews {
                apply_stage_preview_image(
                    &window,
                    &state_clone,
                    slot,
                    &entry.cand.key,
                    entry.thumb,
                );
                trigger_hd_preview(window.as_weak(), state_clone.clone(), slot, entry.cand);
            }
            sync_art_gallery_ui(&window, &state_clone);
        });
    });
}

fn commit_slot_decisions(
    game: &mut Game,
    decisions: [SlotDecision; 3],
    settled_hd: [Option<(String, PreparedArt)>; 3],
    artwork_dir: &std::path::Path,
) -> Vec<(ArtSlot, ArtMode, ArtCandidate)> {
    let mut deferred = Vec::new();
    for slot in 0..3 {
        let target_slot = slot_from_tab(slot);
        match (&decisions[slot], &settled_hd[slot]) {
            (SlotDecision::KeepOriginal(_), _) => {}
            (SlotDecision::None, _) => match target_slot {
                ArtSlot::Tile => {
                    game.cover.clear();
                    game.cover_mode = ArtMode::None;
                }
                ArtSlot::Banner => {
                    game.banner.clear();
                    game.banner_mode = ArtMode::None;
                }
                ArtSlot::Logo => {
                    game.logo.clear();
                    game.logo_mode = ArtMode::None;
                }
            },
            (SlotDecision::Auto(cand_opt), hd_opt) => {
                match target_slot {
                    ArtSlot::Tile => game.cover_mode = ArtMode::Auto,
                    ArtSlot::Banner => game.banner_mode = ArtMode::Auto,
                    ArtSlot::Logo => game.logo_mode = ArtMode::Auto,
                }
                if let Some(cand) = cand_opt {
                    let saved = hd_opt
                        .as_ref()
                        .filter(|(k, _)| k == &cand.key)
                        .and_then(|(_, prep)| save_prepared_art(&game.id, prep, artwork_dir));
                    if let Some(path) = saved {
                        apply_saved_path(game, target_slot, path);
                    } else {
                        deferred.push((target_slot, ArtMode::Auto, cand.clone()));
                    }
                }
            }
            (SlotDecision::Custom(cand), hd_opt) => {
                match target_slot {
                    ArtSlot::Tile => game.cover_mode = ArtMode::Custom,
                    ArtSlot::Banner => game.banner_mode = ArtMode::Custom,
                    ArtSlot::Logo => game.logo_mode = ArtMode::Custom,
                }
                let saved = hd_opt
                    .as_ref()
                    .filter(|(k, _)| k == &cand.key)
                    .and_then(|(_, prep)| save_prepared_art(&game.id, prep, artwork_dir));
                if let Some(path) = saved {
                    apply_saved_path(game, target_slot, path);
                } else {
                    deferred.push((target_slot, ArtMode::Custom, cand.clone()));
                }
            }
        }
    }
    deferred
}

fn apply_saved_path(game: &mut Game, slot: ArtSlot, path: PathBuf) {
    let path_str = path.to_string_lossy().into_owned();
    match slot {
        ArtSlot::Tile => {
            game.cover = path_str.clone();
            if !arcana::wallpaper::tile_art_is_ready(&game.icon) {
                game.icon = path_str;
            }
        }
        ArtSlot::Banner => game.banner = path_str,
        ArtSlot::Logo => game.logo = path_str,
    }
}

fn spawn_deferred_saves(
    ui: slint::Weak<MainWindow>,
    state: Arc<Mutex<AppState>>,
    game_id: String,
    deferred: Vec<(ArtSlot, ArtMode, ArtCandidate)>,
) {
    if deferred.is_empty() {
        return;
    }
    let artwork = paths::artwork_dir();
    std::thread::spawn(move || {
        for (slot, mode, cand) in deferred {
            let Some(prepared) = prepare_candidate_art(&cand) else {
                continue;
            };
            let Some(saved) = save_prepared_art(&game_id, &prepared, &artwork) else {
                continue;
            };
            let tile_px = if slot == ArtSlot::Tile {
                saved
                    .to_str()
                    .and_then(|s| load_cover_thumb_rgba(s).map(|px| (s.to_string(), px)))
            } else {
                Option::None
            };
            let updated = {
                let mut app = state.lock().expect("library");
                let Some(game) = app.library.games.iter_mut().find(|g| g.id == game_id) else {
                    continue;
                };
                match slot {
                    ArtSlot::Tile => game.cover_mode = mode,
                    ArtSlot::Banner => game.banner_mode = mode,
                    ArtSlot::Logo => game.logo_mode = mode,
                }
                apply_saved_path(game, slot, saved);
                let _ = save_library(&app.library_path, &app.library);
                true
            };
            if !updated {
                continue;
            }
            let ui_clone = ui.clone();
            let state_clone = state.clone();
            let gid = game_id.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(window) = ui_clone.upgrade() else {
                    return;
                };
                invalidate_game_caches(&gid, &[]);
                if let Some((tpath, raw)) = tile_px {
                    COVER_CACHE.with(|cache| {
                        cache
                            .borrow_mut()
                            .insert(tpath, (raw_to_slint_image(raw), true));
                    });
                }
                if !matches!(window.get_mode(), 2 | 5) {
                    publish(&window, &state_clone);
                }
            });
        }
    });
}

fn save_visuals(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let extracted = {
        let mut app = state.lock().expect("library");
        let Some(session) = app.visuals.take() else {
            return;
        };
        let Some(gid) = session.target_game_id else {
            return;
        };
        Some((gid, session.decisions, session.settled_hd))
    };
    let Some((gid, decisions, settled_hd)) = extracted else {
        return;
    };
    let artwork = paths::artwork_dir();
    let (old_cover, new_cover, deferred) = {
        let mut app = state.lock().expect("library");
        let Some(game) = app.library.games.iter_mut().find(|g| g.id == gid) else {
            return;
        };
        let old_cover = game.cover.clone();
        let deferred = commit_slot_decisions(game, decisions, settled_hd, &artwork);
        let new_cover = game.cover.clone();
        let _ = save_library(&app.library_path, &app.library);
        (old_cover, new_cover, deferred)
    };
    invalidate_game_caches(&gid, &[&old_cover, &new_cover]);
    purge_visuals_ram(&window, state);
    window.set_draft_stage(false);
    window.set_mode(0);
    publish(&window, state);
    spawn_deferred_saves(ui.clone(), state.clone(), gid, deferred);
    spawn_wallpapers(ui.clone(), state.clone());
}

fn confirm_add(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let path = window.get_new_path().to_string();
    if path.is_empty() {
        window.set_notice(NOTICE_NEED_FILE);
        return;
    }
    let title = window.get_new_title().to_string();
    let mut game = {
        let app = state.lock().expect("library");
        import::new_game(
            &title,
            std::path::Path::new(&path),
            &paths::new_prefix_root(),
            &app.library.ids(),
        )
    };
    if let Err(error) = std::fs::create_dir_all(&game.prefix) {
        eprintln!("{error}");
        window.set_notice(NOTICE_PREFIX);
        return;
    }

    let session_opt = state.lock().expect("library").visuals.take();
    let artwork = paths::artwork_dir();
    let deferred = if let Some(session) = session_opt {
        commit_slot_decisions(&mut game, session.decisions, session.settled_hd, &artwork)
    } else {
        Vec::new()
    };
    let new_id = game.id.clone();

    {
        let mut app = state.lock().expect("library");
        app.library.games.push(game);
        app.filter = LibraryFilter::All;
        app.selected = app.library.games.len().saturating_sub(1);
        let _ = save_library(&app.library_path, &app.library);
    }
    invalidate_game_caches(&new_id, &[]);
    purge_visuals_ram(&window, state);
    window.set_draft_stage(false);
    window.set_filter_index(0);
    window.set_mode(0);
    window.set_notice(0);
    publish(&window, state);
    spawn_deferred_saves(ui.clone(), state.clone(), new_id, deferred);
    spawn_wallpapers(ui.clone(), state.clone());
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
    if game.kind == GameKind::Steam {
        return;
    }
    if !state.lock().expect("library").tools.umu.is_file() {
        window.set_notice(NOTICE_UMU);
        return;
    }
    let Ok(Some(proton)) = resolved_proton(&game) else {
        window.set_notice(NOTICE_PROTON);
        return;
    };
    let plan = plan_tool(&game, &proton, &state.lock().expect("library").tools, tool);
    match spawn(&plan) {
        Ok(mut child) => {
            window.set_notice(0);
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(_) => window.set_notice(NOTICE_START),
    }
}

fn string_model(values: &[String]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        values.iter().map(|value| SharedString::from(value.as_str())).collect::<Vec<_>>(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, PhysicalSize};

    static MOCK_MS: AtomicU64 = AtomicU64::new(0);

    thread_local! {
        static TEST_WIN: RefCell<Option<std::rc::Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
    }

    struct TestPlatform;

    impl slint::platform::Platform for TestPlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<std::rc::Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            let win = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
            win.set_size(PhysicalSize::new(1360, 800));
            TEST_WIN.with(|slot| *slot.borrow_mut() = Some(win.clone()));
            Ok(win)
        }

        fn duration_since_start(&self) -> Duration {
            Duration::from_millis(MOCK_MS.load(Ordering::Relaxed))
        }
    }

    fn advance_ms(ms: u64) {
        MOCK_MS.fetch_add(ms, Ordering::Relaxed);
        slint::platform::update_timers_and_animations();
    }

    fn sample_card(idx: usize) -> GameCard {
        let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
        let color = if idx == 0 {
            slint::Rgb8Pixel::new(200, 30, 30)
        } else if idx == 3 {
            slint::Rgb8Pixel::new(30, 60, 210)
        } else {
            slint::Rgb8Pixel::new(30, 50, 90)
        };
        for px in buf.make_mut_slice() {
            *px = color;
        }
        GameCard {
            id: format!("game-{idx}").into(),
            title: format!("Sample {idx}").into(),
            initial: "S".into(),
            cover: slint::Image::from_rgb8(buf),
            has_cover: true,
            locked: false,
        }
    }

    #[test]
    fn sticky_tile_rail_scrolls_clamps_and_resets_cleanly() {
        let _ = slint::platform::set_platform(Box::new(TestPlatform));
        let ui = MainWindow::new().expect("window");
        ui.window().set_size(PhysicalSize::new(1360, 800));

        let cards: Vec<GameCard> = (0..18).map(sample_card).collect();
        ui.set_cards(ModelRc::new(VecModel::from(cards)));
        ui.set_selected(0);

        let selected_seen = std::rc::Rc::new(std::cell::Cell::new(0i32));
        let seen_clone = selected_seen.clone();
        let ui_weak = ui.as_weak();
        ui.on_select(move |idx| {
            seen_clone.set(idx);
            if let Some(w) = ui_weak.upgrade() {
                w.set_selected(idx);
            }
        });

        // 1. Outside the tile row (hero area & `+` button): wheel does nothing.
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(500.0, 460.0),
            delta_x: 0.0,
            delta_y: -60.0,
        });
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(60.0, 120.0),
            delta_x: 0.0,
            delta_y: -60.0,
        });
        assert_eq!(ui.get_scroll_target(), 0.0);

        // 2. Vertical wheel on the rail advances scroll-target without changing `selected`.
        let rail_pos = LogicalPosition::new(520.0, 120.0);
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: 0.0,
            delta_y: -60.0,
        });
        assert_eq!(ui.get_scroll_target(), -180.0);
        assert_eq!(ui.get_selected(), 0);

        // 3. Horizontal touchpad delta also scrolls along dominant axis.
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: -25.0,
            delta_y: 0.0,
        });
        assert_eq!(ui.get_scroll_target(), -220.0);

        // 4. Disabled while a modal is open (`mode != 0`).
        ui.set_mode(1);
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: 0.0,
            delta_y: -60.0,
        });
        assert_eq!(ui.get_scroll_target(), -220.0);
        ui.set_mode(0);

        // 5. Clamping at right end (`min-scroll`) and at `0` when `selected == 0`.
        for _ in 0..30 {
            ui.window().dispatch_event(WindowEvent::PointerScrolled {
                position: rail_pos,
                delta_x: 0.0,
                delta_y: -60.0,
            });
        }
        // 17 neighbor tiles -> right_extent = 16 * 136 + 120 = 2296, rail_span = 1360 - 336 - 32 = 992 -> min = -1304
        assert_eq!(ui.get_scroll_target(), -1304.0);

        for _ in 0..30 {
            ui.window().dispatch_event(WindowEvent::PointerScrolled {
                position: rail_pos,
                delta_x: 0.0,
                delta_y: 60.0,
            });
        }
        assert_eq!(ui.get_scroll_target(), 0.0);

        // 6. When `selected = 4`, scrolling up reaches earlier tiles up to `4 * 136 = +544`.
        ui.set_selected(4);
        advance_ms(400);
        for _ in 0..10 {
            ui.window().dispatch_event(WindowEvent::PointerScrolled {
                position: rail_pos,
                delta_x: 0.0,
                delta_y: 60.0,
            });
        }
        assert_eq!(ui.get_scroll_target(), 544.0);
        advance_ms(200);

        // 7. Clicking the leftmost scrolled-in neighbor (`index = 0`, now at `x = 336..456`)
        // selects it and resets `scroll-target` to 0.
        let click_pos = LogicalPosition::new(380.0, 120.0);
        ui.window().dispatch_event(WindowEvent::PointerMoved { position: click_pos });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: click_pos,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: click_pos,
            button: PointerEventButton::Left,
        });
        assert_eq!(ui.get_scroll_target(), 0.0);
        assert_eq!(selected_seen.get(), 0);
        assert_eq!(ui.get_selected(), 0);

        // 8. Hovering a rail tile (`index = 2`, rest top y = 68) zooms it outward by 5px
        // (top y = 63) and paints the bright highlight border on top of its opaque cover.
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(700.0, 500.0),
        });
        advance_ms(400);
        let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
        let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let rest_px = fb[64 * 1360 + 532];
        assert!(rest_px.r < 30 && rest_px.g < 30 && rest_px.b < 30, "expected dark bg at rest, got {rest_px:?}");

        // Verify `CardFace` rounded corners (`radius: 14px`) actually clip the cover at `(x+1, y+1)`!
        let active_corner = fb[75 * 1360 + 175];
        let active_center = fb[144 * 1360 + 244];
        assert!(
            active_corner.r < 80 && active_center.r > 180,
            "active tile corner must be rounded/clipped, got corner={active_corner:?} center={active_center:?}"
        );
        let rail_corner = fb[69 * 1360 + 337];
        let rail_center = fb[128 * 1360 + 396];
        assert!(
            rail_corner.b < 45 && rail_center.b > 75,
            "rail tile corner must be rounded/clipped, got corner={rail_corner:?} center={rail_center:?}"
        );

        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(532.0, 120.0),
        });
        advance_ms(200);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let hover_px = fb[64 * 1360 + 532];
        assert!(
            hover_px.r > 180 && hover_px.g > 175 && hover_px.b > 165,
            "expected bright zoomed highlight border above opaque cover, got {hover_px:?}"
        );

        // 9. Changing `selected` triggers a 220ms crossfade over the previous cover (no dark flash)
        // while keeping the outer white ring solid, and can be interrupted mid-flight.
        assert!((ui.get_active_fade() - 1.0).abs() < 0.001);
        ui.set_selected(3);
        advance_ms(0);
        assert!(ui.get_active_fade() < 0.01, "fade must start at 0, got {}", ui.get_active_fade());
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let start_active = fb[144 * 1360 + 244];
        advance_ms(20);
        let mid = ui.get_active_fade();
        assert!(mid > 0.1 && mid < 0.85, "expected mid-fade at 20ms, got {mid}");
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let center_active = fb[144 * 1360 + 244];
        assert!(
            start_active.r > 180 && center_active.r > 40 && center_active.b > 60,
            "expected red underlay at t=0 ({start_active:?}) and blend at t=20ms ({center_active:?}, mid={mid})"
        );

        // Interrupt mid-flight at 80ms -> immediately restarts cleanly from 0.0.
        ui.set_selected(5);
        advance_ms(0);
        assert!(
            ui.get_active_fade() < 0.01,
            "interrupt must restart fade at 0, got {}",
            ui.get_active_fade()
        );
        advance_ms(240);
        assert!((ui.get_active_fade() - 1.0).abs() < 0.001);

        // 10. Hero background artwork also crossfades smoothly (`280ms`) without dark dip.
        let mut h1 = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
        for px in h1.make_mut_slice() {
            *px = slint::Rgb8Pixel::new(20, 170, 40);
        }
        let mut h2 = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
        for px in h2.make_mut_slice() {
            *px = slint::Rgb8Pixel::new(160, 25, 180);
        }
        ui.set_current_hero(slint::Image::from_rgb8(h1));
        ui.set_current_has_hero(true);
        advance_ms(0);
        ui.invoke_transition_hero(slint::Image::from_rgb8(h2), true);
        assert!(ui.get_hero_fade() < 0.01);
        advance_ms(25);
        let h_mid = ui.get_hero_fade();
        assert!(h_mid > 0.1 && h_mid < 0.85, "expected hero mid-fade, got {h_mid}");
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let bg_px = fb[420 * 1360 + 900];
        assert!(
            bg_px.g > 40 && bg_px.r > 40 && bg_px.b > 50,
            "expected smooth hero crossfade blend, got {bg_px:?}"
        );
        advance_ms(300);
        assert!((ui.get_hero_fade() - 1.0).abs() < 0.001);

        // 11. Top-left gear button (`x = 32..64, y = 14..46`) opens Global Settings (`mode == 4`).
        let ui_weak_settings = ui.as_weak();
        ui.on_request_settings(move || {
            if let Some(w) = ui_weak_settings.upgrade() {
                w.set_mode(4);
            }
        });
        let gear_pos = LogicalPosition::new(48.0, 30.0);
        ui.window().dispatch_event(WindowEvent::PointerMoved { position: gear_pos });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: gear_pos,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: gear_pos,
            button: PointerEventButton::Left,
        });
        assert_eq!(ui.get_mode(), 4);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        ui.set_mode(0);

        // 12. Right-side Visuals panel (`mode == 5`) and Add-Game draft stage (`mode == 2`)
        // keep the left stage unveiled, render source-badged thumbnails, and purge RAM on close.
        let mut tbuf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(96, 96);
        for px in tbuf.make_mut_slice() {
            *px = slint::Rgb8Pixel::new(40, 120, 220);
        }
        ui.set_art_items(ModelRc::new(VecModel::from(vec![
            ArtItem {
                key: "steam:0".into(),
                badge: "Steam".into(),
                detail: "256×256".into(),
                source_code: 1,
                thumb: slint::Image::from_rgb8(tbuf.clone()),
                has_thumb: true,
            },
            ArtItem {
                key: "sgdb:1".into(),
                badge: "SteamGridDB".into(),
                detail: "512×512".into(),
                source_code: 3,
                thumb: slint::Image::from_rgb8(tbuf),
                has_thumb: true,
            },
        ])));
        ui.set_art_picked_key("steam:0".into());
        ui.set_mode(5);
        advance_ms(50);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        // Left stage hero at x = 400, y = 420 remains completely unveiled (bright magenta hero `h2`)!
        let left_stage_px = fb[420 * 1360 + 400];
        assert!(
            left_stage_px.r > 130 && left_stage_px.b > 150,
            "left stage must stay unveiled during side-panel preview, got {left_stage_px:?}"
        );

        // Draft stage mode (`mode == 2`) renders nicely and clears cleanly.
        ui.set_draft_card(GameCard {
            id: "__draft__".into(),
            title: "Draft".into(),
            initial: "D".into(),
            cover: slint::Image::default(),
            has_cover: false,
            locked: false,
        });
        ui.set_draft_stage(true);
        ui.set_mode(2);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        ui.set_draft_stage(false);
        ui.set_art_items(ModelRc::new(VecModel::from(Vec::<ArtItem>::new())));
        ui.set_mode(0);
        assert_eq!(ui.get_art_items().row_count(), 0);

        // 13. Keyboard shortcut `V` opens Visuals (`mode == 5`), typing inside the search
        // `LineEdit` works normally, `Escape` closes the panel even while `LineEdit` is focused,
        // and `keys` regains focus immediately when `mode` returns to `0`.
        let ui_weak_vis = ui.as_weak();
        ui.on_request_visuals(move || {
            if let Some(w) = ui_weak_vis.upgrade() {
                w.set_mode(5);
            }
        });
        let ui_weak_close = ui.as_weak();
        ui.on_close_panel(move || {
            if let Some(w) = ui_weak_close.upgrade() {
                w.set_mode(0);
            }
        });
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: "v".into() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: "v".into() });
        assert_eq!(ui.get_mode(), 5);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });

        // Focus the `Rechercher des visuels` LineEdit inside `side-panel` (`x = 1360 - 472 + 100, y = 98`).
        let search_pos = LogicalPosition::new(988.0, 98.0);
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: search_pos });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: search_pos,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: search_pos,
            button: PointerEventButton::Left,
        });
        ui.set_art_query("".into());
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: "h".into() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: "h".into() });
        assert_eq!(ui.get_art_query().as_str(), "h");

        // Pressing Escape while LineEdit has focus must still close the panel (`mode == 0`)
        // and restore `keys.focus()` so pressing `v` again re-opens `mode == 5`.
        let esc: SharedString = slint::platform::Key::Escape.into();
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: esc });
        assert_eq!(ui.get_mode(), 0);

        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: "v".into() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: "v".into() });
        assert_eq!(ui.get_mode(), 5);
        ui.set_mode(0);

        // 14. Rail overflow arrows (`‹` / `›`), 32px right-margin clip, and edge-tile softening.
        ui.set_selected(3);
        advance_ms(400);
        // At rest (`scroll = 0`), `‹` stays hidden even when `selected > 0`, while `›` is shown.
        assert!(!ui.get_show_rail_left());
        assert!(ui.get_show_rail_right());

        ui.set_selected(0);
        advance_ms(400);
        assert!(!ui.get_show_rail_left());
        assert!(ui.get_show_rail_right());
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        // Beyond the 32px right margin (`x = 1344 >= 1328`), no tile is drawn over the hero (`[160, 25, 180]`).
        let right_margin_px = fb[128 * 1360 + 1344];
        assert!(
            right_margin_px.r > 130 && right_margin_px.b > 150,
            "tiles must stop cleanly at width - 32px, got {right_margin_px:?}"
        );
        // Full 7th rail tile (`x = 1200, y = 165`, below the 128px top vignette and 40x40 arrow)
        // is 100% opaque (`r ~ 30`), whereas the clipped 8th tile (`x = 1305, y = 165`) blends
        // smoothly with the magenta hero (`r > 55`).
        let full_tile_px = fb[165 * 1360 + 1200];
        let soft_edge_px = fb[165 * 1360 + 1305];
        assert!(
            full_tile_px.r < 40 && soft_edge_px.r > 48,
            "expected full tile opaque and partial edge tile softened, got full={full_tile_px:?} soft={soft_edge_px:?}"
        );

        // Cutout RGBA icons (transparent surround) MUST keep their opaque `#19191b` card backing
        // rather than letting the bright magenta hero bleed through the tile!
        let mut cutout_cards: Vec<GameCard> = (0..4).map(sample_card).collect();
        let mut cutout_rgba = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(32, 32);
        for (i, px) in cutout_rgba.make_mut_slice().iter_mut().enumerate() {
            let x = (i % 32) as i32;
            let y = (i / 32) as i32;
            *px = if (10..22).contains(&x) && (10..22).contains(&y) {
                slint::Rgba8Pixel::new(40, 130, 240, 255)
            } else {
                slint::Rgba8Pixel::new(0, 0, 0, 0)
            };
        }
        cutout_cards[1].cover = slint::Image::from_rgba8(cutout_rgba);
        ui.set_cards(ModelRc::new(VecModel::from(cutout_cards)));
        ui.set_selected(0);
        advance_ms(300);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        // First rail tile (`x = 336..456, y = 68..188`), inside its transparent cutout margin at `(352, 165)`:
        // must be dark `#19191b` (`~25, 25, 27`), NOT magenta hero (`160, 25, 180`).
        let cutout_bg_px = fb[165 * 1360 + 352];
        assert!(
            cutout_bg_px.r < 35 && cutout_bg_px.g < 35 && cutout_bg_px.b < 40,
            "cutout icon tile must keep dark #19191b card background, got {cutout_bg_px:?}"
        );

        // Restore 18 cards for arrow click & clamping checks.
        let restored_cards: Vec<GameCard> = (0..18).map(sample_card).collect();
        ui.set_cards(ModelRc::new(VecModel::from(restored_cards)));
        ui.set_selected(0);
        advance_ms(300);

        // Clicking `›` (`x = 1308, y = 128`) scrolls right by 3 tiles (`-408px`) without changing `selected`,
        // and reveals `‹`.
        let right_arrow = LogicalPosition::new(1308.0, 128.0);
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: right_arrow });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: right_arrow,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: right_arrow,
            button: PointerEventButton::Left,
        });
        assert_eq!(ui.get_scroll_target(), -408.0);
        assert_eq!(ui.get_selected(), 0);
        assert!(ui.get_show_rail_left());
        assert!(ui.get_show_rail_right());
        advance_ms(400);

        // Clicking `‹` (`x = 360, y = 128`) returns to `0px` and hides `‹` again.
        let left_arrow = LogicalPosition::new(360.0, 128.0);
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: left_arrow });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: left_arrow,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: left_arrow,
            button: PointerEventButton::Left,
        });
        assert_eq!(ui.get_scroll_target(), 0.0);
        assert!(!ui.get_show_rail_left());

        // Clicking `›` to the right end (`-1304px`) hides `›` once the last tile fits completely.
        for _ in 0..4 {
            ui.window()
                .dispatch_event(WindowEvent::PointerMoved { position: right_arrow });
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: right_arrow,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: right_arrow,
                button: PointerEventButton::Left,
            });
            advance_ms(220);
        }
        assert_eq!(ui.get_scroll_target(), -1304.0);
        assert!(ui.get_show_rail_left());
        assert!(!ui.get_show_rail_right());

        // When all tiles fit inside `rail-span` (e.g. 4 games), neither arrow is shown.
        let few_cards: Vec<GameCard> = (0..4).map(sample_card).collect();
        ui.set_cards(ModelRc::new(VecModel::from(few_cards)));
        advance_ms(250);
        assert!(!ui.get_show_rail_left());
        assert!(!ui.get_show_rail_right());
    }
}
