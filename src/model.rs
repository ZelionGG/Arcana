use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameKind {
    Umu,
    Steam,
    Native,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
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
            auto_close_on_launch: false,
            quit_steam_on_close: true,
            system_tray: false,
            start_minimized: false,
            start_fullscreen: false,
            startup_game: StartupGame::First,
            startup_category: StartupCategory::All,
            last_selected_id: String::new(),
            onboarding_done: false,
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
        if self.kind == GameKind::Steam {
            return false;
        }
        !PathBuf::from(&self.path).is_file()
    }
}

pub fn slugify(title: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in title.trim().chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
            dash = false;
        } else if (ch == '-' || ch.is_whitespace()) && !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
    }
    if out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "game".into()
    } else {
        out
    }
}

pub fn unique_id(base: &str, existing: &HashSet<String>) -> String {
    if !existing.contains(base) {
        return base.to_string();
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base}-{n}");
        if !existing.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

pub fn category_names(games: &[Game]) -> Vec<String> {
    let mut names = Vec::new();
    for game in games {
        for category in &game.categories {
            if !names.iter().any(|known| known == category) {
                names.push(category.clone());
            }
        }
    }
    names.sort();
    names
}

const RECENT_SECS: u64 = 30 * 24 * 60 * 60;

pub fn visible_games<'a>(
    games: &'a [Game],
    filter: &LibraryFilter,
    now_unix: u64,
) -> Vec<&'a Game> {
    let mut rows: Vec<&Game> = games
        .iter()
        .filter(|game| match filter {
            LibraryFilter::Hidden => game.hidden,
            LibraryFilter::Favorites => game.favorite && !game.hidden,
            LibraryFilter::RecentlyPlayed => {
                !game.hidden
                    && played_stamp(&game.last_played)
                        .is_some_and(|stamp| now_unix.saturating_sub(stamp) < RECENT_SECS)
            }
            LibraryFilter::All => !game.hidden,
            LibraryFilter::Uncategorized => !game.hidden && game.categories.is_empty(),
            LibraryFilter::Category(name) => {
                !game.hidden && game.categories.iter().any(|c| c == name)
            }
        })
        .collect();
    if matches!(filter, LibraryFilter::RecentlyPlayed) {
        rows.sort_by(|left, right| {
            let left_at = played_stamp(&left.last_played).unwrap_or(0);
            let right_at = played_stamp(&right.last_played).unwrap_or(0);
            right_at.cmp(&left_at)
        });
    }
    rows
}

pub fn search_games<'a>(games: &'a [Game], query: &str) -> Vec<&'a Game> {
    let needle = fold_search(query.trim());
    if needle.is_empty() {
        return Vec::new();
    }
    games
        .iter()
        .filter(|game| !game.hidden && fold_search(&game.title).contains(&needle))
        .collect()
}

pub fn row_games<'a>(
    games: &'a [Game],
    filter: &LibraryFilter,
    query: &str,
    now_unix: u64,
) -> Vec<&'a Game> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        visible_games(games, filter, now_unix)
    } else {
        search_games(games, trimmed)
    }
}

/// Chip index used by the shelf. Hidden stays at 3, so user categories start at 5.
pub fn filter_chip_index(filter: &LibraryFilter, categories: &[String]) -> i32 {
    match filter {
        LibraryFilter::All => 0,
        LibraryFilter::Favorites => 1,
        LibraryFilter::RecentlyPlayed => 2,
        LibraryFilter::Hidden => 3,
        LibraryFilter::Uncategorized => 4,
        LibraryFilter::Category(name) => categories
            .iter()
            .position(|known| known == name)
            .map(|pos| 5 + pos as i32)
            .unwrap_or(0),
    }
}

/// Filter and hero index for a fresh process. An empty category stays open.
/// A missing category falls back to All, then the hero rule still applies.
pub fn startup_focus(
    games: &[Game],
    settings: &AppSettings,
    now_unix: u64,
) -> (LibraryFilter, usize) {
    let filter = startup_filter(&settings.startup_category, games);
    let row = row_games(games, &filter, "", now_unix);
    if row.is_empty() {
        return (filter, 0);
    }
    let index = match settings.startup_game {
        StartupGame::First => 0,
        StartupGame::LastPlayed => newest_played_index(&row),
        StartupGame::LastSelected => row
            .iter()
            .position(|game| game.id == settings.last_selected_id)
            .unwrap_or(0),
    };
    (filter, index)
}

fn startup_filter(category: &StartupCategory, games: &[Game]) -> LibraryFilter {
    match category {
        StartupCategory::All => LibraryFilter::All,
        StartupCategory::Favorites => LibraryFilter::Favorites,
        StartupCategory::RecentlyPlayed => LibraryFilter::RecentlyPlayed,
        StartupCategory::Uncategorized => LibraryFilter::Uncategorized,
        StartupCategory::Category(name) => {
            if category_names(games).iter().any(|known| known == name) {
                LibraryFilter::Category(name.clone())
            } else {
                LibraryFilter::All
            }
        }
    }
}

/// Lowest index wins when two stamps are equal, so a stable recent row stays put.
fn newest_played_index(row: &[&Game]) -> usize {
    let mut best: Option<(usize, u64)> = None;
    for (index, game) in row.iter().enumerate() {
        let Some(stamp) = played_stamp(&game.last_played) else {
            continue;
        };
        if best.is_none_or(|(_, best_stamp)| stamp > best_stamp) {
            best = Some((index, stamp));
        }
    }
    best.map(|(index, _)| index).unwrap_or(0)
}

fn played_stamp(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || matches!(trimmed, "0" | "False" | "false" | "None" | "none") {
        return None;
    }
    trimmed
        .parse::<u64>()
        .ok()
        .filter(|&secs| secs > 0)
        .or_else(|| parse_iso_unix(trimmed))
}

fn fold_search(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        for lower in ch.to_lowercase() {
            out.push(fold_latin(lower));
        }
    }
    out
}

fn fold_latin(ch: char) -> char {
    match ch {
        'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => 'o',
        'ř' => 'r',
        'ś' | 'š' => 's',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ž' | 'ż' => 'z',
        other => other,
    }
}

pub fn format_total(seconds: u64) -> String {
    if seconds < 60 {
        return format!("{seconds} s");
    }
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    if hours == 0 {
        format!("{minutes} min")
    } else {
        format!("{hours} h {minutes:02}")
    }
}

pub fn format_session(seconds: u64, live: bool) -> String {
    if seconds == 0 && !live {
        return "—".into();
    }
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if hours == 0 {
        format!("{minutes}:{secs:02}")
    } else {
        format!("{hours}:{minutes:02}:{secs:02}")
    }
}

pub fn format_last_played(raw: &str, now_unix: u64, lang: &str) -> String {
    let Some(stamp) = played_stamp(raw) else {
        return "—".into();
    };
    let elapsed = now_unix.saturating_sub(stamp);
    let fr = lang == "fr";
    if elapsed < 60 {
        return if fr {
            "À l'instant".into()
        } else {
            "Just now".into()
        };
    }
    if elapsed < 3600 {
        let mins = elapsed / 60;
        return if fr {
            format!("Il y a {mins} min")
        } else {
            format!("{mins}m ago")
        };
    }
    if elapsed < 86_400 {
        let hours = elapsed / 3600;
        return if fr {
            format!("Il y a {hours} h")
        } else {
            format!("{hours}h ago")
        };
    }
    if elapsed < 86_400 * 30 {
        let days = elapsed / 86_400;
        return if fr {
            format!("Il y a {days} j")
        } else {
            format!("{days}d ago")
        };
    }
    if elapsed < 86_400 * 365 {
        let months = (elapsed / (86_400 * 30)).max(1);
        return if fr {
            format!("Il y a {months} mois")
        } else {
            format!("{months}mo ago")
        };
    }
    let years = (elapsed / (86_400 * 365)).max(1);
    if fr {
        format!("Il y a {years} a")
    } else {
        format!("{years}y ago")
    }
}

fn parse_iso_unix(raw: &str) -> Option<u64> {
    let bytes = raw.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = raw.get(0..4)?.parse().ok()?;
    let month: i64 = raw.get(5..7)?.parse().ok()?;
    let day: i64 = raw.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (hour, minute, second) = if bytes.len() >= 19 {
        (
            raw.get(11..13)
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0),
            raw.get(14..16)
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0),
            raw.get(17..19)
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0),
        )
    } else {
        (0, 0, 0)
    };
    let y_adj = year - i64::from(month <= 2);
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + hour * 3600 + minute * 60 + second;
    (secs > 0).then_some(secs as u64)
}

pub fn umu_game_id(gameid: &str) -> String {
    let crc = crc32fast::hash(gameid.as_bytes());
    format!("umu-faugus{crc:08x}")
}

pub fn game_id_from_arguments(arguments: &str) -> Option<String> {
    for token in split_words(arguments) {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        if key == "GAMEID" && !value.is_empty() {
            return Some(value.trim_matches('"').trim_matches('\'').to_string());
        }
    }
    None
}

pub fn split_words(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        match quote {
            Some(mark) if ch == mark => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

pub fn game_monogram(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return "?".into();
    }

    let main_part = trimmed
        .split_once(':')
        .map(|(head, _)| head)
        .unwrap_or(trimmed);
    let main_part = [" - ", " – ", " — "]
        .iter()
        .find_map(|sep| main_part.split_once(sep).map(|(head, _)| head))
        .unwrap_or(main_part)
        .trim();
    let source = if main_part.is_empty() {
        trimmed
    } else {
        main_part
    };

    // Normalize apostrophes and strip French elisions / English possessives before tokenizing.
    let normalized = source.replace(['’', '‘', '`'], "'");
    let mut raw_tokens: Vec<String> = Vec::new();
    for piece in normalized.split(|ch: char| !ch.is_alphanumeric() && ch != '\'') {
        let mut word = piece.trim_matches('\'');
        if word.is_empty() {
            continue;
        }
        for prefix in ["l'", "L'", "d'", "D'"] {
            if let Some(rest) = word.strip_prefix(prefix) {
                if !rest.is_empty() {
                    word = rest;
                    break;
                }
            }
        }
        for suffix in ["'s", "'S", "'t", "'T"] {
            if let Some(stem) = word.strip_suffix(suffix) {
                if !stem.is_empty() {
                    word = stem;
                    break;
                }
            }
        }
        for sub in word.split('\'') {
            if !sub.is_empty() {
                split_camel_into(sub, &mut raw_tokens);
            }
        }
    }

    if raw_tokens.is_empty() {
        return trimmed
            .chars()
            .find(|c| !c.is_whitespace())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".into());
    }

    // Short all-uppercase acronym (e.g. "EA", "GTA", "UF") stays intact up to 3 chars.
    if raw_tokens.len() == 1 {
        let only = &raw_tokens[0];
        let char_count = only.chars().count();
        let all_upper = only.chars().all(|c| c.is_uppercase() || c.is_ascii_digit());
        if all_upper && (2..=3).contains(&char_count) && only.chars().any(|c| c.is_alphabetic()) {
            return only.clone();
        }
        return only
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".into());
    }

    const STOP_WORDS: &[&str] = &[
        "the", "a", "an", "of", "and", "in", "on", "to", "for", "at", "by", "le", "la", "les",
        "un", "une", "de", "du", "des", "et", "au", "aux", "en",
    ];
    let filtered: Vec<&str> = raw_tokens
        .iter()
        .map(String::as_str)
        .filter(|tok| !STOP_WORDS.contains(&tok.to_ascii_lowercase().as_str()))
        .collect();
    let tokens: Vec<&str> = if filtered.is_empty() {
        raw_tokens.iter().map(String::as_str).collect()
    } else {
        filtered
    };

    let mut out = String::new();
    for (idx, &tok) in tokens.iter().take(3).enumerate() {
        if idx > 0 {
            if let Some(digit) = sequel_token_char(tok) {
                out.push(digit);
                continue;
            }
        }
        if let Some(ch) = tok.chars().next() {
            for up in ch.to_uppercase() {
                if out.chars().count() < 3 {
                    out.push(up);
                }
            }
        }
        if out.chars().count() >= 3 {
            break;
        }
    }

    if out.is_empty() {
        "?".into()
    } else {
        out
    }
}

fn split_camel_into(word: &str, out: &mut Vec<String>) {
    let chars: Vec<char> = word.chars().collect();
    if chars.is_empty() {
        return;
    }
    let mut start = 0usize;
    for i in 1..chars.len() {
        let prev = chars[i - 1];
        let curr = chars[i];
        let next_is_lower = chars.get(i + 1).is_some_and(|c| c.is_lowercase());
        let boundary = (prev.is_lowercase() && curr.is_uppercase())
            || (prev.is_alphabetic() && curr.is_ascii_digit())
            || (prev.is_ascii_digit() && curr.is_alphabetic())
            || (prev.is_uppercase() && curr.is_uppercase() && next_is_lower && i > start + 1);
        if boundary {
            out.push(chars[start..i].iter().collect());
            start = i;
        }
    }
    out.push(chars[start..].iter().collect());
}

fn sequel_token_char(tok: &str) -> Option<char> {
    if tok.len() == 1 && tok.as_bytes()[0].is_ascii_digit() {
        return tok.chars().next();
    }
    match tok.to_ascii_uppercase().as_str() {
        "II" => Some('2'),
        "III" => Some('3'),
        "IV" => Some('4'),
        "V" => Some('5'),
        "VI" => Some('6'),
        "VII" => Some('7'),
        "VIII" => Some('8'),
        "IX" => Some('9'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_matches_faugus_titles() {
        assert_eq!(slugify("Battle.net"), "battlenet");
        assert_eq!(slugify("The Sims 4"), "the-sims-4");
        assert_eq!(slugify("  "), "game");
    }

    #[test]
    fn unique_id_appends_a_number() {
        let existing = HashSet::from(["battlenet".into()]);
        assert_eq!(unique_id("battlenet", &existing), "battlenet-2");
        assert_eq!(unique_id("fresh", &existing), "fresh");
    }

    #[test]
    fn umu_ids_match_faugus_crc32() {
        assert_eq!(umu_game_id("example-game"), "umu-faugus9f8d4bb1");
        assert_eq!(umu_game_id("battlenet"), "umu-faugus5dd8f7d6");
        assert_eq!(umu_game_id("amazon-games"), "umu-faugus58bb5459");
    }

    #[test]
    fn explicit_gameid_in_arguments_wins() {
        assert_eq!(
            game_id_from_arguments("PROTON_LOG=1 GAMEID=umu-123 other"),
            Some("umu-123".into())
        );
        assert_eq!(game_id_from_arguments("PROTON_ENABLE_WAYLAND=0"), None);
    }

    #[test]
    fn hidden_games_stay_out_of_the_main_row() {
        let games = vec![
            sample("a", false, vec![]),
            sample("b", true, vec!["Special".into()]),
        ];
        let all = visible_games(&games, &LibraryFilter::All, 0);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "a");
        let hidden = visible_games(&games, &LibraryFilter::Hidden, 0);
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].id, "b");
    }

    #[test]
    fn favorites_keep_library_order_and_skip_hidden_games() {
        let mut games = vec![
            sample("a", false, vec![]),
            sample("b", true, vec!["Special".into()]),
            sample("c", false, vec!["RPG".into()]),
            sample("d", false, vec![]),
        ];
        games[0].favorite = true;
        games[1].favorite = true;
        games[3].favorite = true;

        let favorites = visible_games(&games, &LibraryFilter::Favorites, 0);
        assert_eq!(
            favorites
                .iter()
                .map(|game| game.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "d"]
        );

        let all = visible_games(&games, &LibraryFilter::All, 0);
        assert_eq!(
            all.iter().map(|game| game.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "c", "d"]
        );

        let hidden = visible_games(&games, &LibraryFilter::Hidden, 0);
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].id, "b");
        assert!(hidden[0].favorite);

        let rpg = visible_games(&games, &LibraryFilter::Category("RPG".into()), 0);
        assert_eq!(rpg.len(), 1);
        assert!(!rpg[0].favorite);
    }

    #[test]
    fn missing_favorite_field_defaults_to_false() {
        let mut game = sample("a", false, vec![]);
        game.favorite = true;
        let mut value = serde_json::to_value(&game).unwrap();
        value.as_object_mut().unwrap().remove("favorite");
        let loaded: Game = serde_json::from_value(value).unwrap();
        assert!(!loaded.favorite);
    }

    #[test]
    fn recently_played_is_the_last_thirty_days_newest_first() {
        let now = 1_700_000_000;
        let mut games = vec![
            sample("older", false, vec![]),
            sample("hidden-new", true, vec![]),
            sample("newest", false, vec![]),
            sample("same", false, vec![]),
            sample("never", false, vec![]),
            sample("edge", false, vec![]),
        ];
        games[0].last_played = (now - 3 * 86_400).to_string();
        games[1].last_played = (now - 60).to_string();
        games[2].last_played = (now - 60).to_string();
        games[3].last_played = (now - 60).to_string();
        games[5].last_played = (now - 30 * 24 * 60 * 60).to_string();

        let recent = visible_games(&games, &LibraryFilter::RecentlyPlayed, now);
        assert_eq!(
            recent
                .iter()
                .map(|game| game.id.as_str())
                .collect::<Vec<_>>(),
            vec!["newest", "same", "older"]
        );
    }

    #[test]
    fn search_folds_case_and_accents_and_skips_hidden_games() {
        let mut games = vec![
            sample("poke", false, vec![]),
            sample("hidden", true, vec![]),
            sample("doom", false, vec![]),
        ];
        games[0].title = "Pokémon".into();
        games[1].title = "Pokémon Snap".into();
        games[2].title = "DOOM".into();

        let found = search_games(&games, "  pokemon  ");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "poke");

        let doom = search_games(&games, "doom");
        assert_eq!(doom.len(), 1);
        assert_eq!(doom[0].id, "doom");
        assert!(search_games(&games, "   ").is_empty());
    }

    #[test]
    fn last_played_formats_unix_and_iso_timestamps() {
        let now = 1_767_279_600; // 2026-01-01T15:00:00Z
        assert_eq!(format_last_played("", now, "fr"), "—");
        assert_eq!(format_last_played("False", now, "en"), "—");
        assert_eq!(
            format_last_played(&(now - 10).to_string(), now, "fr"),
            "À l'instant"
        );
        assert_eq!(
            format_last_played(&(now - 15 * 3600).to_string(), now, "en"),
            "15h ago"
        );
        assert_eq!(
            format_last_played(&(now - 15 * 3600).to_string(), now, "fr"),
            "Il y a 15 h"
        );
        assert_eq!(
            format_last_played("2026-01-01T00:00:00", now, "en"),
            "15h ago"
        );
        assert_eq!(
            format_last_played(&(now - 3 * 86_400).to_string(), now, "fr"),
            "Il y a 3 j"
        );
    }

    #[test]
    fn monogram_builds_clean_one_to_three_char_abbreviations() {
        assert_eq!(game_monogram("Doom"), "D");
        assert_eq!(game_monogram("Bully"), "B");
        assert_eq!(game_monogram("EA"), "EA");
        assert_eq!(game_monogram("Battle.net"), "BN");
        assert_eq!(game_monogram("StarCraft"), "SC");
        assert_eq!(game_monogram("Elden Ring"), "ER");
        assert_eq!(game_monogram("Assassin's Creed"), "AC");
        assert_eq!(game_monogram("Baldur's Gate 3"), "BG3");
        assert_eq!(game_monogram("Dark Souls III"), "DS3");
        assert_eq!(game_monogram("Final Fantasy VII"), "FF7");
        assert_eq!(game_monogram("Counter-Strike 2"), "CS2");
        assert_eq!(game_monogram("The Witcher 3: Wild Hunt"), "W3");
        assert_eq!(game_monogram("Bully: Scholarship Edition"), "B");
        assert_eq!(game_monogram("Grand Theft Auto V"), "GTA");
        assert_eq!(game_monogram("   "), "?");
    }

    fn startup_settings(game: StartupGame, category: StartupCategory, id: &str) -> AppSettings {
        AppSettings {
            startup_game: game,
            startup_category: category,
            last_selected_id: id.into(),
            ..AppSettings::default()
        }
    }

    #[test]
    fn missing_startup_fields_keep_the_first_tile_of_all() {
        let loaded: AppSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(loaded.startup_game, StartupGame::First);
        assert_eq!(loaded.startup_category, StartupCategory::All);
        assert!(loaded.last_selected_id.is_empty());
        let saved = serde_json::to_value(StartupCategory::Category("RPG".into())).unwrap();
        assert_eq!(saved, serde_json::json!({"category": "RPG"}));
    }

    #[test]
    fn startup_opens_on_the_chosen_hero_inside_the_category() {
        let now = 1_700_000_000;
        let mut games = vec![
            sample("first", false, vec![]),
            sample("tie-a", false, vec!["RPG".into()]),
            sample("tie-b", false, vec!["RPG".into()]),
            sample("old", false, vec![]),
            sample("hidden-new", true, vec![]),
            sample("never", false, vec![]),
        ];
        games[1].favorite = true;
        games[1].last_played = (now - 60).to_string();
        games[2].last_played = (now - 60).to_string();
        games[3].last_played = (now - 40 * 24 * 60 * 60).to_string();
        games[4].favorite = true;
        games[4].last_played = (now - 10).to_string();

        let first = startup_settings(StartupGame::First, StartupCategory::All, "");
        assert_eq!(startup_focus(&games, &first, now), (LibraryFilter::All, 0));

        let played = startup_settings(StartupGame::LastPlayed, StartupCategory::All, "");
        assert_eq!(
            startup_focus(&games, &played, now),
            (LibraryFilter::All, 1),
            "the earlier tie wins, and a hidden newer game stays out"
        );

        let old_only = {
            let mut quiet = games.clone();
            quiet[1].last_played.clear();
            quiet[2].last_played.clear();
            quiet
        };
        assert_eq!(
            startup_focus(&old_only, &played, now),
            (LibraryFilter::All, 3),
            "last played ignores the 30 day window"
        );

        let selected = startup_settings(StartupGame::LastSelected, StartupCategory::All, "never");
        assert_eq!(
            startup_focus(&games, &selected, now),
            (LibraryFilter::All, 4)
        );
        let missing = startup_settings(StartupGame::LastSelected, StartupCategory::All, "gone");
        assert_eq!(
            startup_focus(&games, &missing, now),
            (LibraryFilter::All, 0)
        );

        let favorite = startup_settings(StartupGame::LastPlayed, StartupCategory::Favorites, "");
        assert_eq!(
            startup_focus(&games, &favorite, now),
            (LibraryFilter::Favorites, 0)
        );
        let outside =
            startup_settings(StartupGame::LastSelected, StartupCategory::Favorites, "old");
        assert_eq!(
            startup_focus(&games, &outside, now),
            (LibraryFilter::Favorites, 0)
        );

        let recent = startup_settings(StartupGame::First, StartupCategory::RecentlyPlayed, "");
        assert_eq!(
            startup_focus(&games, &recent, now),
            (LibraryFilter::RecentlyPlayed, 0)
        );
        assert_eq!(
            row_games(&games, &LibraryFilter::RecentlyPlayed, "", now)[0].id,
            "tie-a"
        );

        let rpg = startup_settings(
            StartupGame::LastSelected,
            StartupCategory::Category("RPG".into()),
            "tie-b",
        );
        assert_eq!(
            startup_focus(&games, &rpg, now),
            (LibraryFilter::Category("RPG".into()), 1)
        );

        let empty = startup_settings(
            StartupGame::LastSelected,
            StartupCategory::Category("Missing".into()),
            "old",
        );
        let no_favorites = vec![sample("only", false, vec![])];
        assert_eq!(
            startup_focus(
                &no_favorites,
                &startup_settings(StartupGame::LastPlayed, StartupCategory::Favorites, "only"),
                now,
            ),
            (LibraryFilter::Favorites, 0)
        );
        assert_eq!(
            startup_focus(&games, &empty, now),
            (LibraryFilter::All, 3),
            "a deleted category falls back to All, then the hero rule"
        );

        let names = category_names(&games);
        assert_eq!(
            filter_chip_index(&LibraryFilter::Category("RPG".into()), &names),
            5
        );
        assert_eq!(
            StartupCategory::Category("RPG".into()).as_combo_index(&names),
            4
        );
        assert_eq!(
            StartupCategory::from_combo_index(4, &names),
            StartupCategory::Category("RPG".into())
        );
        assert_eq!(
            StartupCategory::Category("Gone".into()).as_combo_index(&names),
            0
        );
    }

    fn sample(id: &str, hidden: bool, categories: Vec<String>) -> Game {
        Game {
            id: id.into(),
            title: id.into(),
            kind: GameKind::Umu,
            path: format!("/tmp/{id}.exe"),
            prefix: format!("/tmp/{id}"),
            proton: "Proton-CachyOS Latest".into(),
            umu_game_id: "umu-faugus00000000".into(),
            launch_arguments: String::new(),
            game_arguments: String::new(),
            pre_launch: String::new(),
            gamemode: false,
            mangohud: false,
            gamescope: false,
            hidden,
            favorite: false,
            categories,
            cover: String::new(),
            banner: String::new(),
            icon: String::new(),
            logo: String::new(),
            cover_mode: ArtMode::Auto,
            banner_mode: ArtMode::Auto,
            logo_mode: ArtMode::Auto,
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

    #[test]
    fn shot_row_puts_trailers_first_and_keeps_four() {
        let dir = std::env::temp_dir().join(format!("arcana-shot-row-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let poster = dir.join("poster.jpg");
        std::fs::write(&poster, b"poster").unwrap();
        let mut game = sample("id", false, Vec::new());
        game.trailers = vec![crate::model::Trailer {
            poster: poster.to_string_lossy().into_owned(),
            url: "https://cdn.akamai.steamstatic.com/steam/apps/1/movie_max.mp4".into(),
        }];
        game.screenshots = vec!["a".into(), "b".into(), "c".into(), "d".into()];
        let row = crate::model::shot_row(&game);
        assert_eq!(row.len(), 4);
        assert!(row[0].1);
        assert_eq!(row[0].0, poster.to_string_lossy());
        assert!(!row[1].1);
        assert_eq!(row[3].0, "c");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
