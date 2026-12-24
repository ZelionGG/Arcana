use std::cell::{Ref, RefCell, RefMut};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slint::{ModelRc, SharedString, VecModel};

use arcana::import;
use arcana::launch::ToolPaths;
use arcana::model::{AppSettings, ArtMode, Game, GameKind, Library, LibraryFilter};
use arcana::wallpaper::{ArtCandidate, CurrentArtPaths, IconAccent, PreparedArt, RawPixels};

use crate::{AppMode, MainWindow, NoticeKind, ShelfTile};

pub(crate) const STOP_CONFIRM_WINDOW: Duration = Duration::from_secs(3);

pub(crate) const GAME_VIEWPORT: (u32, u32) = (1280, 720);

#[derive(Clone)]
pub(crate) enum SendPixelBuf {
    Rgb(slint::SharedPixelBuffer<slint::Rgb8Pixel>),
    Rgba(slint::SharedPixelBuffer<slint::Rgba8Pixel>),
}

impl SendPixelBuf {
    pub(crate) fn from_raw(raw: RawPixels) -> Self {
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

    pub(crate) fn into_image(self) -> slint::Image {
        match self {
            Self::Rgb(buf) => slint::Image::from_rgb8(buf),
            Self::Rgba(buf) => slint::Image::from_rgba8(buf),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AssetFingerprint {
    pub(crate) id: String,
    pub(crate) banner: String,
    pub(crate) logo: String,
    pub(crate) shots: Vec<(String, bool)>,
}

impl AssetFingerprint {
    pub(crate) fn is_empty(&self) -> bool {
        self.banner.is_empty() && self.logo.is_empty() && self.shots.is_empty()
    }
}

#[derive(Clone)]
pub(crate) struct CachedDetail {
    pub(crate) fp: AssetFingerprint,
    pub(crate) bucket: (u32, u32),
    pub(crate) hero: slint::Image,
    pub(crate) blurred_hero: slint::Image,
    pub(crate) has_hero: bool,
    pub(crate) logo: slint::Image,
    pub(crate) has_logo: bool,
    pub(crate) shots: Vec<slint::Image>,
    pub(crate) shot_videos: Vec<bool>,
}

#[derive(Clone)]
pub(crate) struct DecodedDetail {
    pub(crate) fp: AssetFingerprint,
    pub(crate) bucket: (u32, u32),
    pub(crate) hero: Option<SendPixelBuf>,
    pub(crate) blurred_hero: Option<SendPixelBuf>,
    pub(crate) logo: Option<SendPixelBuf>,
    pub(crate) shots: Vec<SendPixelBuf>,
    pub(crate) shot_videos: Vec<bool>,
}

#[derive(Default)]
pub(crate) struct DetailQueue {
    pub(crate) primary: Option<(u64, AssetFingerprint, bool)>,
    pub(crate) prefetch: Vec<AssetFingerprint>,
    pub(crate) banners: Vec<String>,
}

pub(crate) struct DetailLoader {
    pub(crate) generation: AtomicU64,
    pub(crate) scale_pct: AtomicU32,
    pub(crate) bucket_w: AtomicU32,
    pub(crate) bucket_h: AtomicU32,
    pub(crate) queue: Mutex<DetailQueue>,
    pub(crate) cv: Condvar,
}

impl DetailLoader {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            generation: AtomicU64::new(0),
            scale_pct: AtomicU32::new(100),
            bucket_w: AtomicU32::new(1440),
            bucket_h: AtomicU32::new(800),
            queue: Mutex::new(DetailQueue::default()),
            cv: Condvar::new(),
        })
    }

    pub(crate) fn set_viewport(&self, bw: u32, bh: u32, pct: u32) -> (bool, bool) {
        let pct = pct.max(100);
        let old_pct = self.scale_pct.swap(pct, Ordering::Relaxed);
        let old_w = self.bucket_w.swap(bw, Ordering::Relaxed);
        let old_h = self.bucket_h.swap(bh, Ordering::Relaxed);
        (old_w != bw || old_h != bh, old_pct != pct)
    }

    pub(crate) fn viewport(&self) -> (u32, u32, f32) {
        let bw = self.bucket_w.load(Ordering::Relaxed).clamp(1280, 3840);
        let bh = self
            .bucket_h
            .load(Ordering::Relaxed)
            .clamp(GAME_VIEWPORT.1, 2160);
        let scale = (self.scale_pct.load(Ordering::Relaxed).max(100) as f32) / 100.0;
        (bw, bh, scale)
    }

    pub(crate) fn scale(&self) -> f32 {
        (self.scale_pct.load(Ordering::Relaxed).max(100) as f32) / 100.0
    }

    pub(crate) fn bucket(&self) -> (u32, u32) {
        (
            self.bucket_w.load(Ordering::Relaxed).clamp(1280, 3840),
            self.bucket_h
                .load(Ordering::Relaxed)
                .clamp(GAME_VIEWPORT.1, 2160),
        )
    }

    pub(crate) fn set_tasks(
        &self,
        primary: Option<(AssetFingerprint, bool)>,
        prefetch: Vec<AssetFingerprint>,
    ) {
        let mut q = self.queue.lock().expect("detail queue");
        let gen_id = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        q.primary = primary.map(|(fp, coalesce)| (gen_id, fp, coalesce));
        q.prefetch = prefetch;
        self.cv.notify_all();
    }

    // A neighbor can become the selection between any two decoding steps.
    // Only adopt the next navigation request for this exact artwork and size.
    pub(crate) fn promote(
        &self,
        fp: &AssetFingerprint,
        viewport: (u32, u32, f32),
        generation: u64,
    ) -> Option<u64> {
        let mut q = self.queue.lock().expect("detail queue");
        let (next, requested, navigation) = q.primary.as_ref()?;
        if *navigation && *next == generation + 1 && requested == fp && self.viewport() == viewport
        {
            return q.primary.take().map(|(id, _, _)| id);
        }
        None
    }

    pub(crate) fn prioritize_prefetch(&self, fp: AssetFingerprint) {
        let mut q = self.queue.lock().expect("detail queue");
        if q.primary.as_ref().is_some_and(|(_, cur, _)| cur == &fp) {
            return;
        }
        q.prefetch.retain(|other| other != &fp);
        q.prefetch.insert(0, fp);
        self.cv.notify_all();
    }

    pub(crate) fn enqueue_prefetch(&self, extra: Vec<AssetFingerprint>) {
        if extra.is_empty() {
            return;
        }
        let mut q = self.queue.lock().expect("detail queue");
        let mut added = false;
        for fp in extra {
            let queued = q.prefetch.iter().any(|known| known == &fp)
                || q.primary.as_ref().is_some_and(|(_, cur, _)| cur == &fp);
            if queued {
                continue;
            }
            q.prefetch.push(fp);
            added = true;
        }
        if added {
            self.cv.notify_all();
        }
    }
}

#[derive(Clone)]
pub(crate) enum SlotDecision {
    KeepOriginal(ArtMode),
    Auto(Option<ArtCandidate>),
    Custom(ArtCandidate),
    None,
}

pub(crate) struct VisualsAsync {
    pub(crate) search_gen: AtomicU64,
    pub(crate) preview_gen: [AtomicU64; 3],
}

impl VisualsAsync {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            search_gen: AtomicU64::new(0),
            preview_gen: [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
        })
    }

    pub(crate) fn cancel_all(&self) {
        self.search_gen.fetch_add(1, Ordering::SeqCst);
        for g in &self.preview_gen {
            g.fetch_add(1, Ordering::SeqCst);
        }
    }
}

pub(crate) struct VisualsSession {
    pub(crate) is_add: bool,
    pub(crate) target_game_id: Option<String>,
    pub(crate) app_id_hint: Option<String>,
    pub(crate) original_title: String,
    pub(crate) current_paths: CurrentArtPaths,
    pub(crate) tab: usize,
    pub(crate) source_filter: i32,
    pub(crate) decisions: [SlotDecision; 3],
    pub(crate) manual_locked: [bool; 3],
    pub(crate) settled_hd: [Option<(String, PreparedArt)>; 3],
    pub(crate) art_query_linked: bool,
    pub(crate) art_query_searched: String,
    pub(crate) art_query_mirroring: bool,
}

#[derive(Clone)]
pub(crate) struct LoadedCandUi {
    pub(crate) cand: ArtCandidate,
    pub(crate) thumb: slint::Image,
}

pub(crate) struct LiveSession {
    pub(crate) started: Instant,
    pub(crate) launched_at: u64,
    pub(crate) pgid: Option<i32>,
    pub(crate) pre_pgid: Option<i32>,
    pub(crate) prev_last_played: String,
    pub(crate) cancelled: bool,
}

#[derive(Clone)]
pub(crate) struct LaunchOverlay {
    pub(crate) id: String,
    pub(crate) is_steam: bool,
    pub(crate) is_epic: bool,
    pub(crate) shown_at: Instant,
    pub(crate) prefix: String,
    pub(crate) exe_path: String,
    pub(crate) log_path: Option<PathBuf>,
}

#[derive(Clone)]
pub(crate) struct SteamRow {
    pub(crate) app_id: String,
    pub(crate) name: String,
    pub(crate) mark: String,
    pub(crate) icon: Option<PathBuf>,
}

#[derive(Default)]
pub(crate) struct SteamPicks {
    pub(crate) games: Vec<SteamRow>,
    pub(crate) shown: Vec<usize>,
    pub(crate) chosen: Option<usize>,
    pub(crate) filter: String,
}

pub(crate) struct InstallSlot {
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) pgid: Arc<Mutex<Option<i32>>>,
    pub(crate) source: i32,
    pub(crate) previous_mode: AppMode,
}

#[derive(Default)]
pub(crate) struct OnboardingState {
    pub(crate) active: bool,
    pub(crate) finishing: bool,
    pub(crate) step: i32,
    pub(crate) faugus_entries: Vec<arcana::import::FaugusEntry>,
    pub(crate) faugus_checked: Vec<bool>,
    pub(crate) faugus_mode: i32,
    pub(crate) faugus_query: String,
    pub(crate) steam_installed: Vec<arcana::steam_library::InstalledGame>,
    pub(crate) steam_candidates: Vec<arcana::steam_library::InstalledGame>,
    pub(crate) steam_checked: Vec<bool>,
    pub(crate) steam_query: String,
    pub(crate) proton_cancel: Option<Arc<AtomicBool>>,
}

pub(crate) type CachedCoverEntry = (slint::Image, bool, Option<IconAccent>);

/// Minimal state shared between the UI thread and background worker threads.
pub(crate) struct SharedState {
    pub(crate) library_path: PathBuf,
    pub(crate) saved_library: Library,
    pub(crate) settings_path: PathBuf,
    pub(crate) settings: AppSettings,
    pub(crate) attempted_auto: HashSet<(String, String, bool)>,
    pub(crate) loading_art: HashSet<String>,
    pub(crate) library: arcana::model::Library,
    pub(crate) live: HashMap<String, LiveSession>,
    pub(crate) steam_client: Option<u32>,
    pub(crate) launching: Option<LaunchOverlay>,
    pub(crate) protons: Vec<String>,
    pub(crate) tools: ToolPaths,
    pub(crate) lang: &'static str,
    pub(crate) loader: Arc<DetailLoader>,
    pub(crate) vis_async: Arc<VisualsAsync>,
    pub(crate) install: Option<InstallSlot>,
    pub(crate) proton_cancel: Option<Arc<AtomicBool>>,
}

/// UI-thread image and model caches (formerly scattered across 5 thread_local! blocks).
#[derive(Default)]
pub(crate) struct UiCaches {
    pub(crate) art_budget: crate::renderer::ArtBudget,
    pub(crate) shelf_model: Option<Rc<VecModel<ShelfTile>>>,
    pub(crate) shelf_gen: u32,
    pub(crate) shown_hero_key: Option<String>,
    pub(crate) browsing_backwards: bool,
    pub(crate) cover_paths: Vec<String>,
    pub(crate) cover_rows: HashSet<usize>,
    pub(crate) cover_cache: HashMap<String, CachedCoverEntry>,
    pub(crate) detail_lru: VecDeque<CachedDetail>,
    pub(crate) visuals_thumbs: [Vec<LoadedCandUi>; 3],
    pub(crate) steam_icons: Vec<(String, slint::Image)>,
}

/// Single-threaded UI state living exclusively on the Slint UI thread.
pub(crate) struct UiState {
    pub(crate) filter: LibraryFilter,
    pub(crate) search: String,
    pub(crate) categories: Vec<String>,
    pub(crate) selected: usize,
    pub(crate) visible_ids: Vec<String>,
    pub(crate) confirm_stop_for: Option<(String, Instant)>,
    pub(crate) fullscreen: bool,
    /// The startup fullscreen setting still has to be applied the first time
    /// the window is shown. F11 owns the session after that.
    pub(crate) fullscreen_pending: bool,
    pub(crate) changelog_pending: bool,
    /// Hidden for `auto_close_on_launch`. Show during the session clears it so
    /// the window does not come back, and so a no-tray quit does not fire.
    pub(crate) hide_on_launch: bool,
    pub(crate) visuals: Option<VisualsSession>,
    pub(crate) steam_picks: SteamPicks,
    pub(crate) gpu_slots: Vec<String>,
    pub(crate) after_archive: Vec<Box<dyn FnOnce()>>,
    pub(crate) restore_archive: Option<PathBuf>,
    pub(crate) proton_rows: Vec<arcana::proton_manager::ReleaseRow>,
    pub(crate) onboarding: OnboardingState,
    pub(crate) hidden_unlocked: bool,
    pub(crate) hidden_unlocked_at: Option<Instant>,
    pub(crate) hidden_pin_pending: HiddenPinPending,
    pub(crate) hidden_pin_tries: arcana::hidden_pin::PinTries,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            filter: LibraryFilter::All,
            search: String::new(),
            categories: Vec::new(),
            selected: 0,
            visible_ids: Vec::new(),
            confirm_stop_for: None,
            fullscreen: false,
            fullscreen_pending: false,
            changelog_pending: false,
            hide_on_launch: false,
            visuals: None,
            steam_picks: SteamPicks::default(),
            gpu_slots: Vec::new(),
            after_archive: Vec::new(),
            restore_archive: None,
            proton_rows: Vec::new(),
            onboarding: OnboardingState::default(),
            hidden_unlocked: false,
            hidden_unlocked_at: None,
            hidden_pin_pending: HiddenPinPending::None,
            hidden_pin_tries: arcana::hidden_pin::PinTries::default(),
        }
    }
}

/// UI-thread handle pairing single-threaded `UiState` with thread-safe `SharedState`.
#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) ui: Rc<RefCell<UiState>>,
    pub(crate) shared: Arc<Mutex<SharedState>>,
}

impl AppState {
    pub(crate) fn new(ui: UiState, shared: SharedState) -> Self {
        let ui = Rc::new(RefCell::new(ui));
        let caches = Rc::new(RefCell::new(UiCaches::default()));
        install_ui_thread_state(ui.clone(), caches);
        Self {
            ui,
            shared: Arc::new(Mutex::new(shared)),
        }
    }

    pub(crate) fn ui(&self) -> Ref<'_, UiState> {
        self.ui.borrow()
    }

    pub(crate) fn ui_mut(&self) -> RefMut<'_, UiState> {
        self.ui.borrow_mut()
    }

    pub(crate) fn shared(&self) -> MutexGuard<'_, SharedState> {
        self.shared.lock().expect("shared state")
    }
}

type ActiveUi = (Rc<RefCell<UiState>>, Rc<RefCell<UiCaches>>);

thread_local! {
    static ACTIVE_UI: RefCell<Option<ActiveUi>> = const { RefCell::new(None) };
}

pub(crate) fn install_ui_thread_state(ui: Rc<RefCell<UiState>>, caches: Rc<RefCell<UiCaches>>) {
    ACTIVE_UI.with(|slot| {
        *slot.borrow_mut() = Some((ui, caches));
    });
}

fn active_ui_pair() -> (Rc<RefCell<UiState>>, Rc<RefCell<UiCaches>>) {
    ACTIVE_UI.with(|slot| {
        slot.borrow()
            .clone()
            .expect("ui thread state is not installed")
    })
}

pub(crate) fn with_ui_caches<R>(f: impl FnOnce(&mut UiCaches) -> R) -> R {
    let (_, caches) = active_ui_pair();
    let mut guard = caches.borrow_mut();
    f(&mut guard)
}

pub(crate) fn with_app_state(shared: &Arc<Mutex<SharedState>>, f: impl FnOnce(&AppState)) {
    let (ui, _) = active_ui_pair();
    let state = AppState {
        ui,
        shared: shared.clone(),
    };
    f(&state);
}

#[derive(Clone, Default)]
pub(crate) enum HiddenPinPending {
    #[default]
    None,
    EnterFilter(i32),
    ManageHidden,
    DisableHidden,
    SettingsClear {
        leave: bool,
    },
    SettingsSetup {
        first: String,
        replacing: bool,
    },
    SettingsChange,
}

pub(crate) fn save_session(
    path: &Path,
    id: &str,
    elapsed: u64,
    launched_at: u64,
) -> Result<Library, String> {
    import::update_library(path, |latest| {
        if let Some(game) = latest.games.iter_mut().find(|g| g.id == id) {
            note_session(game, elapsed);
            if launched_at > game.last_played.parse::<u64>().unwrap_or(0) {
                game.last_played = launched_at.to_string();
            }
        }
        Ok(())
    })
}

pub(crate) fn note_session(game: &mut Game, elapsed: u64) {
    if game.kind != GameKind::Steam {
        game.playtime_seconds += elapsed;
    }
    game.last_session_seconds = elapsed;
}

pub(crate) fn touch_last_played(library: &mut arcana::model::Library, id: &str) {
    if let Some(game) = library.games.iter_mut().find(|game| game.id == id) {
        game.last_played = now_stamp();
    }
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

pub(crate) fn now_stamp() -> String {
    let secs = now_unix();
    if secs == 0 {
        String::new()
    } else {
        secs.to_string()
    }
}

pub(crate) fn local_clock() -> String {
    let secs = now_unix() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ptr = unsafe { libc::localtime_r(&secs, &mut tm) };
    if ptr.is_null() {
        return String::new();
    }
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

pub(crate) fn selected_id(state: &UiState) -> Option<String> {
    state.visible_ids.get(state.selected).cloned()
}

pub(crate) fn string_model(values: &[String]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        values
            .iter()
            .map(|value| SharedString::from(value.as_str()))
            .collect::<Vec<_>>(),
    ))
}

pub(crate) fn attached_notice_log(log: Option<&Path>) -> SharedString {
    log.filter(|path| path.is_file())
        .map(|path| SharedString::from(path.to_string_lossy().as_ref()))
        .unwrap_or_default()
}

pub(crate) fn set_notice(ui: &MainWindow, kind: NoticeKind, log: Option<&Path>) {
    ui.set_notice_log(attached_notice_log(log));
    ui.set_notice(kind);
}

pub(crate) fn open_external(path: &str) {
    if path.is_empty() {
        return;
    }
    let _ = Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

impl SharedState {
    pub(crate) fn save_library(&mut self) -> Result<(), String> {
        match import::commit_library(&self.library_path, &self.saved_library, &self.library) {
            Ok(saved) => {
                self.library = saved.clone();
                self.saved_library = saved;
                Ok(())
            }
            Err(error) => {
                self.library = self.saved_library.clone();
                Err(error)
            }
        }
    }
}

pub(crate) fn save_library_noticing(ui: &MainWindow, app: &mut SharedState) -> bool {
    if let Err(error) = app.save_library() {
        eprintln!("{error}");
        set_notice(ui, NoticeKind::Save, None);
        return false;
    }
    true
}

pub(crate) fn save_settings_noticing(ui: &MainWindow, path: &Path, settings: &AppSettings) {
    if import::save_settings(path, settings).is_err() {
        set_notice(ui, NoticeKind::Save, None);
    }
}

#[cfg(test)]
mod tests {
    use super::attached_notice_log;
    use std::path::Path;

    #[test]
    fn attached_notice_log_only_if_the_file_exists() {
        assert!(attached_notice_log(None).is_empty());
        assert!(attached_notice_log(Some(Path::new("/no/such/arcana-notice.log"))).is_empty());

        let dir = std::env::temp_dir().join(format!(
            "arcana-notice-log-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("example-game.log");
        std::fs::write(&file, b"log").unwrap();
        assert_eq!(
            attached_notice_log(Some(&file)).as_str(),
            file.to_string_lossy().as_ref()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn promote_only_matching_navigation_once() {
        let loader = super::DetailLoader::new();
        let fp = super::AssetFingerprint {
            id: "next".into(),
            banner: "b".into(),
            logo: String::new(),
            shots: vec![],
        };
        let viewport = loader.viewport();
        loader.set_tasks(Some((fp.clone(), true)), vec![]);
        assert_eq!(loader.promote(&fp, (0, 0, 1.0), 0), None);
        assert_eq!(loader.promote(&fp, viewport, 1), None);
        assert_eq!(loader.promote(&fp, viewport, 0), Some(1));
        assert_eq!(loader.promote(&fp, viewport, 0), None);
        loader.set_tasks(Some((fp.clone(), false)), vec![]);
        assert_eq!(loader.promote(&fp, viewport, 1), None);
    }

    #[test]
    fn enqueue_prefetch_leaves_the_current_hero() {
        use std::sync::atomic::Ordering;

        use super::{AssetFingerprint, DetailLoader};

        let loader = DetailLoader::new();
        let hero = AssetFingerprint {
            id: "shown".into(),
            banner: "/hero.png".into(),
            logo: String::new(),
            shots: Vec::new(),
        };
        let neighbor = AssetFingerprint {
            id: "next".into(),
            banner: "/next.png".into(),
            logo: String::new(),
            shots: Vec::new(),
        };
        let hidden = AssetFingerprint {
            id: "secret".into(),
            banner: "/secret.png".into(),
            logo: String::new(),
            shots: Vec::new(),
        };
        loader.set_tasks(Some((hero.clone(), false)), vec![neighbor.clone()]);
        let generation = loader.generation.load(Ordering::SeqCst);
        loader.enqueue_prefetch(vec![hidden.clone()]);
        let queue = loader.queue.lock().expect("detail queue");
        let primary = queue
            .primary
            .as_ref()
            .map(|(_, fp, coalesce)| (fp.clone(), *coalesce));
        assert_eq!(primary, Some((hero, false)));
        assert_eq!(queue.prefetch, vec![neighbor, hidden]);
        assert_eq!(loader.generation.load(Ordering::SeqCst), generation);
    }

    #[test]
    fn saving_sessions_preserves_newer_launch_dates_favorites_and_steam_totals() {
        use arcana::{
            import,
            model::{GameKind, Library},
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        let mut native = import::new_linux_game(
            "Amber",
            Path::new("/bin/true"),
            "disable-runtime",
            "",
            &Default::default(),
        );
        native.favorite = true;
        let mut steam = native.clone();
        steam.kind = GameKind::Steam;
        steam.id = "steam".into();
        steam.playtime_seconds = 600;
        let mut library = Library::empty();
        library.games = vec![native.clone(), steam];
        import::save_library(&path, &library).unwrap();
        super::save_session(&path, &native.id, 7, 40).unwrap();
        super::save_session(&path, &native.id, 13, 20).unwrap();
        super::save_session(&path, "steam", 5, 30).unwrap();
        let saved = import::load_library(&path).unwrap();
        let native = &saved.games[0];
        assert_eq!(native.playtime_seconds, 20);
        assert_eq!(native.last_session_seconds, 13);
        assert_eq!(native.last_played, "40");
        assert!(native.favorite);
        assert_eq!(saved.games[1].playtime_seconds, 600);
        assert_eq!(saved.games[1].last_session_seconds, 5);
    }
}
