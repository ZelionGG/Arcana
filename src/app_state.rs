use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slint::{ModelRc, SharedString, VecModel};

use arcana::launch::ToolPaths;
use arcana::model::{AppSettings, ArtMode, Game, GameKind, LibraryFilter};
use arcana::wallpaper::{ArtCandidate, CurrentArtPaths, PreparedArt, RawPixels};

pub(crate) const NOTICE_PROTON: i32 = 1;
pub(crate) const NOTICE_UMU: i32 = 2;
pub(crate) const NOTICE_START: i32 = 3;
pub(crate) const NOTICE_SHORTCUT: i32 = 4;
pub(crate) const NOTICE_MISSING: i32 = 5;
pub(crate) const NOTICE_SHORTCUT_FAIL: i32 = 6;
pub(crate) const NOTICE_NEED_FILE: i32 = 7;
pub(crate) const NOTICE_PREFIX: i32 = 8;
pub(crate) const NOTICE_DUPLICATE: i32 = 9;
pub(crate) const NOTICE_NEED_STEAM: i32 = 10;
pub(crate) const NOTICE_INSTALL: i32 = 11;
pub(crate) const NOTICE_DOWNLOAD: i32 = 12;
pub(crate) const NOTICE_RUNNING: i32 = 13;
pub(crate) const NOTICE_PREFIX_LEFT: i32 = 14;
pub(crate) const NOTICE_BACKUP: i32 = 15;
pub(crate) const NOTICE_RESTORE: i32 = 16;
pub(crate) const NOTICE_PROTON_KEPT: i32 = 17;
pub(crate) const NOTICE_PATHS: i32 = 18;

pub(crate) const MODE_SHELF: i32 = 0;
pub(crate) const MODE_OPTIONS: i32 = 1;
pub(crate) const MODE_ADD: i32 = 2;
pub(crate) const MODE_SHOTS: i32 = 3;
pub(crate) const MODE_SETTINGS: i32 = 4;
pub(crate) const MODE_VISUALS: i32 = 5;
pub(crate) const MODE_LAUNCHING: i32 = 6;
pub(crate) const STOP_CONFIRM_WINDOW: Duration = Duration::from_secs(3);

pub(crate) const DETAIL_CACHE_LIMIT: usize = 12;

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

#[derive(Clone, PartialEq, Eq)]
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
        let bh = self.bucket_h.load(Ordering::Relaxed).clamp(800, 2160);
        let scale = (self.scale_pct.load(Ordering::Relaxed).max(100) as f32) / 100.0;
        (bw, bh, scale)
    }

    pub(crate) fn scale(&self) -> f32 {
        (self.scale_pct.load(Ordering::Relaxed).max(100) as f32) / 100.0
    }

    pub(crate) fn bucket(&self) -> (u32, u32) {
        (
            self.bucket_w.load(Ordering::Relaxed).clamp(1280, 3840),
            self.bucket_h.load(Ordering::Relaxed).clamp(800, 2160),
        )
    }

    pub(crate) fn set_tasks(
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
    pub(crate) pgid: Option<i32>,
    pub(crate) pre_pgid: Option<i32>,
    pub(crate) prev_last_played: String,
    pub(crate) cancelled: bool,
}

#[derive(Clone)]
pub(crate) struct LaunchOverlay {
    pub(crate) id: String,
    pub(crate) is_steam: bool,
    pub(crate) shown_at: Instant,
    pub(crate) prefix: String,
    pub(crate) exe_path: String,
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
    pub(crate) previous_mode: i32,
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

pub(crate) struct AppState {
    pub(crate) library_path: PathBuf,
    pub(crate) settings_path: PathBuf,
    pub(crate) settings: AppSettings,
    pub(crate) attempted_auto: HashSet<(String, String, bool)>,
    pub(crate) loading_art: HashSet<String>,
    pub(crate) library: arcana::model::Library,
    pub(crate) filter: LibraryFilter,
    pub(crate) search: String,
    pub(crate) categories: Vec<String>,
    pub(crate) selected: usize,
    pub(crate) visible_ids: Vec<String>,
    pub(crate) live: HashMap<String, LiveSession>,
    pub(crate) steam_client: Option<u32>,
    pub(crate) launching: Option<LaunchOverlay>,
    pub(crate) confirm_stop_for: Option<(String, Instant)>,
    pub(crate) protons: Vec<String>,
    pub(crate) tools: ToolPaths,
    pub(crate) fullscreen: bool,
    /// The startup fullscreen setting still has to be applied the first time
    /// the window is shown. F11 owns the session after that.
    pub(crate) fullscreen_pending: bool,
    /// Hidden for `auto_close_on_launch`. Show during the session clears it so
    /// the window does not come back, and so a no-tray quit does not fire.
    pub(crate) hide_on_launch: bool,
    pub(crate) lang: &'static str,
    pub(crate) loader: Arc<DetailLoader>,
    pub(crate) vis_async: Arc<VisualsAsync>,
    pub(crate) visuals: Option<VisualsSession>,
    pub(crate) steam_picks: SteamPicks,
    pub(crate) install: Option<InstallSlot>,
    pub(crate) gpu_slots: Vec<String>,
    pub(crate) proton_rows: Vec<arcana::proton_manager::ReleaseRow>,
    pub(crate) proton_cancel: Option<Arc<AtomicBool>>,
    pub(crate) onboarding: OnboardingState,
    pub(crate) hidden_unlocked: bool,
    pub(crate) hidden_unlocked_at: Option<Instant>,
    pub(crate) hidden_pin_pending: HiddenPinPending,
    pub(crate) hidden_pin_tries: arcana::hidden_pin::PinTries,
}

#[derive(Clone, Default)]
pub(crate) enum HiddenPinPending {
    #[default]
    None,
    EnterFilter(i32),
    SettingsClear {
        leave: bool,
    },
    SettingsSetup {
        first: String,
        replacing: bool,
    },
    SettingsChange,
}

pub(crate) fn note_session(game: &mut Game, elapsed: u64) {
    if game.kind != GameKind::Steam {
        game.playtime_seconds += elapsed;
    }
    game.last_session_seconds = elapsed;
    game.last_played = now_stamp();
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

pub(crate) fn selected_id(state: &AppState) -> Option<String> {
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
