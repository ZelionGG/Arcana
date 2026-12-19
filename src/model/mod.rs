mod filter;
mod format;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use filter::{
    category_names, category_names_with_empty, filter_chip_index, filter_from_chip_index,
    fold_search, row_games, search_games, startup_focus, visible_games, FIXED_FILTER_COUNT,
};
pub use format::{
    format_bytes, format_last_played, format_session, format_total, game_id_from_arguments,
    game_monogram, slugify, split_words, umu_game_id, unique_id,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameKind {
    Umu,
    Steam,
    Native,
    Epic,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtMode {
    #[default]
    Auto,
    Custom,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Trailer {
    pub poster: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Game {
    pub id: String,
    pub title: String,
    pub kind: GameKind,
    pub path: String,
    pub prefix: String,
    pub proton: String,
    pub umu_game_id: String,
    pub launch_arguments: String,
    pub game_arguments: String,
    pub pre_launch: String,
    pub gamemode: bool,
    pub mangohud: bool,
    pub gamescope: bool,
    pub hidden: bool,
    #[serde(default)]
    pub favorite: bool,
    pub categories: Vec<String>,
    pub cover: String,
    pub banner: String,
    pub icon: String,
    #[serde(default)]
    pub logo: String,
    #[serde(default)]
    pub cover_mode: ArtMode,
    #[serde(default)]
    pub banner_mode: ArtMode,
    #[serde(default)]
    pub logo_mode: ArtMode,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub release_year: String,
    #[serde(default)]
    pub screenshots: Vec<String>,
    #[serde(default)]
    pub trailers: Vec<Trailer>,
    #[serde(default)]
    pub trailers_checked: bool,
    pub playtime_seconds: u64,
    #[serde(default)]
    pub last_session_seconds: u64,
    #[serde(default)]
    pub last_played: String,
    #[serde(default = "default_linux_runtime")]
    pub runtime: String,
}

pub fn shot_row(game: &Game) -> Vec<(String, bool)> {
    let mut row = Vec::with_capacity(4);
    for trailer in game.trailers.iter().take(2) {
        if std::path::Path::new(&trailer.poster).is_file() && !trailer.url.is_empty() {
            row.push((trailer.poster.clone(), true));
        }
    }
    for shot in &game.screenshots {
        if row.len() == 4 {
            break;
        }
        row.push((shot.clone(), false));
    }
    row
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameSort {
    #[default]
    Library,
    Title,
    LastPlayed,
    Playtime,
    Year,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterVisibility {
    pub favorites: bool,
    pub recently_played: bool,
    // Legacy "hidden" only controlled the chip and cannot authorize revealing games.
    pub hidden_enabled: bool,
    pub uncategorized: bool,
}

impl Default for FilterVisibility {
    fn default() -> Self {
        Self {
            favorites: true,
            recently_played: true,
            hidden_enabled: true,
            uncategorized: true,
        }
    }
}

impl FilterVisibility {
    pub fn shows(&self, filter: &LibraryFilter) -> bool {
        match filter {
            LibraryFilter::All | LibraryFilter::Category(_) => true,
            LibraryFilter::Favorites => self.favorites,
            LibraryFilter::RecentlyPlayed => self.recently_played,
            LibraryFilter::Hidden => self.hidden_enabled,
            LibraryFilter::Uncategorized => self.uncategorized,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub filter_visibility: FilterVisibility,
    #[serde(default = "default_true")]
    pub check_updates: bool,
    #[serde(default)]
    pub pinned_categories: Vec<String>,
    #[serde(default)]
    pub empty_categories: Vec<String>,
    #[serde(default)]
    pub game_sort: GameSort,
    #[serde(default)]
    pub steamgriddb_api_key: String,
    #[serde(default)]
    pub steamgriddb_nsfw: bool,
    #[serde(default)]
    pub default_prefix: String,
    #[serde(default = "default_proton_name")]
    pub default_proton: String,
    #[serde(default)]
    pub default_gamemode: bool,
    #[serde(default)]
    pub default_mangohud: bool,
    #[serde(default)]
    pub default_gamescope: bool,
    #[serde(default)]
    pub wayland_driver: bool,
    #[serde(default)]
    pub wow64: bool,
    #[serde(default = "default_true")]
    pub umu_auto_update: bool,
    #[serde(default)]
    pub gpu: String,
    #[serde(default)]
    pub global_env: String,
    #[serde(default)]
    pub verbose_logs: bool,
    #[serde(default)]
    pub language: String,
    #[serde(default = "default_true")]
    pub gamepad_navigation: bool,
    #[serde(default)]
    pub keyboard_qwerty: bool,
    #[serde(default = "default_true")]
    pub show_store_badges: bool,
    #[serde(default)]
    pub auto_close_on_launch: bool,
    #[serde(default = "default_true")]
    pub quit_steam_on_close: bool,
    #[serde(default)]
    pub system_tray: bool,
    #[serde(default)]
    pub start_minimized: bool,
    #[serde(default)]
    pub start_fullscreen: bool,
    #[serde(default)]
    pub startup_game: StartupGame,
    #[serde(default)]
    pub startup_category: StartupCategory,
    #[serde(default)]
    pub last_selected_id: String,
    #[serde(default)]
    pub onboarding_done: bool,
    #[serde(default)]
    pub autostart: bool,
    #[serde(default)]
    pub auto_create_shortcuts: bool,
    #[serde(default = "default_preview_volume")]
    pub preview_volume: f32,
    #[serde(default = "default_true")]
    pub preview_muted: bool,
    // -1 is the highest rung, 0 follows the connection, any other value is a height.
    #[serde(default = "default_preview_quality")]
    pub preview_quality: i32,
    #[serde(default)]
    pub hidden_pin: String,
    #[serde(default)]
    pub hidden_relock: HiddenRelock,
    #[serde(default)]
    pub hidden_pin_fails: u8,
    #[serde(default)]
    pub hidden_pin_window: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HiddenRelock {
    #[default]
    LeaveHidden,
    #[serde(rename = "after_5_min")]
    After5Min,
    #[serde(rename = "after_10_min")]
    After10Min,
    #[serde(rename = "after_15_min")]
    After15Min,
    #[serde(rename = "after_1_hour")]
    After1Hour,
    SessionLock,
    UntilQuit,
}

impl HiddenRelock {
    pub fn as_index(self) -> i32 {
        self as i32
    }

    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::After5Min,
            2 => Self::After10Min,
            3 => Self::After15Min,
            4 => Self::After1Hour,
            5 => Self::SessionLock,
            6 => Self::UntilQuit,
            _ => Self::LeaveHidden,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupGame {
    #[default]
    First,
    LastPlayed,
    LastSelected,
}

impl StartupGame {
    pub fn as_index(self) -> i32 {
        match self {
            Self::First => 0,
            Self::LastPlayed => 1,
            Self::LastSelected => 2,
        }
    }

    pub fn from_index(index: i32) -> Self {
        match index {
            1 => Self::LastPlayed,
            2 => Self::LastSelected,
            _ => Self::First,
        }
    }
}

/// Where the shelf opens. A user category is stored by name, never by chip index.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupCategory {
    #[default]
    All,
    Favorites,
    RecentlyPlayed,
    Uncategorized,
    Category(String),
}

impl StartupCategory {
    pub fn as_combo_index(&self, categories: &[String]) -> i32 {
        match self {
            Self::All => 0,
            Self::Favorites => 1,
            Self::RecentlyPlayed => 2,
            Self::Uncategorized => 3,
            Self::Category(name) => categories
                .iter()
                .position(|known| known == name)
                .map(|pos| 4 + pos as i32)
                .unwrap_or(0),
        }
    }

    pub fn from_combo_index(index: i32, categories: &[String]) -> Self {
        match index {
            1 => Self::Favorites,
            2 => Self::RecentlyPlayed,
            3 => Self::Uncategorized,
            n if n >= 4 => categories
                .get((n - 4) as usize)
                .cloned()
                .map(Self::Category)
                .unwrap_or(Self::All),
            _ => Self::All,
        }
    }
}

fn default_preview_volume() -> f32 {
    1.0
}

fn default_preview_quality() -> i32 {
    -1
}

fn default_proton_name() -> String {
    crate::DEFAULT_PROTON.to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            steamgriddb_api_key: String::new(),
            steamgriddb_nsfw: false,
            default_prefix: String::new(),
            default_proton: default_proton_name(),
            default_gamemode: false,
            default_mangohud: false,
            default_gamescope: false,
            wayland_driver: false,
            wow64: false,
            umu_auto_update: true,
            gpu: String::new(),
            global_env: String::new(),
            verbose_logs: false,
            language: String::new(),
            gamepad_navigation: true,
            keyboard_qwerty: false,
            show_store_badges: true,
            auto_close_on_launch: false,
            quit_steam_on_close: true,
            system_tray: false,
            start_minimized: false,
            start_fullscreen: false,
            startup_game: StartupGame::First,
            startup_category: StartupCategory::All,
            last_selected_id: String::new(),
            onboarding_done: false,
            filter_visibility: FilterVisibility::default(),
            pinned_categories: Vec::new(),
            empty_categories: Vec::new(),
            game_sort: GameSort::Library,
            check_updates: true,
            autostart: false,
            auto_create_shortcuts: false,
            preview_volume: default_preview_volume(),
            preview_muted: true,
            preview_quality: default_preview_quality(),
            hidden_pin: String::new(),
            hidden_relock: HiddenRelock::LeaveHidden,
            hidden_pin_fails: 0,
            hidden_pin_window: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Library {
    #[serde(default = "library_version")]
    pub version: u32,
    pub games: Vec<Game>,
}

fn library_version() -> u32 {
    1
}

impl Library {
    pub fn empty() -> Self {
        Self {
            version: 1,
            games: Vec::new(),
        }
    }

    pub fn ids(&self) -> HashSet<String> {
        self.games.iter().map(|game| game.id.clone()).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryFilter {
    All,
    Favorites,
    RecentlyPlayed,
    Hidden,
    Uncategorized,
    Category(String),
}

fn default_linux_runtime() -> String {
    "umu-steamrt4".to_string()
}

pub fn linux_runtimes() -> &'static [&'static str] {
    &[
        "umu-steamrt4",
        "umu-sniper",
        "umu-soldier",
        "umu-scout",
        "disable-runtime",
    ]
}

impl Game {
    pub fn linux_direct(&self) -> bool {
        self.kind == GameKind::Native && self.runtime == "disable-runtime"
    }

    pub fn linux_runtime(&self) -> Option<&str> {
        if self.kind != GameKind::Native || self.linux_direct() {
            return None;
        }
        let runtime = if self.runtime.is_empty() {
            "umu-steamrt4"
        } else {
            self.runtime.as_str()
        };
        Some(runtime)
    }

    pub fn is_locked(&self) -> bool {
        if self.kind == GameKind::Steam || self.kind == GameKind::Epic {
            return false;
        }
        !PathBuf::from(&self.path).is_file()
    }
}
