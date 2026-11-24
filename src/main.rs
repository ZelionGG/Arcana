use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use arcana::import::{self, load_or_import, save_library};
use arcana::launch::{
    is_umu_exe_running, kill_marked_processes, plan_game, plan_tool, spawn, steam_game_is_showing,
    stop_process_group, PrefixTool, ToolPaths,
};
use arcana::model::{
    category_names, format_last_played, format_session, format_total, game_monogram, row_games,
    AppSettings, ArtMode, Game, GameKind, LibraryFilter,
};
use arcana::paths::{self, which};
use arcana::proton::{compatibility_dirs, list_proton_names, resolve_proton, system_proton};
use arcana::wallpaper::{
    blur_hero_rgb, candidate_from_local_file, discover_art_catalog, extract_icon_accent,
    load_candidate_thumb, load_cover_thumb_rgba_scaled, load_hero_rgb_for_viewport,
    load_inlaid_shot_rgba_scaled, load_trimmed_logo_rgba_scaled, prepare_candidate_art,
    save_prepared_art, scale_hero_raw_for_viewport, scale_logo_raw, square_cover_thumb,
    ArtCandidate, ArtSlot, ArtSource, CurrentArtPaths, IconAccent, PreparedArt, RawPixels,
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

const MODE_LAUNCHING: i32 = 6;
const STOP_CONFIRM_WINDOW: Duration = Duration::from_secs(3);

const DETAIL_CACHE_LIMIT: usize = 12;

#[derive(Clone)]
enum SendPixelBuf {
    Rgb(slint::SharedPixelBuffer<slint::Rgb8Pixel>),
    Rgba(slint::SharedPixelBuffer<slint::Rgba8Pixel>),
}

impl SendPixelBuf {
    fn from_raw(raw: RawPixels) -> Self {
        if raw.rgba {
            Self::Rgba(
                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                    &raw.bytes, raw.width, raw.height,
                ),
            )
        } else {
            Self::Rgb(
                slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(
                    &raw.bytes, raw.width, raw.height,
                ),
            )
        }
    }

    fn into_image(self) -> slint::Image {
        match self {
            Self::Rgb(buf) => slint::Image::from_rgb8(buf),
            Self::Rgba(buf) => slint::Image::from_rgba8(buf),
        }
    }
}

fn cover_edge_for_scale(scale: f32) -> u32 {
    ((140.0 * scale.clamp(1.0, 2.5)).round() as u32).clamp(140, 350)
}

fn logo_bounds_for_scale(scale: f32) -> (u32, u32) {
    let s = scale.clamp(1.0, 2.5);
    (
        ((484.0 * s).round() as u32).clamp(484, 1210),
        ((194.0 * s).round() as u32).clamp(194, 485),
    )
}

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
    bucket: (u32, u32),
    hero: slint::Image,
    blurred_hero: slint::Image,
    has_hero: bool,
    logo: slint::Image,
    has_logo: bool,
    shots: Vec<slint::Image>,
}

struct DecodedDetail {
    fp: AssetFingerprint,
    bucket: (u32, u32),
    hero: Option<SendPixelBuf>,
    blurred_hero: Option<SendPixelBuf>,
    logo: Option<SendPixelBuf>,
    shots: Vec<SendPixelBuf>,
}

#[derive(Default)]
struct DetailQueue {
    primary: Option<(u64, AssetFingerprint, bool)>,
    prefetch: Vec<AssetFingerprint>,
}

fn quantize_viewport(phys_w: u32, phys_h: u32, scale: f32) -> (u32, u32, u32) {
    let s = scale.clamp(1.0, 2.5);
    let pct = (s * 100.0).round() as u32;
    let raw_w = if phys_w >= 320 {
        phys_w
    } else {
        (1360.0 * s).round() as u32
    };
    let raw_h = if phys_h >= 240 {
        phys_h
    } else {
        (800.0 * s).round() as u32
    };
    let bw = raw_w.div_ceil(160).saturating_mul(160).clamp(1280, 3840);
    let bh = raw_h.div_ceil(160).saturating_mul(160).clamp(800, 2160);
    (bw, bh, pct.max(100))
}

fn window_viewport_bucket(ui: &MainWindow) -> (u32, u32, u32) {
    let sz = ui.window().size();
    quantize_viewport(sz.width, sz.height, ui.window().scale_factor())
}

struct DetailLoader {
    generation: AtomicU64,
    scale_pct: AtomicU32,
    bucket_w: AtomicU32,
    bucket_h: AtomicU32,
    queue: Mutex<DetailQueue>,
    cv: Condvar,
}

impl DetailLoader {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            generation: AtomicU64::new(0),
            scale_pct: AtomicU32::new(100),
            bucket_w: AtomicU32::new(1440),
            bucket_h: AtomicU32::new(800),
            queue: Mutex::new(DetailQueue::default()),
            cv: Condvar::new(),
        })
    }

    fn set_viewport(&self, bw: u32, bh: u32, pct: u32) -> (bool, bool) {
        let pct = pct.max(100);
        let old_pct = self.scale_pct.swap(pct, Ordering::Relaxed);
        let old_w = self.bucket_w.swap(bw, Ordering::Relaxed);
        let old_h = self.bucket_h.swap(bh, Ordering::Relaxed);
        (old_w != bw || old_h != bh, old_pct != pct)
    }

    fn viewport(&self) -> (u32, u32, f32) {
        let bw = self.bucket_w.load(Ordering::Relaxed).clamp(1280, 3840);
        let bh = self.bucket_h.load(Ordering::Relaxed).clamp(800, 2160);
        let scale = (self.scale_pct.load(Ordering::Relaxed).max(100) as f32) / 100.0;
        (bw, bh, scale)
    }

    fn scale(&self) -> f32 {
        (self.scale_pct.load(Ordering::Relaxed).max(100) as f32) / 100.0
    }

    fn bucket(&self) -> (u32, u32) {
        (
            self.bucket_w.load(Ordering::Relaxed).clamp(1280, 3840),
            self.bucket_h.load(Ordering::Relaxed).clamp(800, 2160),
        )
    }

    fn set_tasks(
        &self,
        primary: Option<(AssetFingerprint, bool)>,
        prefetch: Vec<AssetFingerprint>,
    ) {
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

struct LiveSession {
    started: Instant,
    pgid: Option<i32>,
    pre_pgid: Option<i32>,
    prev_last_played: String,
    cancelled: bool,
}

#[derive(Clone)]
struct LaunchOverlay {
    id: String,
    is_steam: bool,
    shown_at: Instant,
    prefix: String,
    exe_path: String,
}

struct AppState {
    library_path: PathBuf,
    settings_path: PathBuf,
    settings: AppSettings,
    attempted_auto: HashSet<(String, String, bool)>,
    library: arcana::model::Library,
    filter: LibraryFilter,
    search: String,
    categories: Vec<String>,
    selected: usize,
    visible_ids: Vec<String>,
    live: HashMap<String, LiveSession>,
    launching: Option<LaunchOverlay>,
    confirm_stop_for: Option<(String, Instant)>,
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
    if secs == 0 {
        String::new()
    } else {
        secs.to_string()
    }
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
    let (init_bw, init_bh, init_pct) = window_viewport_bucket(&ui);
    loader.set_viewport(init_bw, init_bh, init_pct);
    ui.set_protons(string_model(&protons));
    ui.set_current_clock(local_clock().into());
    spawn_detail_loader(ui.as_weak(), state.clone(), loader.clone());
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
        state.confirm_stop_for = None;
        let selected = state.selected as i32;
        drop(state);
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_confirm_stop(false);
            ui.set_selected(selected);
            sync_selection(&ui, &ui_state, true);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_filter(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            apply_filter(&ui, &ui_state, index);
        }
    });

    let ui_weak = ui.as_weak();
    ui.on_shelf_bumped(move || {
        if let Some(ui) = ui_weak.upgrade() {
            if ui.get_row_slide() {
                schedule_row_rest(&ui);
            }
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_search_edited(move |text| {
        if let Some(ui) = ui_weak.upgrade() {
            apply_search(&ui, &ui_state, &text);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_close_search(move || {
        if let Some(ui) = ui_weak.upgrade() {
            close_search(&ui, &ui_state);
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
        let (vw, vh) = ui_weak
            .upgrade()
            .map(|ui| {
                let (bw, bh, _) = window_viewport_bucket(&ui);
                (bw, bh)
            })
            .unwrap_or((1920, 1080));
        let preview = load_hero_rgb_for_viewport(&path, vw, vh)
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
    ui.on_cancel_launch(move || cancel_launch(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_cancel_confirm_stop(move || {
        ui_state.lock().expect("library").confirm_stop_for = None;
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_confirm_stop(false);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_options(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_options(&ui, &ui_state);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_toggle_favorite(move || {
        if let Some(ui) = ui_weak.upgrade() {
            toggle_favorite(&ui, &ui_state);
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

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    let resize_loader = loader;
    ui.on_viewport_resized(move || {
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        let (bw, bh, pct) = window_viewport_bucket(&ui);
        let (bucket_changed, scale_changed) = resize_loader.set_viewport(bw, bh, pct);
        if !bucket_changed && !scale_changed {
            return;
        }
        DETAIL_LRU.with(|lru| {
            lru.borrow_mut().retain(|item| item.bucket == (bw, bh));
        });
        if scale_changed {
            COVER_CACHE.with(|cache| cache.borrow_mut().clear());
            if !matches!(ui.get_mode(), 2 | 5) {
                publish(&ui, &ui_state);
                return;
            }
        }
        if !matches!(ui.get_mode(), 2 | 5) {
            sync_selection(&ui, &ui_state, true);
        }
    });

    let timer_state = state.clone();
    let timer_ui = ui.as_weak();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(1),
        move || {
            if let Some(ui) = timer_ui.upgrade() {
                sync_tick(&ui, &mut timer_state.lock().expect("library"));
            }
        },
    );

    spawn_gamepad(ui.as_weak(), state.clone());
    spawn_wallpapers(ui.as_weak(), state.clone());
    ui.run().map_err(|error| error.to_string())?;
    drop(timer);
    Ok(())
}

fn spawn_wallpapers(ui: slint::Weak<MainWindow>, state: Arc<Mutex<AppState>>) {
    let (pending, lang, settings, scale) = {
        let app = state.lock().expect("library");
        let settings = app.settings.clone();
        let scale = app.loader.scale();
        let key_sig = settings.steamgriddb_api_key.trim().to_string();
        let jobs = arcana::wallpaper::jobs(&app.library)
            .into_iter()
            .filter_map(|mut job| {
                if app.attempted_auto.contains(&(
                    job.id.clone(),
                    key_sig.clone(),
                    settings.steamgriddb_nsfw,
                )) {
                    job.need_tile = false;
                    job.need_banner = false;
                    job.need_logo = false;
                }
                (job.need_tile
                    || job.need_banner
                    || job.need_logo
                    || job.need_meta
                    || job.need_shots)
                    .then_some(job)
            })
            .collect::<Vec<_>>();
        (jobs, app.lang, settings, scale)
    };
    if pending.is_empty() {
        return;
    }
    let artwork = paths::artwork_dir();
    let steam_cache = paths::steam_library_cache_dir();
    let target_edge = cover_edge_for_scale(scale);
    std::thread::spawn(move || {
        let cache_opt = steam_cache.is_dir().then_some(steam_cache.as_path());
        let key_sig = settings.steamgriddb_api_key.trim().to_string();
        for job in pending {
            let id = job.id.clone();
            let had_art_req = job.need_tile || job.need_banner || job.need_logo;
            let fetched =
                arcana::wallpaper::fetch_metadata(&job, &artwork, cache_opt, lang, &settings);
            let decoded_tile = fetched
                .tile
                .as_ref()
                .and_then(|p| p.to_str())
                .and_then(|s| {
                    load_cover_thumb_rgba_scaled(s, target_edge).map(|px| {
                        let acc = extract_icon_accent(&px);
                        (s.to_string(), SendPixelBuf::from_raw(px), acc)
                    })
                });
            let (did_change, refresh_selected) = {
                let mut app = state.lock().expect("library");
                if had_art_req {
                    app.attempted_auto.insert((
                        id.clone(),
                        key_sig.clone(),
                        settings.steamgriddb_nsfw,
                    ));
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
                if let Some((tile_path, send_buf, acc)) = decoded_tile {
                    COVER_CACHE.with(|cache| {
                        cache
                            .borrow_mut()
                            .insert(tile_path, (send_buf.into_image(), true, acc));
                    });
                    if !previewing {
                        let scale = window.window().scale_factor();
                        let row_target = {
                            let app = state.lock().expect("library");
                            app.visible_ids
                                .iter()
                                .position(|vid| vid == &id)
                                .and_then(|row| {
                                    let running = app.live.contains_key(&id);
                                    app.library
                                        .games
                                        .iter()
                                        .find(|g| g.id == id)
                                        .cloned()
                                        .map(|fresh| (row, row == app.selected, fresh, running))
                                })
                        };
                        if let Some((row, row_is_sel, fresh_game, running)) = row_target {
                            let cards_model = window.get_cards();
                            if row < cards_model.row_count() {
                                cards_model
                                    .set_row_data(row, card_from(&fresh_game, running, scale));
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
                        gilrs::Button::North => Some(PadAction::Favorite),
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
                            Some(if value < 0.0 {
                                PadAction::Left
                            } else {
                                PadAction::Right
                            })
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
    Favorite,
    Fullscreen,
    FilterPrev,
    FilterNext,
}

fn apply_pad(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>, action: PadAction) {
    let Some(ui) = ui.upgrade() else {
        return;
    };
    if !ui.get_window_focused() {
        return;
    }
    match action {
        PadAction::Fullscreen => {
            let mut app = state.lock().expect("library");
            app.fullscreen = !app.fullscreen;
            let enabled = app.fullscreen;
            drop(app);
            ui.window().set_fullscreen(enabled);
        }
        PadAction::Back => match ui.get_mode() {
            MODE_LAUNCHING => ui.invoke_cancel_launch(),
            0 => {
                if ui.get_confirm_stop() {
                    ui.invoke_cancel_confirm_stop();
                }
            }
            _ => ui.invoke_close_panel(),
        },
        PadAction::Left if ui.get_mode() == 0 => ui.invoke_select(ui.get_selected() - 1),
        PadAction::Right if ui.get_mode() == 0 => ui.invoke_select(ui.get_selected() + 1),
        PadAction::Left | PadAction::Right => {}
        PadAction::Confirm => match ui.get_mode() {
            1 => ui.invoke_save_options(),
            2 => ui.invoke_confirm_add(),
            3 => ui.invoke_close_panel(),
            4 => ui.invoke_save_settings(),
            5 => ui.invoke_save_visuals(),
            MODE_LAUNCHING => {}
            _ => ui.invoke_play(),
        },
        PadAction::Options => {
            if ui.get_mode() == 0 {
                ui.invoke_request_options();
            }
        }
        PadAction::Favorite => toggle_favorite(&ui, state),
        PadAction::FilterPrev => shift_filter(&ui, state, -1),
        PadAction::FilterNext => shift_filter(&ui, state, 1),
    }
}

fn shift_filter(ui: &MainWindow, state: &Arc<Mutex<AppState>>, delta: i32) {
    if ui.get_mode() != 0 {
        return;
    }
    let count = 5 + state.lock().expect("library").categories.len() as i32;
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
        1 => LibraryFilter::Favorites,
        2 => LibraryFilter::RecentlyPlayed,
        3 => LibraryFilter::Hidden,
        4 => LibraryFilter::Uncategorized,
        n if n >= 5 => categories
            .get((n - 5) as usize)
            .cloned()
            .map(LibraryFilter::Category)
            .unwrap_or(LibraryFilter::All),
        _ => LibraryFilter::All,
    }
}

fn apply_search(ui: &MainWindow, state: &Arc<Mutex<AppState>>, text: &str) {
    state.lock().expect("library").search = text.to_string();
    publish_gap(ui, state, SelectGap::First);
}

fn apply_filter(ui: &MainWindow, state: &Arc<Mutex<AppState>>, index: i32) {
    let categories = state.lock().expect("library").categories.clone();
    {
        let mut app = state.lock().expect("library");
        app.filter = filter_from_index(index, &categories);
        app.search.clear();
        app.confirm_stop_for = None;
    }
    ui.set_confirm_stop(false);
    ui.set_search_open(false);
    ui.set_search_text(SharedString::new());
    ui.set_search_active(false);
    ui.set_filter_index(index);
    publish_gap(ui, state, SelectGap::First);
}

fn close_search(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    ui.set_search_open(false);
    ui.set_search_text(SharedString::new());
    apply_search(ui, state, "");
}

#[derive(Clone, Copy)]
enum SelectGap {
    /// The selected game is gone because the query or the chip changed.
    First,
    /// The selected game itself left the row. Keep the index so the next game
    /// takes the hole, or the previous one when it was last.
    Neighbor,
}

fn publish(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    publish_gap(ui, state, SelectGap::Neighbor);
}

thread_local! {
    static SHELF_MODEL: RefCell<Option<Rc<VecModel<ShelfTile>>>> = const { RefCell::new(None) };
    static SHELF_GEN: Cell<u32> = const { Cell::new(0) };
}

fn shelf_rel(index: i32, selected: i32, rail_shift: f32, stride: f32) -> f32 {
    let slot = if index < selected { index } else { index - 1 };
    slot as f32 * stride + rail_shift
}

fn was_on_shelf(index: i32, selected: i32, scroll: f32) -> bool {
    index != selected && (index > selected || scroll > 0.5)
}

fn cards_by_id(model: &ModelRc<GameCard>) -> HashMap<String, GameCard> {
    let mut map = HashMap::new();
    for row in 0..model.row_count() {
        if let Some(card) = model.row_data(row) {
            map.insert(card.id.to_string(), card);
        }
    }
    map
}

fn shelf_tile(
    card: GameCard,
    logical: i32,
    origin_x: f32,
    fresh: bool,
    was_shown: bool,
) -> ShelfTile {
    ShelfTile {
        card,
        leaving: false,
        logical,
        origin_x,
        fresh,
        was_shown,
    }
}

fn install_shelf(
    ui: &MainWindow,
    old_ids: &[String],
    old_selected: i32,
    old_faces: &HashMap<String, GameCard>,
    new_cards: &[GameCard],
    new_selected: i32,
    shift: f32,
    stride: f32,
) {
    let scroll = shift + old_selected as f32 * stride;
    let new_shift = -new_selected as f32 * stride;
    let new_pos: HashMap<String, usize> = new_cards
        .iter()
        .enumerate()
        .map(|(index, card)| (card.id.to_string(), index))
        .collect();
    let mut seen = HashSet::new();
    let mut tiles = Vec::new();
    for (old_i, id) in old_ids.iter().enumerate() {
        let old_i = old_i as i32;
        if let Some(&ni) = new_pos.get(id) {
            seen.insert(id.clone());
            let was_hero = old_i == old_selected;
            let origin = if was_hero {
                shelf_rel(ni as i32, new_selected, new_shift, stride)
            } else {
                shelf_rel(old_i, old_selected, shift, stride)
            };
            tiles.push(shelf_tile(
                new_cards[ni].clone(),
                ni as i32,
                origin,
                was_hero && ni as i32 != new_selected,
                was_on_shelf(old_i, old_selected, scroll),
            ));
        } else if old_i != old_selected {
            let Some(card) = old_faces.get(id).cloned() else {
                continue;
            };
            let mut tile = shelf_tile(
                card,
                -1,
                shelf_rel(old_i, old_selected, shift, stride),
                false,
                was_on_shelf(old_i, old_selected, scroll),
            );
            tile.leaving = true;
            tiles.push(tile);
        }
    }
    for (ni, card) in new_cards.iter().enumerate() {
        let id = card.id.to_string();
        if seen.contains(&id) {
            continue;
        }
        tiles.push(shelf_tile(
            card.clone(),
            ni as i32,
            shelf_rel(ni as i32, new_selected, new_shift, stride),
            true,
            false,
        ));
    }
    let model = Rc::new(VecModel::from(tiles));
    SHELF_MODEL.with(|slot| *slot.borrow_mut() = Some(model.clone()));
    ui.set_shelf(ModelRc::new(model));
}

fn retarget_shelf(new_cards: &[GameCard], new_selected: i32, stride: f32) {
    let Some(model) = SHELF_MODEL.with(|slot| slot.borrow().clone()) else {
        return;
    };
    let new_shift = -new_selected as f32 * stride;
    let new_pos: HashMap<String, usize> = new_cards
        .iter()
        .enumerate()
        .map(|(index, card)| (card.id.to_string(), index))
        .collect();
    let mut seen = HashSet::new();
    for row in 0..model.row_count() {
        let Some(mut tile) = model.row_data(row) else {
            continue;
        };
        let id = tile.card.id.to_string();
        if let Some(&ni) = new_pos.get(&id) {
            seen.insert(id);
            tile.card = new_cards[ni].clone();
            tile.leaving = false;
            tile.logical = ni as i32;
            tile.fresh = false;
            model.set_row_data(row, tile);
        } else if !tile.leaving {
            tile.leaving = true;
            tile.logical = -1;
            model.set_row_data(row, tile);
        }
    }
    for (ni, card) in new_cards.iter().enumerate() {
        let id = card.id.to_string();
        if seen.contains(&id) {
            continue;
        }
        model.push(shelf_tile(
            card.clone(),
            ni as i32,
            shelf_rel(ni as i32, new_selected, new_shift, stride),
            true,
            false,
        ));
    }
}

fn refresh_shelf_faces(cards: &[GameCard]) {
    let Some(model) = SHELF_MODEL.with(|slot| slot.borrow().clone()) else {
        return;
    };
    let faces: HashMap<String, GameCard> = cards
        .iter()
        .map(|card| (card.id.to_string(), card.clone()))
        .collect();
    for row in 0..model.row_count() {
        let Some(mut tile) = model.row_data(row) else {
            continue;
        };
        if let Some(card) = faces.get(tile.card.id.as_str()) {
            tile.card = card.clone();
            model.set_row_data(row, tile);
        }
    }
}

fn clear_shelf_fresh() {
    let Some(model) = SHELF_MODEL.with(|slot| slot.borrow().clone()) else {
        return;
    };
    for row in 0..model.row_count() {
        let Some(mut tile) = model.row_data(row) else {
            continue;
        };
        if tile.fresh {
            tile.fresh = false;
            model.set_row_data(row, tile);
        }
    }
}

fn queue_row_arm(ui: &MainWindow, entering: bool) {
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::ZERO, move || {
        let Some(window) = weak.upgrade() else {
            return;
        };
        if !window.get_row_slide() {
            return;
        }
        clear_shelf_fresh();
        if entering {
            window.set_cull_armed(true);
            window.set_slide_armed(true);
        }
    });
}

fn schedule_row_rest(ui: &MainWindow) {
    let generation = SHELF_GEN.with(|gen| {
        let next = gen.get().wrapping_add(1);
        gen.set(next);
        next
    });
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::from_millis(240), move || {
        if SHELF_GEN.with(|gen| gen.get()) != generation {
            return;
        }
        let Some(window) = weak.upgrade() else {
            return;
        };
        if !window.get_row_slide() {
            return;
        }
        window.set_slide_armed(false);
        window.set_cull_armed(false);
        window.set_row_slide(false);
        let empty = Rc::new(VecModel::from(Vec::<ShelfTile>::new()));
        SHELF_MODEL.with(|slot| *slot.borrow_mut() = Some(empty.clone()));
        window.set_shelf(ModelRc::new(empty));
    });
}

fn place_selection(
    selected: usize,
    visible: &[Game],
    previous_id: Option<&str>,
    gap: SelectGap,
) -> usize {
    let Some(id) = previous_id else {
        if visible.is_empty() {
            return 0;
        }
        return selected.min(visible.len() - 1);
    };
    if let Some(pos) = visible.iter().position(|game| game.id == id) {
        return pos;
    }
    if visible.is_empty() || matches!(gap, SelectGap::First) {
        return 0;
    }
    selected.min(visible.len() - 1)
}

fn publish_gap(ui: &MainWindow, state: &Arc<Mutex<AppState>>, gap: SelectGap) {
    let scale = ui.window().scale_factor();
    let (bw, bh, pct) = window_viewport_bucket(ui);
    let (visible, selected, search_active, library_empty, filters, live_ids, old_ids, new_ids) = {
        let mut app = state.lock().expect("library");
        app.loader.set_viewport(bw, bh, pct);
        app.categories = category_names(&app.library.games);
        let old_ids = app.visible_ids.clone();
        let previous_id = app.visible_ids.get(app.selected).cloned();
        let visible: Vec<Game> =
            row_games(&app.library.games, &app.filter, &app.search, now_unix())
                .into_iter()
                .cloned()
                .collect();
        app.selected = place_selection(app.selected, &visible, previous_id.as_deref(), gap);
        let new_ids: Vec<String> = visible.iter().map(|game| game.id.clone()).collect();
        app.visible_ids = new_ids.clone();
        let live_ids: HashSet<String> = app.live.keys().cloned().collect();
        let filters: Vec<SharedString> = app
            .categories
            .iter()
            .map(|name| name.as_str().into())
            .collect();
        (
            visible,
            app.selected as i32,
            !app.search.trim().is_empty(),
            app.library.games.is_empty(),
            filters,
            live_ids,
            old_ids,
            new_ids,
        )
    };
    let old_faces = cards_by_id(&ui.get_cards());
    let shift = ui.get_rail_shift();
    let stride = ui.get_stride().max(1.0);
    let old_selected = ui.get_selected();
    preload_covers(&visible, scale);
    let cards: Vec<GameCard> = visible
        .iter()
        .map(|game| card_from(game, live_ids.contains(&game.id), scale))
        .collect();
    let filters = ModelRc::new(VecModel::from(filters));
    let animate = ui.get_row_seen() && old_ids != new_ids;
    if animate {
        let sliding = ui.get_row_slide() && SHELF_MODEL.with(|slot| slot.borrow().is_some());
        if sliding {
            retarget_shelf(&cards, selected, stride);
            queue_row_arm(ui, false);
        } else {
            install_shelf(
                ui,
                &old_ids,
                old_selected,
                &old_faces,
                &cards,
                selected,
                shift,
                stride,
            );
            ui.set_slide_armed(false);
            ui.set_cull_armed(false);
            ui.set_row_slide(true);
            queue_row_arm(ui, true);
        }
        ui.set_selected(selected);
        ui.set_library_empty(library_empty);
        ui.set_search_active(search_active);
        ui.set_cards(ModelRc::new(VecModel::from(cards)));
        ui.set_extra_filters(filters);
        schedule_row_rest(ui);
    } else if ui.get_row_slide() {
        ui.set_selected(selected);
        ui.set_library_empty(library_empty);
        ui.set_search_active(search_active);
        ui.set_cards(ModelRc::new(VecModel::from(cards.clone())));
        ui.set_extra_filters(filters);
        refresh_shelf_faces(&cards);
    } else {
        ui.set_rail_fade_on(false);
        ui.set_selected(selected);
        ui.set_library_empty(library_empty);
        ui.set_search_active(search_active);
        ui.set_cards(ModelRc::new(VecModel::from(cards)));
        ui.set_extra_filters(filters);
        let ui_weak = ui.as_weak();
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(window) = ui_weak.upgrade() {
                window.set_rail_fade_on(true);
            }
        });
    }
    ui.set_row_seen(true);
    sync_selection(ui, state, false);
}

fn card_from(game: &Game, running: bool, scale: f32) -> GameCard {
    let (cover, has_cover) = cached_cover(&game.cover, scale);
    let initial = game_monogram(&game.title);
    let initial_len = initial.chars().count() as i32;
    GameCard {
        id: game.id.clone().into(),
        title: game.title.clone().into(),
        initial: initial.into(),
        initial_len,
        cover,
        has_cover,
        locked: game.is_locked(),
        running,
        favorite: game.favorite,
    }
}

fn toggle_favorite(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    if ui.get_mode() != 0 || ui.get_draft_stage() {
        return;
    }
    {
        let mut app = state.lock().expect("library");
        let Some(id) = app.visible_ids.get(app.selected).cloned() else {
            return;
        };
        let still_favorite = {
            let Some(game) = app.library.games.iter_mut().find(|game| game.id == id) else {
                return;
            };
            game.favorite = !game.favorite;
            game.favorite
        };
        if matches!(app.filter, LibraryFilter::Favorites) && !still_favorite {
            app.confirm_stop_for = None;
        }
        let _ = save_library(&app.library_path, &app.library);
    }
    publish(ui, state);
}

fn refresh_card_running(ui: &MainWindow, state: &AppState, game_id: &str) {
    let Some(row) = state.visible_ids.iter().position(|vid| vid == game_id) else {
        return;
    };
    let Some(game) = state.library.games.iter().find(|g| g.id == game_id) else {
        return;
    };
    let running = state.live.contains_key(game_id);
    let scale = ui.window().scale_factor();
    let cards_model = ui.get_cards();
    if row < cards_model.row_count() {
        cards_model.set_row_data(row, card_from(game, running, scale));
        if row == state.selected {
            ui.invoke_sync_shown_card();
        }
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
    SendPixelBuf::from_raw(raw).into_image()
}

type CachedCoverEntry = (slint::Image, bool, Option<IconAccent>);

fn cached_entry_from_raw(raw: RawPixels) -> CachedCoverEntry {
    let accent = extract_icon_accent(&raw);
    (raw_to_slint_image(raw), true, accent)
}

fn apply_play_accent(ui: &MainWindow, accent: Option<IconAccent>) {
    if let Some(acc) = accent {
        ui.set_play_bg(slint::Color::from_rgb_u8(acc.bg[0], acc.bg[1], acc.bg[2]));
        ui.set_play_hover_bg(slint::Color::from_rgb_u8(
            acc.hover_bg[0],
            acc.hover_bg[1],
            acc.hover_bg[2],
        ));
        if acc.dark_text {
            ui.set_play_fg(slint::Color::from_rgb_u8(0x19, 0x19, 0x1b));
        } else {
            ui.set_play_fg(slint::Color::from_rgb_u8(0xef, 0xe9, 0xde));
        }
    } else {
        ui.set_play_bg(slint::Color::from_rgb_u8(0xef, 0xe9, 0xde));
        ui.set_play_hover_bg(slint::Color::from_rgb_u8(0xf7, 0xf4, 0xee));
        ui.set_play_fg(slint::Color::from_rgb_u8(0x19, 0x19, 0x1b));
    }
}

thread_local! {
    static COVER_CACHE: RefCell<HashMap<String, CachedCoverEntry>> = RefCell::new(HashMap::new());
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

fn preload_covers(games: &[Game], scale: f32) {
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
    let target_edge = cover_edge_for_scale(scale);
    let workers = missing.len().min(4);
    let chunk_size = missing.len().div_ceil(workers);
    let decoded: Vec<(String, Option<(SendPixelBuf, Option<IconAccent>)>)> =
        std::thread::scope(|scope| {
            let handles: Vec<_> = missing
                .chunks(chunk_size)
                .map(|slice| {
                    scope.spawn(move || {
                        slice
                            .iter()
                            .map(|path| {
                                let loaded =
                                    load_cover_thumb_rgba_scaled(path, target_edge).map(|raw| {
                                        let acc = extract_icon_accent(&raw);
                                        (SendPixelBuf::from_raw(raw), acc)
                                    });
                                (path.clone(), loaded)
                            })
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
        for (path, loaded) in decoded {
            let entry = if let Some((buf, acc)) = loaded {
                (buf.into_image(), true, acc)
            } else {
                let (img, ok) = load_image(&path);
                (img, ok, None)
            };
            map.insert(path, entry);
        }
    });
}

fn cached_cover_with_accent(path: &str, scale: f32) -> CachedCoverEntry {
    if path.is_empty() {
        return (slint::Image::default(), false, None);
    }
    if let Some(entry) = COVER_CACHE.with(|cache| cache.borrow().get(path).cloned()) {
        return entry;
    }
    let target_edge = cover_edge_for_scale(scale);
    let entry = load_cover_thumb_rgba_scaled(path, target_edge)
        .map(cached_entry_from_raw)
        .unwrap_or_else(|| {
            let (img, ok) = load_image(path);
            (img, ok, None)
        });
    COVER_CACHE.with(|cache| {
        cache.borrow_mut().insert(path.to_string(), entry.clone());
    });
    entry
}

fn cached_cover(path: &str, scale: f32) -> (slint::Image, bool) {
    let (img, ok, _) = cached_cover_with_accent(path, scale);
    (img, ok)
}

fn detail_lru_get(fp: &AssetFingerprint, bucket: (u32, u32)) -> Option<CachedDetail> {
    DETAIL_LRU.with(|lru| {
        let mut list = lru.borrow_mut();
        let pos = list
            .iter()
            .position(|item| &item.fp == fp && item.bucket == bucket)?;
        let item = list.remove(pos)?;
        list.push_back(item.clone());
        Some(item)
    })
}

fn detail_lru_contains(fp: &AssetFingerprint, bucket: (u32, u32)) -> bool {
    DETAIL_LRU.with(|lru| {
        lru.borrow()
            .iter()
            .any(|item| &item.fp == fp && item.bucket == bucket)
    })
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

fn set_hero_smooth(
    ui: &MainWindow,
    key: &str,
    hero: slint::Image,
    blurred_hero: slint::Image,
    has_hero: bool,
) {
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
            ui.set_current_blurred_hero(blurred_hero);
            ui.set_current_has_hero(has_hero);
        }
        Some(false) => {
            ui.invoke_transition_hero(hero, blurred_hero, has_hero);
        }
        None => {
            if has_hero {
                ui.set_current_hero(hero);
                ui.set_current_blurred_hero(blurred_hero);
            }
        }
    }
}

fn apply_cached_detail(ui: &MainWindow, detail: &CachedDetail) {
    ui.set_current_logo_pending(false);
    ui.set_current_logo(detail.logo.clone());
    ui.set_current_has_logo(detail.has_logo);
    ui.set_current_shots(ModelRc::new(VecModel::from(detail.shots.clone())));
    set_hero_smooth(
        ui,
        &detail.fp.banner,
        detail.hero.clone(),
        detail.blurred_hero.clone(),
        detail.has_hero,
    );
}

fn sync_tick(ui: &MainWindow, state: &mut AppState) {
    let clock = local_clock();
    if ui.get_current_clock().as_str() != clock {
        ui.set_current_clock(clock.into());
    }
    if let Some((_, armed_at)) = &state.confirm_stop_for {
        if armed_at.elapsed() >= STOP_CONFIRM_WINDOW {
            state.confirm_stop_for = None;
            ui.set_confirm_stop(false);
        }
    }
    let Some(id) = state.visible_ids.get(state.selected) else {
        return;
    };
    let Some(session) = state.live.get(id) else {
        return;
    };
    let Some(game) = state.library.games.iter().find(|game| &game.id == id) else {
        return;
    };
    let live_secs = session.started.elapsed().as_secs();
    ui.set_current_session(format_session(live_secs, true).into());
    ui.set_current_total(format_total(game.playtime_seconds + live_secs).into());
}

fn sync_detail_meta(ui: &MainWindow, state: &AppState) -> Option<Game> {
    let Some(id) = state.visible_ids.get(state.selected) else {
        ui.set_current_title(SharedString::new());
        ui.set_current_locked(false);
        ui.set_current_steam(false);
        ui.set_current_running(false);
        ui.set_current_favorite(false);
        ui.set_confirm_stop(false);
        apply_play_accent(ui, None);
        ui.set_current_session("—".into());
        ui.set_current_total("0 s".into());
        ui.set_current_last_played("—".into());
        ui.set_current_release_year(SharedString::new());
        ui.set_current_genres(string_model(&[]));
        return None;
    };
    let game = state
        .library
        .games
        .iter()
        .find(|game| &game.id == id)?
        .clone();
    let live = state
        .live
        .get(&game.id)
        .map(|session| session.started.elapsed().as_secs());
    let confirming = state
        .confirm_stop_for
        .as_ref()
        .map(|(cid, at)| cid == &game.id && at.elapsed() < STOP_CONFIRM_WINDOW)
        .unwrap_or(false);
    let session_seconds = live.unwrap_or(game.last_session_seconds);
    let total = game.playtime_seconds + live.unwrap_or(0);
    let genres = if !game.genres.is_empty() {
        &game.genres
    } else {
        &game.categories
    };
    let scale = ui.window().scale_factor();
    let (_, _, accent) = cached_cover_with_accent(&game.cover, scale);
    ui.set_current_title(game.title.clone().into());
    ui.set_current_locked(game.is_locked());
    ui.set_current_steam(game.kind == GameKind::Steam);
    ui.set_current_running(live.is_some());
    ui.set_current_favorite(game.favorite);
    ui.set_confirm_stop(live.is_some() && confirming);
    apply_play_accent(ui, accent);
    ui.set_current_session(format_session(session_seconds, live.is_some()).into());
    ui.set_current_total(format_total(total).into());
    ui.set_current_last_played(
        format_last_played(&game.last_played, now_unix(), state.lang).into(),
    );
    ui.set_current_release_year(game.release_year.clone().into());
    ui.set_current_genres(string_model(genres));
    Some(game)
}

fn sync_selection(ui: &MainWindow, state: &Arc<Mutex<AppState>>, coalesce: bool) {
    let (selected_game, neighbors, loader) = {
        let app = state.lock().expect("library");
        let current = sync_detail_meta(ui, &app);
        let mut near = Vec::new();
        for idx in [app.selected.checked_add(1), app.selected.checked_sub(1)]
            .into_iter()
            .flatten()
        {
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
        ui.set_current_logo_pending(false);
        ui.set_current_has_logo(false);
        set_hero_smooth(
            ui,
            "",
            slint::Image::default(),
            slint::Image::default(),
            false,
        );
        return;
    };

    let fp = fingerprint_of(&game);
    let bucket = loader.bucket();
    let prefetch: Vec<AssetFingerprint> = neighbors
        .into_iter()
        .filter(|nfp| !detail_lru_contains(nfp, bucket))
        .collect();

    if fp.is_empty() {
        loader.set_tasks(None, prefetch);
        ui.set_current_shots(ModelRc::new(VecModel::from(Vec::<slint::Image>::new())));
        ui.set_current_logo_pending(false);
        ui.set_current_has_logo(false);
        set_hero_smooth(
            ui,
            "",
            slint::Image::default(),
            slint::Image::default(),
            false,
        );
        return;
    }

    if let Some(cached) = detail_lru_get(&fp, bucket) {
        loader.set_tasks(None, prefetch);
        apply_cached_detail(ui, &cached);
        return;
    }

    let same_banner_on_stage = !fp.banner.is_empty()
        && SHOWN_HERO_KEY.with(|slot| slot.borrow().as_deref() == Some(fp.banner.as_str()));
    if !same_banner_on_stage {
        ui.set_current_logo_pending(!fp.logo.is_empty());
        ui.set_current_has_logo(false);
        if fp.shots.is_empty() {
            ui.set_current_shots(ModelRc::new(VecModel::from(Vec::<slint::Image>::new())));
        }
    }
    loader.set_tasks(Some((fp, coalesce)), prefetch);
}

fn decode_detail_assets(
    fp: AssetFingerprint,
    viewport: (u32, u32, f32),
    abort: impl Fn() -> bool,
) -> Option<DecodedDetail> {
    if abort() {
        return None;
    }
    let (bw, bh, scale) = viewport;
    let hero_raw = load_hero_rgb_for_viewport(&fp.banner, bw, bh);
    if abort() {
        return None;
    }
    let blurred_hero = hero_raw
        .as_ref()
        .map(blur_hero_rgb)
        .filter(|px| px.width > 0 && px.height > 0)
        .map(SendPixelBuf::from_raw);
    let hero = hero_raw.map(SendPixelBuf::from_raw);
    if abort() {
        return None;
    }
    let (logo_w, logo_h) = logo_bounds_for_scale(scale);
    let logo = load_trimmed_logo_rgba_scaled(&fp.logo, logo_w, logo_h).map(SendPixelBuf::from_raw);
    if abort() {
        return None;
    }
    let shot_max_w = (((bw / 4) as f32 * 1.2).round() as u32).clamp(384, 960);
    let mut shots = Vec::with_capacity(fp.shots.len());
    for shot_path in &fp.shots {
        if abort() {
            return None;
        }
        if let Some(px) = load_inlaid_shot_rgba_scaled(shot_path, shot_max_w) {
            shots.push(SendPixelBuf::from_raw(px));
        }
    }
    Some(DecodedDetail {
        fp,
        bucket: (bw, bh),
        hero,
        blurred_hero,
        logo,
        shots,
    })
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
                q = loader.cv.wait(q).expect("detail queue wait");
            }
            if let Some(primary) = q.primary.take() {
                Ok(primary)
            } else {
                Err(q.prefetch.remove(0))
            }
        };

        let viewport = loader.viewport();
        match task {
            Ok((gen_id, fp, coalesce)) => {
                if coalesce {
                    let q = loader.queue.lock().expect("detail queue");
                    let (q, _) = loader
                        .cv
                        .wait_timeout_while(q, Duration::from_millis(10), |q| {
                            q.primary.is_none()
                                && loader.generation.load(Ordering::SeqCst) == gen_id
                        })
                        .expect("coalesce wait");
                    if q.primary.is_some() || loader.generation.load(Ordering::SeqCst) != gen_id {
                        continue;
                    }
                }
                let Some(decoded) = decode_detail_assets(fp, viewport, || {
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
                let Some(decoded) = decode_detail_assets(prefetch_fp, viewport, || {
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
        Some(buf) => (buf.into_image(), true),
        None => (slint::Image::default(), false),
    };
    let blurred_hero = decoded
        .blurred_hero
        .map(SendPixelBuf::into_image)
        .unwrap_or_else(|| hero.clone());
    let (logo, has_logo) = match decoded.logo {
        Some(buf) => (buf.into_image(), true),
        None => (slint::Image::default(), false),
    };
    let shots = decoded
        .shots
        .into_iter()
        .map(SendPixelBuf::into_image)
        .collect();
    CachedDetail {
        fp: decoded.fp,
        bucket: decoded.bucket,
        hero,
        blurred_hero,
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

    // If this game is already running, handle 2-step Stop ("Arrêter" -> "Confirmer ?")
    let stop_action = {
        let mut app = state.lock().expect("library");
        if let Some(session) = app.live.get(&id) {
            let targets = (session.pgid, session.pre_pgid);
            let already_armed = app
                .confirm_stop_for
                .as_ref()
                .map(|(cid, at)| cid == &id && at.elapsed() < STOP_CONFIRM_WINDOW)
                .unwrap_or(false);
            if already_armed {
                app.confirm_stop_for = None;
                Some(Some(targets))
            } else {
                app.confirm_stop_for = Some((id.clone(), Instant::now()));
                Some(None)
            }
        } else {
            app.confirm_stop_for = None;
            None
        }
    };

    if let Some(action) = stop_action {
        match action {
            Some((pgid, pre_pgid)) => {
                window.set_confirm_stop(false);
                stop_process_group(pgid, pre_pgid);
                kill_marked_processes(&id);
            }
            None => {
                window.set_confirm_stop(true);
                let ui_clone = ui.clone();
                let state_clone = state.clone();
                let armed_id = id.clone();
                slint::Timer::single_shot(STOP_CONFIRM_WINDOW, move || {
                    let expired = {
                        let mut app = state_clone.lock().expect("library");
                        if app
                            .confirm_stop_for
                            .as_ref()
                            .map(|(cid, at)| {
                                cid == &armed_id
                                    && at.elapsed()
                                        >= STOP_CONFIRM_WINDOW
                                            .saturating_sub(Duration::from_millis(50))
                            })
                            .unwrap_or(false)
                        {
                            app.confirm_stop_for = None;
                            true
                        } else {
                            false
                        }
                    };
                    if expired {
                        if let Some(w) = ui_clone.upgrade() {
                            w.set_confirm_stop(false);
                        }
                    }
                });
            }
        }
        return;
    }
    window.set_confirm_stop(false);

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
    let plan = match plan_game(
        &game,
        proton.as_deref(),
        &state.lock().expect("library").tools,
    ) {
        Ok(plan) => plan,
        Err(_) => {
            window.set_notice(NOTICE_START);
            return;
        }
    };
    let tracks = plan.tracks_session;
    let is_steam = game.kind == GameKind::Steam;
    match spawn(&plan) {
        Ok(mut spawned) => {
            window.set_notice(0);
            let shown_at = Instant::now();
            let overlay = LaunchOverlay {
                id: id.clone(),
                is_steam,
                shown_at,
                prefix: game.prefix.clone(),
                exe_path: game.path.clone(),
            };
            {
                let mut app = state.lock().expect("library");
                let prev_last_played = game.last_played.clone();
                touch_last_played(&mut app.library, &id);
                if tracks {
                    app.live.insert(
                        id.clone(),
                        LiveSession {
                            started: Instant::now(),
                            pgid: spawned.pgid,
                            pre_pgid: spawned.pre_pgid,
                            prev_last_played,
                            cancelled: false,
                        },
                    );
                }
                app.launching = Some(overlay.clone());
                let _ = save_library(&app.library_path, &app.library);
            }
            window.set_launching_title(game.title.clone().into());
            window.set_mode(MODE_LAUNCHING);
            {
                let app = state.lock().expect("library");
                refresh_card_running(&window, &app, &id);
                let _ = sync_detail_meta(&window, &app);
            }
            spawn_launch_watcher(overlay, ui.clone(), state.clone());
            if tracks {
                watch_game(spawned.child, id, ui.clone(), state.clone());
            } else {
                std::thread::spawn(move || {
                    let _ = spawned.child.wait();
                });
            }
        }
        Err(_) => window.set_notice(NOTICE_START),
    }
}

fn cancel_launch(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let taken = {
        let mut app = state.lock().expect("library");
        let Some(overlay) = app.launching.take() else {
            return;
        };
        let mut kill_targets = None;
        let mut restore_last = None;
        if let Some(session) = app.live.get_mut(&overlay.id) {
            session.cancelled = true;
            kill_targets = Some((session.pgid, session.pre_pgid));
            restore_last = Some(session.prev_last_played.clone());
        }
        if let Some(prev) = restore_last {
            if let Some(game) = app.library.games.iter_mut().find(|g| g.id == overlay.id) {
                game.last_played = prev;
            }
            let _ = save_library(&app.library_path, &app.library);
        }
        Some((overlay.id, kill_targets))
    };

    let Some((id, kill_targets)) = taken else {
        return;
    };
    if let Some((pgid, pre_pgid)) = kill_targets {
        stop_process_group(pgid, pre_pgid);
    }
    kill_marked_processes(&id);
    if let Some(window) = ui.upgrade() {
        if window.get_mode() == MODE_LAUNCHING {
            window.set_mode(0);
        }
        let app = state.lock().expect("library");
        refresh_card_running(&window, &app, &id);
        let _ = sync_detail_meta(&window, &app);
    }
}

fn spawn_launch_watcher(
    overlay: LaunchOverlay,
    ui: slint::Weak<MainWindow>,
    state: Arc<Mutex<AppState>>,
) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(300));
        let status = {
            let app = state.lock().expect("library");
            let still_active = app
                .launching
                .as_ref()
                .map(|cur| cur.id == overlay.id && cur.shown_at == overlay.shown_at)
                .unwrap_or(false);
            if !still_active {
                return;
            }
            let exited_early = !overlay.is_steam && !app.live.contains_key(&overlay.id);
            exited_early
        };

        let elapsed = overlay.shown_at.elapsed();
        let child_ready = !status && overlay.is_steam && steam_game_is_showing(&overlay.exe_path);
        if !status && !child_ready && elapsed < Duration::from_millis(1000) {
            continue;
        }

        let exe_ready =
            !status && !overlay.is_steam && is_umu_exe_running(&overlay.prefix, &overlay.exe_path);
        let max_wait = if overlay.is_steam {
            // The game process exists through Proton boot and shader replay,
            // before its window is on screen. Cancel still closes immediately.
            Duration::from_secs(600)
        } else {
            Duration::from_secs(20)
        };
        let timed_out = elapsed >= max_wait;
        let close_without_focus = status || exe_ready || child_ready || timed_out;

        let ui_handle = ui.clone();
        let state_handle = state.clone();
        let ov_id = overlay.id.clone();
        let ov_shown = overlay.shown_at;
        let steam = overlay.is_steam;
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_handle.upgrade() else {
                return;
            };
            let focus_lost = !steam && !window.get_window_focused();
            if !(close_without_focus || focus_lost) {
                return;
            }
            let should_close = {
                let mut app = state_handle.lock().expect("library");
                if app
                    .launching
                    .as_ref()
                    .map(|cur| cur.id == ov_id && cur.shown_at == ov_shown)
                    .unwrap_or(false)
                {
                    app.launching = None;
                    true
                } else {
                    false
                }
            };
            if should_close {
                if window.get_mode() == MODE_LAUNCHING {
                    window.set_mode(0);
                }
                let app = state_handle.lock().expect("library");
                refresh_card_running(&window, &app, &ov_id);
                let _ = sync_detail_meta(&window, &app);
            }
        });
        if close_without_focus {
            return;
        }
    });
}

fn watch_game(
    mut child: std::process::Child,
    id: String,
    ui: slint::Weak<MainWindow>,
    state: Arc<Mutex<AppState>>,
) {
    std::thread::spawn(move || {
        let _ = child.wait();
        let _ = slint::invoke_from_event_loop(move || {
            let mut close_launch_screen = false;
            {
                let mut app = state.lock().expect("library");
                if app
                    .confirm_stop_for
                    .as_ref()
                    .map(|(cid, _)| cid == &id)
                    .unwrap_or(false)
                {
                    app.confirm_stop_for = None;
                }
                if app
                    .launching
                    .as_ref()
                    .map(|cur| cur.id == id && !cur.is_steam)
                    .unwrap_or(false)
                {
                    app.launching = None;
                    close_launch_screen = true;
                }
                let Some(session) = app.live.remove(&id) else {
                    return;
                };
                if !session.cancelled {
                    let elapsed = session.started.elapsed().as_secs();
                    if let Some(game) = app.library.games.iter_mut().find(|game| game.id == id) {
                        game.playtime_seconds += elapsed;
                        game.last_session_seconds = elapsed;
                        game.last_played = now_stamp();
                    }
                    let _ = save_library(&app.library_path, &app.library);
                }
            }
            if let Some(window) = ui.upgrade() {
                window.set_confirm_stop(false);
                if close_launch_screen && window.get_mode() == MODE_LAUNCHING {
                    window.set_mode(0);
                }
                let app = state.lock().expect("library");
                refresh_card_running(&window, &app, &id);
                let _ = sync_detail_meta(&window, &app);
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

fn draft_initial(title: &str) -> (SharedString, i32) {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        ("+".into(), 1)
    } else {
        let mono = game_monogram(trimmed);
        let len = mono.chars().count() as i32;
        (mono.into(), len)
    }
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
        initial_len: 1,
        cover: slint::Image::default(),
        has_cover: false,
        locked: false,
        running: false,
        favorite: false,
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
        let placeholder = if app.lang == "fr" {
            "Nouveau jeu"
        } else {
            "New game"
        };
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
        initial_len: 1,
        cover: slint::Image::default(),
        has_cover: false,
        locked: false,
        running: false,
        favorite: false,
    });
    ui.set_draft_stage(true);
    ui.set_current_title(placeholder.into());
    ui.set_current_logo_pending(false);
    ui.set_current_has_logo(false);
    apply_play_accent(ui, None);
    set_hero_smooth(
        ui,
        "__draft_empty__",
        slint::Image::default(),
        slint::Image::default(),
        false,
    );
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
        if app.lang == "fr" {
            "Nouveau jeu"
        } else {
            "New game"
        }
    };
    let shown = if trimmed.is_empty() {
        fallback
    } else {
        trimmed
    };
    ui.set_current_title(shown.into());
    let mut card = ui.get_draft_card();
    card.title = shown.into();
    let (init, init_len) = draft_initial(trimmed);
    card.initial = init;
    card.initial_len = init_len;
    ui.set_draft_card(card);
}

fn choice_mode_code(dec: &SlotDecision) -> (i32, String) {
    match dec {
        SlotDecision::KeepOriginal(ArtMode::Auto) => (0, String::new()),
        SlotDecision::KeepOriginal(ArtMode::Custom) => (1, String::new()),
        SlotDecision::KeepOriginal(ArtMode::None) | SlotDecision::None => (2, String::new()),
        SlotDecision::Auto(cand) => (0, cand.as_ref().map(|c| c.key.clone()).unwrap_or_default()),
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
            .filter(|entry| source_filter == 0 || entry.cand.source.filter_code() == source_filter)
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
        if let Some(current) = filtered
            .iter()
            .find(|e| e.cand.source == ArtSource::Current)
        {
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
                    app.visible_ids
                        .iter()
                        .position(|vid| vid == &gid)
                        .and_then(|row| {
                            let running = app.live.contains_key(&gid);
                            app.library
                                .games
                                .iter()
                                .find(|g| g.id == gid)
                                .cloned()
                                .map(|g| (row, row == app.selected, g, running))
                        })
                };
                if let Some((row, is_sel, game, running)) = row_opt {
                    let scale = ui.window().scale_factor();
                    let mut card = card_from(&game, running, scale);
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
            set_hero_smooth(ui, key, image.clone(), image, true);
        }
        2 => {
            ui.set_current_logo_pending(false);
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
            apply_play_accent(ui, None);
            if is_add {
                let mut card = ui.get_draft_card();
                card.cover = slint::Image::default();
                card.has_cover = false;
                ui.set_draft_card(card);
            } else if let Some(gid) = target_id {
                let row_opt = {
                    let app = state.lock().expect("library");
                    app.visible_ids
                        .iter()
                        .position(|vid| vid == &gid)
                        .and_then(|row| {
                            let running = app.live.contains_key(&gid);
                            app.library
                                .games
                                .iter()
                                .find(|g| g.id == gid)
                                .cloned()
                                .map(|g| (row, row == app.selected, g, running))
                        })
                };
                if let Some((row, is_sel, mut game, running)) = row_opt {
                    game.cover.clear();
                    let scale = ui.window().scale_factor();
                    let card = card_from(&game, running, scale);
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
            set_hero_smooth(
                ui,
                "",
                slint::Image::default(),
                slint::Image::default(),
                false,
            );
        }
        2 => {
            ui.set_current_logo_pending(false);
            ui.set_current_has_logo(false);
        }
        _ => {}
    }
}

fn trigger_hd_preview(
    ui_weak: slint::Weak<MainWindow>,
    state: Arc<Mutex<AppState>>,
    slot: usize,
    cand: ArtCandidate,
) {
    let (vis_async, gen_id, viewport) = {
        let mut app = state.lock().expect("library");
        let vis_async = app.vis_async.clone();
        let viewport = app.loader.viewport();
        let gen_id = vis_async.preview_gen[slot].fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(ref mut session) = app.visuals {
            // Release previous HD buffer for this slot immediately before loading next
            session.settled_hd[slot] = Option::None;
        }
        (vis_async, gen_id, viewport)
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
        let (bw, bh, scale) = viewport;
        let (stage_raw, blurred_opt) = match &prepared {
            PreparedArt::Tile { source_rgba, .. } => {
                let target_edge = cover_edge_for_scale(scale);
                let scaled = image::RgbaImage::from_raw(
                    source_rgba.width,
                    source_rgba.height,
                    source_rgba.bytes.clone(),
                )
                .map(|rgba| square_cover_thumb(image::DynamicImage::ImageRgba8(rgba), target_edge))
                .unwrap_or_else(|| source_rgba.clone());
                (scaled, Option::None)
            }
            PreparedArt::Banner { stage_rgb, .. } => {
                let scaled_hero = scale_hero_raw_for_viewport(stage_rgb, bw, bh);
                let blurred = blur_hero_rgb(&scaled_hero);
                let b_buf = (blurred.width > 0 && blurred.height > 0)
                    .then(|| SendPixelBuf::from_raw(blurred));
                (scaled_hero, b_buf)
            }
            PreparedArt::Logo(raw) => {
                let (lw, lh) = logo_bounds_for_scale(scale);
                (scale_logo_raw(raw.clone(), lw, lh), Option::None)
            }
        };
        let tile_accent = (slot == 0)
            .then(|| extract_icon_accent(&stage_raw))
            .flatten();
        let stage_buf = SendPixelBuf::from_raw(stage_raw);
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
                if slot == 0 {
                    apply_play_accent(&window, tile_accent);
                }
                apply_stage_preview_image(&window, &state, slot, &key, stage_buf.into_image());
                if let Some(bb) = blurred_opt {
                    window.set_current_blurred_hero(bb.into_image());
                }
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

        let decode_list = |cands: Vec<ArtCandidate>| -> Vec<(ArtCandidate, SendPixelBuf)> {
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
                                    out.push((c.clone(), SendPixelBuf::from_raw(px)));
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
                app.visuals.is_some() && app.vis_async.search_gen.load(Ordering::SeqCst) == gen_id
            };
            if !valid {
                return;
            }

            let to_ui = |vec: Vec<(ArtCandidate, SendPixelBuf)>| -> Vec<LoadedCandUi> {
                vec.into_iter()
                    .map(|(cand, buf)| LoadedCandUi {
                        cand,
                        thumb: buf.into_image(),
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
    let scale = state.lock().expect("library").loader.scale();
    let target_edge = cover_edge_for_scale(scale);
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
                saved.to_str().and_then(|s| {
                    load_cover_thumb_rgba_scaled(s, target_edge).map(|px| {
                        let acc = extract_icon_accent(&px);
                        (s.to_string(), SendPixelBuf::from_raw(px), acc)
                    })
                })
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
                if let Some((tpath, buf, acc)) = tile_px {
                    COVER_CACHE.with(|cache| {
                        cache
                            .borrow_mut()
                            .insert(tpath, (buf.into_image(), true, acc));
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
        Ok(mut spawned) => {
            window.set_notice(0);
            std::thread::spawn(move || {
                let _ = spawned.child.wait();
            });
        }
        Err(_) => window.set_notice(NOTICE_START),
    }
}

fn string_model(values: &[String]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        values
            .iter()
            .map(|value| SharedString::from(value.as_str()))
            .collect::<Vec<_>>(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, PhysicalSize};

    thread_local! {
        static MOCK_MS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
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
            Duration::from_millis(MOCK_MS.with(|ms| ms.get()))
        }
    }

    fn advance_ms(ms: u64) {
        MOCK_MS.with(|slot| slot.set(slot.get() + ms));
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
            initial_len: 1,
            cover: slint::Image::from_rgb8(buf),
            has_cover: true,
            locked: false,
            running: false,
            favorite: false,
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

        // 2. Vertical wheel on the rail advances scroll-target by one tile stride (`136px`)
        // per discrete notch (both `-60px` X11 and `-120px` Wayland v120) without changing `selected`.
        let rail_pos = LogicalPosition::new(520.0, 120.0);
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: 0.0,
            delta_y: -60.0,
        });
        assert_eq!(ui.get_scroll_target(), -136.0);
        assert_eq!(ui.get_selected(), 0);

        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: 0.0,
            delta_y: -120.0,
        });
        assert_eq!(ui.get_scroll_target(), -272.0);

        // 3. Horizontal touchpad delta also scrolls smoothly along dominant axis.
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: -25.0,
            delta_y: 0.0,
        });
        assert_eq!(ui.get_scroll_target(), -302.0);

        // 4. Disabled while a modal is open (`mode != 0`).
        ui.set_mode(1);
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: 0.0,
            delta_y: -60.0,
        });
        assert_eq!(ui.get_scroll_target(), -302.0);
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
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: click_pos,
        });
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
        assert!(
            rest_px.r < 30 && rest_px.g < 30 && rest_px.b < 30,
            "expected dark bg at rest, got {rest_px:?}"
        );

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
        assert!(
            ui.get_active_fade() < 0.01,
            "fade must start at 0, got {}",
            ui.get_active_fade()
        );
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let start_active = fb[144 * 1360 + 244];
        advance_ms(20);
        let mid = ui.get_active_fade();
        assert!(
            mid > 0.1 && mid < 0.85,
            "expected mid-fade at 20ms, got {mid}"
        );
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
        ui.invoke_transition_hero(
            slint::Image::from_rgb8(h2.clone()),
            slint::Image::from_rgb8(h2),
            true,
        );
        assert!(ui.get_hero_fade() < 0.01);
        advance_ms(25);
        let h_mid = ui.get_hero_fade();
        assert!(
            h_mid > 0.1 && h_mid < 0.85,
            "expected hero mid-fade, got {h_mid}"
        );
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
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: gear_pos });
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
            initial_len: 1,
            cover: slint::Image::default(),
            has_cover: false,
            locked: false,
            running: false,
            favorite: false,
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
        advance_ms(300);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });

        // Focus the `Rechercher des visuels` LineEdit inside `side-panel` (`x = 1360 - 472 + 100, y = 98`).
        let search_pos = LogicalPosition::new(988.0, 98.0);
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: search_pos,
        });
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
        // Beyond the 32px right margin (`x = 1344 >= 1328`), no `[30, 50, 90]` tile is drawn
        // over the magenta hero (`[160, 25, 180]` dimmed by the 248px top scrim + edge vignette).
        let right_margin_px = fb[128 * 1360 + 1344];
        assert!(
            right_margin_px.r > 55 && right_margin_px.g < 28 && right_margin_px.b > 65,
            "tiles must stop cleanly at width - 32px, got {right_margin_px:?}"
        );
        // Full 7th rail tile (`x = 1200, y = 165`) stays 100% opaque (`r == 30, g == 50`),
        // whereas the clipped 8th tile (`x = 1305, y = 165`) blends smoothly with the magenta hero.
        let full_tile_px = fb[165 * 1360 + 1200];
        let soft_edge_px = fb[165 * 1360 + 1305];
        assert!(
            full_tile_px.r < 36
                && soft_edge_px.r > full_tile_px.r + 6
                && soft_edge_px.g + 12 < full_tile_px.g,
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
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: right_arrow,
        });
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
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: left_arrow,
        });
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
            ui.window().dispatch_event(WindowEvent::PointerMoved {
                position: right_arrow,
            });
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

        // 15. Launch screen (`mode == 6`), Escape cancel, Stop confirm cancel, and window focus tracking.
        ui.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        assert!(ui.get_window_focused());

        let cancel_count = std::rc::Rc::new(std::cell::Cell::new(0usize));
        let cancel_seen = cancel_count.clone();
        ui.on_cancel_launch(move || {
            cancel_seen.set(cancel_seen.get() + 1);
        });

        assert!((ui.get_shot_t() - 0.0).abs() < 0.01);
        ui.set_mode(3);
        advance_ms(160);
        let shot_mid = ui.get_shot_t();
        assert!(
            shot_mid > 0.55 && shot_mid < 0.99,
            "expected the screenshot preview to still be opening, got {shot_mid}"
        );
        advance_ms(400);
        assert!(
            ui.get_shot_t() > 0.99,
            "expected the screenshot preview to finish opening, got {}",
            ui.get_shot_t()
        );
        ui.set_mode(0);
        advance_ms(500);

        assert!((ui.get_launch_t() - 0.0).abs() < 0.01);
        ui.set_launching_title("Hades II".into());
        ui.set_mode(MODE_LAUNCHING);
        advance_ms(120);
        let mid_in = ui.get_launch_t();
        assert!(
            mid_in > 0.25 && mid_in < 0.97,
            "expected mid-flight launch-t on entry, got {mid_in}"
        );
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });

        advance_ms(340);
        assert!(
            ui.get_launch_t() > 0.99,
            "expected launch-t settled near 1.0, got {}",
            ui.get_launch_t()
        );
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });

        // A panoramic banner is shorter than the stage. The loader must still paint the bottom edge.
        let mut wide_hero = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(48, 16);
        for px in wide_hero.make_mut_slice() {
            *px = slint::Rgb8Pixel::new(0, 180, 255);
        }
        let shot = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 9);
        ui.set_current_hero(slint::Image::from_rgb8(wide_hero.clone()));
        ui.set_current_blurred_hero(slint::Image::from_rgb8(wide_hero));
        ui.set_current_has_hero(true);
        ui.set_current_shots(ModelRc::new(VecModel::from(vec![slint::Image::from_rgb8(
            shot,
        )])));
        advance_ms(16);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let loader_bottom = fb[790 * 1360 + 680];
        assert!(
            loader_bottom.b > 40,
            "expected the launch background to cover the bottom edge, got {loader_bottom:?}"
        );
        ui.set_current_shots(ModelRc::new(VecModel::from(Vec::<slint::Image>::new())));

        let esc: SharedString = slint::platform::Key::Escape.into();
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: esc.clone() });
        assert_eq!(cancel_count.get(), 1);

        // Steam uses the same launch screen, so Escape cancels it too.
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: esc.clone() });
        assert_eq!(cancel_count.get(), 2);

        // Returning to library (`mode == 0`) animates `launch-t` smoothly back to `0.0`
        // and with `confirm-stop` armed, Escape clears confirmation.
        let stop_cancel_seen = std::rc::Rc::new(std::cell::Cell::new(false));
        let stop_cancel_clone = stop_cancel_seen.clone();
        let ui_weak_stop = ui.as_weak();
        ui.on_cancel_confirm_stop(move || {
            stop_cancel_clone.set(true);
            if let Some(w) = ui_weak_stop.upgrade() {
                w.set_confirm_stop(false);
            }
        });
        ui.set_mode(0);
        advance_ms(120);
        let mid_out = ui.get_launch_t();
        assert!(
            mid_out > 0.03 && mid_out < 0.75,
            "expected mid-flight launch-t on exit, got {mid_out}"
        );
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        advance_ms(340);
        assert!(
            ui.get_launch_t() < 0.01,
            "expected launch-t returned to 0.0, got {}",
            ui.get_launch_t()
        );
        ui.set_current_running(true);
        ui.set_confirm_stop(true);
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: esc });
        assert!(stop_cancel_seen.get());
        assert!(!ui.get_confirm_stop());

        // Losing OS window focus updates `window_focused` immediately so background gamepad input is ignored.
        ui.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(false));
        assert!(!ui.get_window_focused());
        ui.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        assert!(ui.get_window_focused());

        // 16. Multi-char monograms, `current-logo-pending` anti-flash, and translucent Artwork panel.
        let mut monogram_cards = vec![sample_card(0), sample_card(1)];
        monogram_cards[0].has_cover = false;
        monogram_cards[0].initial = game_monogram("Baldur's Gate 3").into();
        monogram_cards[0].initial_len = 3;
        monogram_cards[1].has_cover = false;
        monogram_cards[1].initial = game_monogram("Battle.net").into();
        monogram_cards[1].initial_len = 2;
        assert_eq!(monogram_cards[0].initial.as_str(), "BG3");
        assert_eq!(monogram_cards[1].initial.as_str(), "BN");
        ui.set_cards(ModelRc::new(VecModel::from(monogram_cards)));
        ui.set_selected(0);

        let mut bright_hero = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
        for px in bright_hero.make_mut_slice() {
            *px = slint::Rgb8Pixel::new(40, 120, 210);
        }
        ui.set_current_hero(slint::Image::from_rgb8(bright_hero.clone()));
        ui.set_current_blurred_hero(slint::Image::from_rgb8(bright_hero));
        ui.set_current_has_hero(true);
        ui.set_current_has_logo(false);
        ui.set_current_title("MMMMMMMMMMMM".into());

        // While logo decode is pending, plain-text fallback stays hidden so it never flashes.
        ui.set_current_logo_pending(true);
        advance_ms(16);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let fb_ref = &fb;
        let brand_bright_pending = (540..605)
            .flat_map(|y| (32..320).map(move |x| fb_ref[y * 1360 + x]))
            .filter(|px| px.r > 210 && px.g > 205 && px.b > 195)
            .count();
        assert_eq!(
            brand_bright_pending, 0,
            "expected no text flash while current-logo-pending is true"
        );

        ui.set_current_logo_pending(false);
        advance_ms(16);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let fb_ref = &fb;
        let brand_bright_ready = (540..605)
            .flat_map(|y| (32..320).map(move |x| fb_ref[y * 1360 + x]))
            .filter(|px| px.r > 210 && px.g > 205 && px.b > 195)
            .count();
        assert!(
            brand_bright_ready > 20,
            "expected fallback title once current-logo-pending clears, got {brand_bright_ready}"
        );

        // Artwork side-panel (`mode == 5`) lets hero hue bleed through `#151517bd`
        // once the 280ms slide has settled.
        ui.set_mode(5);
        advance_ms(300);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let panel_px = fb[360 * 1360 + 900];
        assert!(
            panel_px.b > panel_px.r + 20,
            "expected blue hero tint through translucent side-panel, got {panel_px:?}"
        );

        // 17. Cinematic vignette + reading scrims on pure white hero keep center-right bright
        // while darkening top rail-title band and bottom-left metadata pocket; F11 resize buckets cleanly.
        ui.set_mode(0);
        advance_ms(300);
        let mut white_hero = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
        for px in white_hero.make_mut_slice() {
            *px = slint::Rgb8Pixel::new(255, 255, 255);
        }
        ui.set_current_hero(slint::Image::from_rgb8(white_hero.clone()));
        ui.set_current_blurred_hero(slint::Image::from_rgb8(white_hero));
        ui.set_current_has_hero(true);
        ui.set_current_title("A".into());

        let resize_hits = std::rc::Rc::new(std::cell::Cell::new(0u32));
        let resize_hits_c = resize_hits.clone();
        ui.on_viewport_resized(move || {
            resize_hits_c.set(resize_hits_c.get() + 1);
        });

        advance_ms(16);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let focal_px = fb[352 * 1360 + 870];
        let rail_title_band_px = fb[205 * 1360 + 760];
        let bottom_left_bg_px = fb[745 * 1360 + 240];
        let corner_px = fb[8 * 1360 + 1352];
        assert!(
            focal_px.r > 245 && focal_px.g > 245 && focal_px.b > 245,
            "expected center-right focal hero to stay bright, got {focal_px:?}"
        );
        assert!(
            rail_title_band_px.r < 215,
            "expected top scrim to dim y=205 rail-title band, got {rail_title_band_px:?}"
        );
        assert!(
            bottom_left_bg_px.r < 110,
            "expected bottom-left reading pocket to dim white hero strongly, got {bottom_left_bg_px:?}"
        );
        assert!(
            corner_px.r < 120,
            "expected top-right corner dimmed by vignette + top scrim, got {corner_px:?}"
        );

        assert_eq!(super::quantize_viewport(1360, 800, 1.0), (1440, 800, 100));
        assert_eq!(super::quantize_viewport(1380, 800, 1.0), (1440, 800, 100));
        assert_eq!(super::quantize_viewport(3840, 2160, 1.0), (3840, 2160, 100));
        ui.window().set_size(PhysicalSize::new(3840, 2160));
        advance_ms(16);
        assert!(
            resize_hits.get() >= 1,
            "expected viewport-resized callback on F11 / window size change"
        );
        assert_eq!(super::window_viewport_bucket(&ui), (3840, 2160, 100));
    }

    #[test]
    fn filter_bar_overflow_scrolls_drags_and_reveals_active_chip() {
        let _ = slint::platform::set_platform(Box::new(TestPlatform));
        let ui = MainWindow::new().expect("window");
        let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));

        ui.window().set_size(PhysicalSize::new(1360, 800));
        ui.set_cards(ModelRc::new(VecModel::from(
            (0..6).map(sample_card).collect::<Vec<_>>(),
        )));
        ui.set_current_clock("21:30".into());

        let picked = std::rc::Rc::new(std::cell::Cell::new(-1i32));
        let picked_c = picked.clone();
        let ui_weak = ui.as_weak();
        ui.on_pick_filter(move |idx| {
            picked_c.set(idx);
            if let Some(w) = ui_weak.upgrade() {
                w.set_filter_index(idx);
            }
        });

        let mut wide_fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
        let mut redraw_wide = |sw: &MinimalSoftwareWindow| {
            advance_ms(16);
            sw.draw_if_needed(|r| {
                r.render(&mut wide_fb, 1360);
            });
        };

        // 1. Default chips fit in the centered band at 1360px, and the field stays at 220px.
        redraw_wide(&sw);
        assert_eq!(ui.get_search_field_width(), 220.0);
        assert_eq!(ui.get_clamped_filter_scroll(), 0.0);
        assert!(!ui.get_show_filter_left());
        assert!(!ui.get_show_filter_right());

        // The field shrinks linearly from 220px at 1360 down to 140px at 960, and stays at 140 below that.
        ui.window().set_size(PhysicalSize::new(1160, 800));
        redraw_wide(&sw);
        assert_eq!(ui.get_search_field_width(), 180.0);
        ui.window().set_size(PhysicalSize::new(960, 800));
        redraw_wide(&sw);
        assert_eq!(ui.get_search_field_width(), 140.0);
        ui.window().set_size(PhysicalSize::new(760, 800));
        redraw_wide(&sw);
        assert_eq!(ui.get_search_field_width(), 140.0);

        // 2. At the minimum width, extra categories overflow on the right only at the start.
        ui.window().set_size(PhysicalSize::new(960, 800));
        ui.set_extra_filters(ModelRc::new(VecModel::from(
            (0..10)
                .map(|i| SharedString::from(format!("Category {i}")))
                .collect::<Vec<_>>(),
        )));
        let mut narrow_fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 960 * 800];
        let mut redraw_narrow = |sw: &MinimalSoftwareWindow| {
            advance_ms(16);
            sw.draw_if_needed(|r| {
                r.render(&mut narrow_fb, 960);
            });
        };
        redraw_narrow(&sw);
        assert_eq!(ui.get_clamped_filter_scroll(), 0.0);
        assert!(!ui.get_show_filter_left());
        assert!(ui.get_show_filter_right());

        // 3. Wheel outside both bars moves neither filters nor game row.
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(480.0, 460.0),
            delta_x: 0.0,
            delta_y: -80.0,
        });
        redraw_narrow(&sw);
        assert_eq!(ui.get_clamped_filter_scroll(), 0.0);
        assert_eq!(ui.get_scroll_target(), 0.0);

        // 4. Wheel on the chip bar scrolls chips, shows left fade, leaves game row untouched.
        let chip_pos = LogicalPosition::new(480.0, 28.0);
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: chip_pos,
            delta_x: 0.0,
            delta_y: -80.0,
        });
        redraw_narrow(&sw);
        let after_wheel = ui.get_clamped_filter_scroll();
        assert!(
            (after_wheel - 80.0).abs() < 1.0,
            "expected chip bar wheel to advance by 80px, got {after_wheel}"
        );
        assert!(ui.get_show_filter_left());
        assert_eq!(ui.get_scroll_target(), 0.0);

        // 5. Wheel on the game shelf moves only the game row, not the chip bar.
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(480.0, 120.0),
            delta_x: 0.0,
            delta_y: -60.0,
        });
        redraw_narrow(&sw);
        // At 960px the six-card rail only has 72px of travel, so one notch clamps there.
        assert_eq!(ui.get_scroll_target(), -72.0);
        assert!((ui.get_clamped_filter_scroll() - after_wheel).abs() < 0.5);

        // 6. Dragging on the chip bar scrolls without clicking a chip.
        picked.set(-1);
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(520.0, 28.0),
        });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(520.0, 28.0),
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(450.0, 28.0),
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(450.0, 28.0),
            button: PointerEventButton::Left,
        });
        redraw_narrow(&sw);
        let after_drag = ui.get_clamped_filter_scroll();
        assert!(
            after_drag > after_wheel + 40.0,
            "expected drag left to scroll further right: {after_wheel} -> {after_drag}"
        );
        assert_eq!(picked.get(), -1, "drag release must not click a chip");

        // 7. Selecting the last filter brings it completely into view (right fade gone);
        //    selecting filter 0 brings the start back (left fade gone).
        ui.set_filter_index(14);
        redraw_narrow(&sw);
        assert!(ui.get_show_filter_left());
        assert!(!ui.get_show_filter_right());

        ui.set_filter_index(0);
        redraw_narrow(&sw);
        assert_eq!(ui.get_clamped_filter_scroll(), 0.0);
        assert!(!ui.get_show_filter_left());

        // 8. Short press on a visible chip still clicks it.
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(330.0, 28.0),
        });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(330.0, 28.0),
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(330.0, 28.0),
            button: PointerEventButton::Left,
        });
        redraw_narrow(&sw);
        assert!(picked.get() >= 0, "short press should click a chip");

        // 9. Opening search keeps the category band where it is.
        ui.set_filter_index(6);
        redraw_narrow(&sw);
        let before_search = ui.get_clamped_filter_scroll();
        let field_before = ui.get_search_field_width();
        ui.set_search_open(true);
        redraw_narrow(&sw);
        redraw_narrow(&sw);
        assert!(
            (ui.get_clamped_filter_scroll() - before_search).abs() < 0.5,
            "opening search should keep the category scroll ({before_search} -> {})",
            ui.get_clamped_filter_scroll()
        );
        assert_eq!(ui.get_search_field_width(), field_before);

        // 10. Edge chevrons scroll the cut chip into view and do not change the category.
        ui.set_search_open(false);
        ui.set_filter_index(0);
        redraw_narrow(&sw);
        assert_eq!(ui.get_filter_index(), 0);
        assert_eq!(ui.get_clamped_filter_scroll(), 0.0);
        assert!(ui.get_show_filter_right());
        picked.set(-1);
        let right_x = ui.get_filter_nudge_right_x() as f32;
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(right_x, 30.0),
        });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(right_x, 30.0),
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(right_x, 30.0),
            button: PointerEventButton::Left,
        });
        redraw_narrow(&sw);
        let after_right = ui.get_clamped_filter_scroll();
        assert!(
            after_right > 8.0,
            "right chevron should bring the cut chip into view, got {after_right}"
        );
        assert_eq!(ui.get_filter_index(), 0);
        assert_eq!(picked.get(), -1, "chevron click must not select a chip");
        assert!(ui.get_show_filter_left());
        let left_x = ui.get_filter_nudge_left_x() as f32;
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(left_x, 30.0),
        });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(left_x, 30.0),
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(left_x, 30.0),
            button: PointerEventButton::Left,
        });
        redraw_narrow(&sw);
        let after_left = ui.get_clamped_filter_scroll();
        assert!(
            after_left < after_right - 0.5,
            "left chevron should scroll back toward the start: {after_right} -> {after_left}"
        );
        assert_eq!(ui.get_filter_index(), 0);
    }

    fn paint_shelf() {
        let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
        let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
    }

    fn card_ids(ui: &MainWindow) -> Vec<String> {
        let cards = ui.get_cards();
        (0..cards.row_count())
            .filter_map(|row| cards.row_data(row).map(|card| card.id.to_string()))
            .collect()
    }

    fn shelf_rows(ui: &MainWindow) -> Vec<(String, bool)> {
        let shelf = ui.get_shelf();
        (0..shelf.row_count())
            .filter_map(|row| {
                shelf
                    .row_data(row)
                    .map(|tile| (tile.card.id.to_string(), tile.leaving))
            })
            .collect()
    }

    fn row_game(id: &str, title: &str, favorite: bool, category: &str) -> arcana::model::Game {
        arcana::model::Game {
            id: id.into(),
            title: title.into(),
            kind: arcana::model::GameKind::Umu,
            path: String::new(),
            prefix: String::new(),
            proton: String::new(),
            umu_game_id: String::new(),
            launch_arguments: String::new(),
            game_arguments: String::new(),
            pre_launch: String::new(),
            gamemode: false,
            mangohud: false,
            gamescope: false,
            hidden: false,
            favorite,
            categories: if category.is_empty() {
                Vec::new()
            } else {
                vec![category.into()]
            },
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
            playtime_seconds: 0,
            last_session_seconds: 0,
            last_played: String::new(),
        }
    }

    #[test]
    fn row_fade_keeps_departed_tiles_until_the_fade_ends() {
        let _ = slint::platform::set_platform(Box::new(TestPlatform));
        let ui = MainWindow::new().expect("window");
        ui.window().set_size(PhysicalSize::new(1360, 800));
        let library_path = std::env::temp_dir().join(format!(
            "arcana-row-fade-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let state = Arc::new(Mutex::new(AppState {
            library_path: library_path.clone(),
            settings_path: library_path.with_extension("settings.json"),
            settings: arcana::model::AppSettings::default(),
            attempted_auto: HashSet::new(),
            library: arcana::model::Library {
                version: 1,
                games: vec![
                    row_game("amber", "Amber", false, ""),
                    row_game("bolt", "Bolt", true, ""),
                    row_game("cedar", "Cedar", true, "Shooter"),
                    row_game("dune", "Dune", true, ""),
                ],
            },
            filter: LibraryFilter::All,
            search: String::new(),
            categories: Vec::new(),
            selected: 0,
            visible_ids: Vec::new(),
            live: HashMap::new(),
            launching: None,
            confirm_stop_for: None,
            protons: Vec::new(),
            tools: discover_tools(),
            fullscreen: false,
            lang: "en",
            loader: DetailLoader::new(),
            vis_async: VisualsAsync::new(),
            visuals: None,
        }));

        publish(&ui, &state);
        paint_shelf();
        advance_ms(0);
        assert!(!ui.get_row_slide(), "the first row appears at once");
        assert_eq!(card_ids(&ui), vec!["amber", "bolt", "cedar", "dune"]);

        publish(&ui, &state);
        paint_shelf();
        advance_ms(0);
        assert!(!ui.get_row_slide());
        assert!(
            shelf_rows(&ui).iter().all(|(_, leaving)| !leaving),
            "a refresh that keeps the same order marks no tile as leaving: {:?}",
            shelf_rows(&ui)
        );

        ui.set_probe_id("cedar".into());
        apply_search(&ui, &state, "a");
        assert_eq!(card_ids(&ui), vec!["amber", "cedar"]);
        assert_eq!(ui.get_selected(), 0);
        assert!(ui.get_row_slide());
        let departing = shelf_rows(&ui);
        assert!(
            departing
                .iter()
                .any(|(id, leaving)| id == "dune" && *leaving),
            "dune stays on the shelf while it fades, got {departing:?}"
        );
        assert!(
            departing
                .iter()
                .any(|(id, leaving)| id == "bolt" && *leaving),
            "bolt stays on the shelf while it fades, got {departing:?}"
        );
        assert!(departing
            .iter()
            .any(|(id, leaving)| id == "cedar" && !*leaving));

        paint_shelf();
        advance_ms(0);
        advance_ms(32);
        let cedar_x = ui.get_probe_x();
        assert!(
            cedar_x > 16.0 && cedar_x < 130.0,
            "cedar should be sliding toward its new place, got {cedar_x}"
        );
        ui.set_probe_id("dune".into());
        advance_ms(16);
        let mid = ui.get_probe_presence();
        assert!(
            mid > 0.05 && mid < 0.95,
            "dune should still be fading, got {mid}"
        );

        apply_search(&ui, &state, "d");
        assert_eq!(card_ids(&ui), vec!["cedar", "dune"]);
        assert_eq!(selected_card_id(&ui), "cedar");
        assert!(
            shelf_rows(&ui)
                .iter()
                .any(|(id, leaving)| id == "dune" && !*leaving),
            "dune comes back before the fade finishes: {:?}",
            shelf_rows(&ui)
        );
        paint_shelf();
        advance_ms(0);
        let returned = ui.get_probe_presence();
        assert!(
            returned > 0.02 && returned < 0.98,
            "dune should resume from its current opacity, got {returned} after {mid}"
        );

        advance_ms(240);
        paint_shelf();
        assert!(!ui.get_row_slide(), "the shelf rests once the fade is over");
        assert!(
            shelf_rows(&ui).iter().all(|(_, leaving)| !leaving),
            "departed tiles are gone after the fade: {:?}",
            shelf_rows(&ui)
        );

        apply_search(&ui, &state, "");
        advance_ms(240);
        paint_shelf();
        assert_eq!(selected_card_id(&ui), "cedar");
        apply_filter(&ui, &state, 5);
        assert_eq!(selected_card_id(&ui), "cedar");
        apply_filter(&ui, &state, 4);
        assert_eq!(selected_card_id(&ui), "amber");
        apply_filter(&ui, &state, 1);
        assert_eq!(selected_card_id(&ui), "bolt");
        toggle_favorite(&ui, &state);
        assert_eq!(
            selected_card_id(&ui),
            "cedar",
            "unfavoriting the selected game selects the next one, cards {:?}",
            card_ids(&ui)
        );

        apply_search(&ui, &state, "");
        advance_ms(240);
        paint_shelf();
        apply_search(&ui, &state, "zzz");
        assert!(card_ids(&ui).is_empty());
        assert!(ui.get_row_slide());
        paint_shelf();
        advance_ms(0);
        advance_ms(90);
        let hero = ui.get_hero_live();
        assert!(
            hero > 0.02 && hero < 0.98,
            "the selected cover fades out when nothing matches, got {hero}"
        );
        advance_ms(240);
        paint_shelf();
        assert!(
            ui.get_hero_live() < 0.02,
            "the selected cover is gone once the empty fade finishes"
        );
        let _ = std::fs::remove_file(&library_path);
    }

    #[test]
    fn focus_chrome_uses_cream_instead_of_the_accent() {
        let _ = slint::platform::set_platform(Box::new(TestPlatform));
        let ui = MainWindow::new().expect("window");
        ui.window().set_size(PhysicalSize::new(1360, 800));
        let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
        let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
        let cream = |px: slint::Rgb8Pixel| {
            px.r > 220
                && px.g > 210
                && px.b > 190
                && px.r as i16 >= px.g as i16
                && px.r as i16 - px.b as i16 > 8
        };

        ui.set_search_open(true);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let resting = fb[14 * 1360 + 222];
        assert!(
            !cream(resting),
            "an open field without the keyboard keeps its faint border, got {resting:?}"
        );

        let field = LogicalPosition::new(222.0, 30.0);
        ui.window().dispatch_event(WindowEvent::PointerMoved { position: field });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: field,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: field,
            button: PointerEventButton::Left,
        });
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        for (name, x, y) in [
            ("top", 222usize, 14usize),
            ("bottom", 222, 45),
            ("left", 112, 28),
            ("right", 331, 28),
        ] {
            let px = fb[y * 1360 + x];
            assert!(
                cream(px),
                "the {name} side of a focused field is cream, got {px:?}"
            );
        }
        let inside = fb[30 * 1360 + 222];
        assert!(
            !cream(inside),
            "the field fill stays dark inside the border, got {inside:?}"
        );

        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: "z".into() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: "z".into() });
        assert_eq!(ui.get_search_text().as_str(), "z");
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let clear_mark = (16..44).any(|y| {
            (290..328).any(|x| {
                let px = fb[y * 1360 + x];
                px.r > 200 && px.g > 200 && px.b > 200
            })
        });
        assert!(
            clear_mark,
            "a focused field with text keeps its clear mark"
        );

        ui.set_protons(ModelRc::new(VecModel::from(vec![
            "Alpha".into(),
            "Beta".into(),
        ])));
        ui.set_mode(1);
        ui.set_edit_gamemode(true);
        advance_ms(200);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let switched_on = fb.clone();
        ui.set_edit_gamemode(false);
        advance_ms(200);
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let mut lost = 0usize;
        for (on, off) in switched_on.iter().zip(fb.iter()) {
            if cream(*on) && !cream(*off) {
                lost += 1;
            }
        }
        assert!(
            (200..1200).contains(&lost),
            "a switch that is on is a cream pill, cream pixels lost when it turns off: {lost}"
        );

        let mut rail_top = 800usize;
        let mut rail_bottom = 0usize;
        let mut rail_left = 1360usize;
        let mut rail_right = 0usize;
        for y in 0..800 {
            for x in 0..1360 {
                if cream(switched_on[y * 1360 + x]) && !cream(fb[y * 1360 + x]) {
                    rail_top = rail_top.min(y);
                    rail_bottom = rail_bottom.max(y);
                    rail_left = rail_left.min(x);
                    rail_right = rail_right.max(x);
                }
            }
        }
        let rail_width = rail_right.saturating_sub(rail_left);
        assert!(
            rail_width < 56,
            "the rail stays a short pill, width {rail_width}"
        );
        let knob_inside = (rail_top..=rail_bottom).any(|y| {
            (rail_left..=rail_right).any(|x| {
                let px = switched_on[y * 1360 + x];
                px.r < 50 && px.g < 50 && px.b < 50
            })
        });
        assert!(
            knob_inside,
            "the dark knob stays inside the cream rail"
        );
        let menu = LogicalPosition::new(rail_left as f32 + 24.0, rail_top as f32 - 50.0);
        ui.window().dispatch_event(WindowEvent::PointerMoved { position: menu });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: menu,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: menu,
            button: PointerEventButton::Left,
        });
        sw.draw_if_needed(|renderer| {
            renderer.render(&mut fb, 1360);
        });
        let menu_cream = (0..800).any(|y| {
            (0..1360).any(|x| {
                let px = fb[y * 1360 + x];
                cream(px) && !cream(switched_on[y * 1360 + x])
            })
        });
        assert!(
            menu_cream,
            "the proton menu takes a cream contour when it has the keyboard, click {menu:?} rail {rail_left},{rail_top}"
        );
        assert_eq!(ui.get_edit_proton_index(), 0);
    }

    fn selected_card_id(ui: &MainWindow) -> String {
        let cards = ui.get_cards();
        let index = ui.get_selected().max(0) as usize;
        cards
            .row_data(index)
            .map(|card| card.id.to_string())
            .unwrap_or_default()
    }
}
