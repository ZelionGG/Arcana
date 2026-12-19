use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::model::{Game, GameKind, Library};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledGame {
    pub app_id: String,
    pub name: String,
}

pub fn library_icon(app_id: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    if app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    for root in roots {
        for cache in [
            root.join("appcache/librarycache"),
            root.join("steamapps/librarycache"),
        ] {
            for name in [format!("{app_id}_icon.jpg"), format!("{app_id}_icon.png")] {
                let path = cache.join(name);
                if path.is_file() {
                    return Some(path);
                }
            }
            if let Some(path) = icon_in_app_dir(&cache.join(app_id)) {
                return Some(path);
            }
        }
    }
    None
}

fn icon_in_app_dir(dir: &Path) -> Option<PathBuf> {
    for name in ["icon.jpg", "icon.png", "icon.webp"] {
        let path = dir.join(name);
        if path.is_file() {
            return Some(path);
        }
    }

    let mut best: Option<(u64, PathBuf)> = None;
    let mut pending = vec![(dir.to_path_buf(), 0u8)];
    while let Some((folder, depth)) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if depth < 2 {
                    pending.push((path, depth + 1));
                }
                continue;
            }
            if skipped_library_art(&path) {
                continue;
            }
            let Some((width, height)) = image_size(&path) else {
                continue;
            };
            if !square_icon(width, height) {
                continue;
            }
            let area = u64::from(width) * u64::from(height);
            let closer = best.as_ref().is_none_or(|(best_area, _)| area < *best_area);
            if closer {
                best = Some((area, path));
            }
        }
    }
    best.map(|(_, path)| path)
}

fn skipped_library_art(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return true;
    };
    let name = name.to_ascii_lowercase();
    matches!(
        name.as_str(),
        "header.jpg"
            | "header.png"
            | "library_header.jpg"
            | "library_600x900.jpg"
            | "library_capsule.jpg"
            | "library_hero.jpg"
            | "library_hero_blur.jpg"
            | "logo.png"
            | "logo.jpg"
    )
}

fn image_size(path: &Path) -> Option<(u32, u32)> {
    let ext = path.extension().and_then(|ext| ext.to_str())?;
    if !matches!(
        ext,
        "jpg" | "jpeg" | "png" | "webp" | "JPG" | "JPEG" | "PNG" | "WEBP"
    ) {
        return None;
    }
    image::image_dimensions(path).ok()
}

fn square_icon(width: u32, height: u32) -> bool {
    if width < 16 || height < 16 {
        return false;
    }
    let (small, big) = if width < height {
        (width, height)
    } else {
        (height, width)
    };
    big * 5 <= small * 6
}

pub fn steam_roots() -> Vec<PathBuf> {
    let home = crate::paths::home_dir();
    [
        ".steam/steam",
        ".local/share/Steam",
        ".var/app/com.valvesoftware.Steam/.steam/steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ]
    .into_iter()
    .map(|rel| home.join(rel))
    .collect()
}

pub fn installed_on_this_machine() -> Vec<InstalledGame> {
    installed_games(&steam_roots())
}

const STATE_UPDATE_RUNNING: u64 = 256;
const STATE_UPDATE_STARTED: u64 = 1024;
const STATE_RECONFIGURING: u64 = 65536;
const STATE_VALIDATING: u64 = 131072;
const STATE_ADDING_FILES: u64 = 262144;
const STATE_PREALLOCATING: u64 = 524288;
const STATE_DOWNLOADING: u64 = 1048576;
const STATE_STAGING: u64 = 2097152;
const STATE_COMMITTING: u64 = 4194304;
const STATE_UPDATE_STOPPING: u64 = 8388608;

const ACTIVE_UPDATE_MASK: u64 = STATE_UPDATE_RUNNING
    | STATE_UPDATE_STARTED
    | STATE_RECONFIGURING
    | STATE_VALIDATING
    | STATE_ADDING_FILES
    | STATE_PREALLOCATING
    | STATE_DOWNLOADING
    | STATE_STAGING
    | STATE_COMMITTING
    | STATE_UPDATE_STOPPING;

pub fn steam_app_is_updating(app_id: &str) -> bool {
    app_is_updating_in(app_id, &steam_roots())
}

pub fn any_steam_update_running() -> bool {
    any_update_running_in(&steam_roots())
}

fn app_is_updating_in(app_id: &str, steam_roots: &[PathBuf]) -> bool {
    if app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    let manifest = format!("appmanifest_{app_id}.acf");
    for library in library_dirs(steam_roots) {
        let path = library.join("steamapps").join(&manifest);
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        if manifest_update_active(&text) {
            return true;
        }
    }
    false
}

fn any_update_running_in(steam_roots: &[PathBuf]) -> bool {
    for library in library_dirs(steam_roots) {
        let Ok(entries) = std::fs::read_dir(library.join("steamapps")) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(file_name) = name.to_str() else {
                continue;
            };
            let Some(app_id) = file_name
                .strip_prefix("appmanifest_")
                .and_then(|rest| rest.strip_suffix(".acf"))
            else {
                continue;
            };
            if app_id.is_empty() || !app_id.bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            if manifest_update_active(&text) {
                return true;
            }
        }
    }
    false
}

fn manifest_update_active(text: &str) -> bool {
    let Some(flags) = acf_value(text, "StateFlags").and_then(|val| val.trim().parse::<u64>().ok())
    else {
        return false;
    };
    (flags & ACTIVE_UPDATE_MASK) != 0
}

fn library_dirs(steam_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut libraries = Vec::new();
    let mut seen = HashSet::new();
    for root in steam_roots {
        if root.join("steamapps").is_dir() {
            push_library(&mut libraries, &mut seen, root);
        }
        for path in library_paths(&root.join("config/libraryfolders.vdf")) {
            push_library(&mut libraries, &mut seen, &path);
        }
    }
    libraries
}

pub fn install_dir(app_id: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    if app_id.is_empty() || !app_id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    library_dirs(roots).into_iter().find_map(|library| {
        let apps = library.join("steamapps");
        let text = std::fs::read_to_string(apps.join(format!("appmanifest_{app_id}.acf"))).ok()?;
        let name = acf_value(&text, "installdir")?;
        if Path::new(&name).file_name()? != name.as_str() {
            return None;
        }
        let dir = apps.join("common").join(name);
        dir.is_dir().then_some(dir)
    })
}

pub fn installed_games(steam_roots: &[PathBuf]) -> Vec<InstalledGame> {
    let libraries = library_dirs(steam_roots);

    let mut games = Vec::new();
    let mut seen_apps = HashSet::new();
    for library in libraries {
        let apps = library.join("steamapps");
        let entries = match std::fs::read_dir(&apps) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(file_name) = name.to_str() else {
                continue;
            };
            let Some(app_id) = file_name
                .strip_prefix("appmanifest_")
                .and_then(|rest| rest.strip_suffix(".acf"))
            else {
                continue;
            };
            if app_id.is_empty() || !app_id.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if !seen_apps.insert(app_id.to_string()) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            let Some(title) = acf_value(&text, "name") else {
                continue;
            };
            if title.is_empty() || is_tool(&title) {
                continue;
            }
            games.push(InstalledGame {
                app_id: app_id.to_string(),
                name: title,
            });
        }
    }
    games.sort_by_key(|game| game.name.to_lowercase());
    games
}

pub fn is_tool(name: &str) -> bool {
    let lower = name.to_lowercase();
    [
        "proton",
        "steam linux runtime",
        "steamworks common redistributables",
    ]
    .iter()
    .any(|tool| lower.contains(tool))
}

fn push_library(libraries: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, path: &Path) {
    let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if seen.insert(key) {
        libraries.push(path.to_path_buf());
    }
}

fn library_paths(vdf: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(vdf) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    for line in text.lines() {
        if let Some(path) = quoted_value(line, "path") {
            if !path.is_empty() {
                paths.push(PathBuf::from(path));
            }
        }
    }
    paths
}

fn acf_value(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        if let Some(value) = quoted_value(line, key) {
            return Some(value);
        }
    }
    None
}

#[derive(Clone, PartialEq, Eq)]
struct ConfigStamp {
    path: PathBuf,
    mtime_ns: u128,
    len: u64,
}

#[derive(Default)]
pub struct PlaytimeWatch {
    stamp: Option<Vec<ConfigStamp>>,
}

impl PlaytimeWatch {
    pub fn sync(&mut self, library: &mut Library) -> bool {
        let files = localconfig_files(&steam_roots());
        let stamp = config_stamp(&files);
        if self.stamp.as_ref() == Some(&stamp) {
            return false;
        }
        let Some(minutes) = read_playtime(&files) else {
            return false;
        };
        self.stamp = Some(stamp);
        assign_steam_playtime(&mut library.games, &minutes)
    }
}

pub fn apply_steam_playtime(library: &mut Library) -> bool {
    let files = localconfig_files(&steam_roots());
    let Some(minutes) = read_playtime(&files) else {
        return false;
    };
    assign_steam_playtime(&mut library.games, &minutes)
}

#[cfg(test)]
fn playtime_minutes(roots: &[PathBuf]) -> HashMap<String, u64> {
    read_playtime(&localconfig_files(roots)).unwrap_or_default()
}

fn playtime_minutes_from_vdf(text: &str) -> HashMap<String, u64> {
    let mut minutes = HashMap::new();
    let mut stack: Vec<String> = Vec::new();
    let mut pending: Option<String> = None;
    for line in text.lines() {
        if let Some(value) = quoted_value(line, "Playtime") {
            if let Some(app_id) = steam_app_id(&stack) {
                if let Ok(played) = value.parse::<u64>() {
                    minutes.insert(app_id.to_string(), played);
                }
            }
        } else if let Some(name) = lone_quoted(line).or_else(|| key_before_brace(line)) {
            pending = Some(name);
        }
        for byte in line.bytes() {
            match byte {
                b'{' => stack.push(pending.take().unwrap_or_default()),
                b'}' => {
                    pending = None;
                    stack.pop();
                }
                _ => {}
            }
        }
    }
    minutes
}

fn lone_quoted(line: &str) -> Option<String> {
    let line = line.trim();
    if line.len() < 2 || !line.starts_with('"') || !line.ends_with('"') {
        return None;
    }
    let inner = &line[1..line.len() - 1];
    if inner.contains('"') {
        return None;
    }
    Some(inner.to_string())
}

fn key_before_brace(line: &str) -> Option<String> {
    let line = line.trim();
    if !line.starts_with('"') {
        return None;
    }
    let end = line[1..].find('"')? + 1;
    if !line[end + 1..].trim_start().starts_with('{') {
        return None;
    }
    Some(line[1..end].to_string())
}

fn steam_app_id(stack: &[String]) -> Option<&str> {
    if stack.len() < 6 {
        return None;
    }
    let app_id = stack.last()?;
    let ok = stack[stack.len() - 2] == "apps"
        && stack[stack.len() - 3] == "Steam"
        && stack[stack.len() - 4] == "Valve"
        && stack[stack.len() - 5] == "Software"
        && app_id.bytes().all(|byte| byte.is_ascii_digit());
    ok.then_some(app_id.as_str())
}

fn assign_steam_playtime(games: &mut [Game], minutes: &HashMap<String, u64>) -> bool {
    let mut changed = false;
    for game in games {
        if game.kind != GameKind::Steam {
            continue;
        }
        let Some(played) = minutes.get(game.path.trim()) else {
            continue;
        };
        let seconds = played.saturating_mul(60);
        if game.playtime_seconds != seconds {
            game.playtime_seconds = seconds;
            changed = true;
        }
    }
    changed
}

fn localconfig_files(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for root in roots {
        let userdata = root.join("userdata");
        let key = std::fs::canonicalize(&userdata).unwrap_or_else(|_| userdata.clone());
        if !seen.insert(key) {
            continue;
        }
        let Ok(accounts) = std::fs::read_dir(&userdata) else {
            continue;
        };
        for account in accounts.flatten() {
            let Some(name) = account.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if name == "0" || !name.bytes().all(|byte| byte.is_ascii_digit()) {
                continue;
            }
            if !account.path().is_dir() {
                continue;
            }
            let path = account.path().join("config/localconfig.vdf");
            if path.is_file() {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

fn read_playtime(files: &[PathBuf]) -> Option<HashMap<String, u64>> {
    let mut totals = HashMap::new();
    for path in files {
        let bytes = std::fs::read(path).ok()?;
        let text = String::from_utf8_lossy(&bytes);
        for (app_id, minutes) in playtime_minutes_from_vdf(&text) {
            *totals.entry(app_id).or_default() += minutes;
        }
    }
    Some(totals)
}

fn config_stamp(files: &[PathBuf]) -> Vec<ConfigStamp> {
    files
        .iter()
        .map(|path| {
            let meta = std::fs::metadata(path).ok();
            ConfigStamp {
                path: path.clone(),
                mtime_ns: meta.as_ref().map(mtime_ns).unwrap_or(0),
                len: meta.map(|meta| meta.len()).unwrap_or(0),
            }
        })
        .collect()
}

fn mtime_ns(meta: &std::fs::Metadata) -> u128 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}

fn quoted_value(line: &str, key: &str) -> Option<String> {
    let mut quotes = Vec::new();
    let bytes = line.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'"' {
            index += 1;
            continue;
        }
        let start = index + 1;
        let end = line[start..].find('"')? + start;
        quotes.push(&line[start..end]);
        index = end + 1;
    }
    if quotes.first().copied() == Some(key) {
        quotes.get(1).map(|value| (*value).to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn install_folder_uses_the_manifest_directory_inside_common() {
        let root = tempfile::tempdir().unwrap();
        let roots = [root.path().to_owned()];
        let apps = root.path().join("steamapps");
        let game = apps.join("common/Space Game");
        std::fs::create_dir_all(&game).unwrap();
        let manifest = apps.join("appmanifest_42.acf");
        std::fs::write(&manifest, r#""installdir" "Space Game""#).unwrap();
        assert_eq!(install_dir("42", &roots), Some(game));
        assert_eq!(install_dir("99", &roots), None);
        std::fs::write(&manifest, r#""installdir" "..""#).unwrap();
        assert_eq!(install_dir("42", &roots), None);
    }

    #[test]
    fn reads_installed_games_and_skips_tools() {
        let root = std::env::temp_dir().join(format!("arcana-steam-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let steam = root.join("steam");
        std::fs::create_dir_all(steam.join("config")).unwrap();
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        let vdf = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            steam.display().to_string().replace('\\', "/")
        );
        std::fs::write(steam.join("config/libraryfolders.vdf"), vdf).unwrap();
        std::fs::write(
            steam.join("steamapps/appmanifest_570.acf"),
            "\"AppState\"\n{\n\t\"appid\"\t\t\"570\"\n\t\"name\"\t\t\"Dota 2\"\n}\n",
        )
        .unwrap();
        std::fs::write(
            steam.join("steamapps/appmanifest_228980.acf"),
            "\"AppState\"\n{\n\t\"name\"\t\t\"Steamworks Common Redistributables\"\n}\n",
        )
        .unwrap();
        std::fs::write(
            steam.join("steamapps/appmanifest_1628350.acf"),
            "\"AppState\"\n{\n\t\"name\"\t\t\"Proton Experimental\"\n}\n",
        )
        .unwrap();
        std::fs::write(
            steam.join("steamapps/appmanifest_1391110.acf"),
            "\"AppState\"\n{\n\t\"name\"\t\t\"Steam Linux Runtime\"\n}\n",
        )
        .unwrap();

        let games = installed_games(&[steam]);
        assert_eq!(
            games,
            vec![InstalledGame {
                app_id: "570".into(),
                name: "Dota 2".into(),
            }]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn finds_the_square_library_icon() {
        let root = std::env::temp_dir().join(format!("arcana-steam-icon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let classic = root.join("appcache/librarycache");
        let nested = root.join("steamapps/librarycache/730");
        std::fs::create_dir_all(&classic).unwrap();
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(classic.join("570_icon.jpg"), b"icon").unwrap();
        std::fs::write(nested.join("icon.jpg"), b"icon").unwrap();

        let dota = library_icon("570", std::slice::from_ref(&root)).unwrap();
        assert!(dota.ends_with("570_icon.jpg"));
        let cs = library_icon("730", std::slice::from_ref(&root)).unwrap();
        assert!(cs.ends_with("icon.jpg"));
        assert!(library_icon("1", std::slice::from_ref(&root)).is_none());
        assert!(library_icon("../570", std::slice::from_ref(&root)).is_none());

        let astroneer = root.join("appcache/librarycache/361420");
        std::fs::create_dir_all(astroneer.join("deadbeef")).unwrap();
        write_png(astroneer.join("header.png"), 460, 215);
        write_png(astroneer.join("wide.png"), 1920, 620);
        write_png(astroneer.join("deadbeef/icon-square.png"), 256, 256);
        let icon = library_icon("361420", std::slice::from_ref(&root)).unwrap();
        assert!(icon.ends_with("icon-square.png"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_steam_app_playtime_and_ignores_tickets() {
        let text = r#"
            "UserLocalConfigStore"
            {
                "Software"
                {
                    "Valve"
                    {
                        "Steam"
                        {
                            "apps"
                            {
                                "3393110"
                                {
                                    "LastPlayed"		"1794826860"
                                    "Playtime"		"3256"
                                    "Playtime2wks"		"2"
                                }
                                "5"
                                {
                                    "LastPlayed"		"1"
                                }
                            }
                        }
                    }
                }
            }
            "apptickets"
            {
                "3393110"		"3e0000"
            }
            "depots"
            {
                "3393110"
                {
                    "CDN" { "host" { "token" "" } }
                }
            }
        "#;
        let minutes = playtime_minutes_from_vdf(text);
        assert_eq!(minutes.get("3393110").copied(), Some(3256));
        assert!(!minutes.contains_key("5"));
    }

    #[test]
    fn sums_playtime_across_accounts_and_skips_zero() {
        let root = std::env::temp_dir().join(format!("arcana-steam-time-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (account, minutes) in [("111", "10"), ("222", "5"), ("0", "100")] {
            let dir = root.join(format!("userdata/{account}/config"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("localconfig.vdf"), sample_vdf("3393110", minutes)).unwrap();
        }
        let minutes = playtime_minutes(std::slice::from_ref(&root));
        assert_eq!(minutes.get("3393110").copied(), Some(15));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn assigns_minutes_as_seconds_on_steam_games_only() {
        let mut games = vec![
            sample_game(GameKind::Steam, "3393110", 1),
            sample_game(GameKind::Umu, "3393110", 90),
            sample_game(GameKind::Steam, "999", 4),
        ];
        let mut minutes = HashMap::new();
        minutes.insert("3393110".to_string(), 3256);
        assert!(assign_steam_playtime(&mut games, &minutes));
        assert_eq!(games[0].playtime_seconds, 3256 * 60);
        assert_eq!(games[1].playtime_seconds, 90);
        assert_eq!(games[2].playtime_seconds, 4);
        assert!(!assign_steam_playtime(&mut games, &minutes));
    }

    fn sample_vdf(app_id: &str, minutes: &str) -> String {
        format!(
            "\"UserLocalConfigStore\"\n{{\n\"Software\"\n{{\n\"Valve\"\n{{\n\"Steam\"\n{{\n\"apps\"\n{{\n\"{app_id}\"\n{{\n\"Playtime\" \"{minutes}\"\n}}\n}}\n}}\n}}\n}}\n}}\n"
        )
    }

    fn sample_game(kind: GameKind, path: &str, playtime_seconds: u64) -> Game {
        Game {
            id: path.to_string(),
            title: path.to_string(),
            kind,
            path: path.to_string(),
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
            favorite: false,
            categories: Vec::new(),
            cover: String::new(),
            banner: String::new(),
            icon: String::new(),
            logo: String::new(),
            cover_mode: Default::default(),
            banner_mode: Default::default(),
            logo_mode: Default::default(),
            genres: Vec::new(),
            release_year: String::new(),
            screenshots: Vec::new(),
            trailers: Vec::new(),
            trailers_checked: false,
            playtime_seconds,
            last_session_seconds: 0,
            last_played: String::new(),
            runtime: String::new(),
        }
    }

    #[test]
    fn detects_active_steam_updates_without_confusing_running_games() {
        let root = std::env::temp_dir().join(format!("arcana-steam-upd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let steam = root.join("steam");
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();

        // Fully installed (4) and running (4 | 64 = 68) are NOT updates.
        std::fs::write(
            steam.join("steamapps/appmanifest_570.acf"),
            "\"AppState\"\n{\n\t\"appid\"\t\t\"570\"\n\t\"StateFlags\"\t\t\"68\"\n}\n",
        )
        .unwrap();
        assert!(!app_is_updating_in("570", std::slice::from_ref(&steam)));
        assert!(!any_update_running_in(std::slice::from_ref(&steam)));

        // UpdateRequired alone (4 | 2 = 6) is not actively transferring.
        std::fs::write(
            steam.join("steamapps/appmanifest_730.acf"),
            "\"AppState\"\n{\n\t\"appid\"\t\t\"730\"\n\t\"StateFlags\"\t\t\"6\"\n}\n",
        )
        .unwrap();
        assert!(!app_is_updating_in("730", std::slice::from_ref(&steam)));
        assert!(!any_update_running_in(std::slice::from_ref(&steam)));

        // Active update: UpdateRequired (2) | UpdateRunning (256) | UpdateStarted (1024) | Downloading (1048576).
        let active_flags = 2 | 256 | 1024 | 1048576;
        std::fs::write(
            steam.join("steamapps/appmanifest_730.acf"),
            format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"730\"\n\t\"StateFlags\"\t\t\"{active_flags}\"\n}}\n"),
        )
        .unwrap();
        assert!(app_is_updating_in("730", std::slice::from_ref(&steam)));
        assert!(!app_is_updating_in("570", std::slice::from_ref(&steam)));
        assert!(any_update_running_in(std::slice::from_ref(&steam)));

        // Staging / Validating flags also count as active update work.
        assert!(manifest_update_active(
            "\"AppState\"\n{\n\t\"StateFlags\"\t\t\"2097158\"\n}\n"
        ));
        assert!(manifest_update_active(
            "\"AppState\"\n{\n\t\"StateFlags\"\t\t\"131074\"\n}\n"
        ));

        let _ = std::fs::remove_dir_all(&root);
    }

    fn write_png(path: impl AsRef<std::path::Path>, width: u32, height: u32) {
        image::RgbaImage::from_pixel(width, height, image::Rgba([20, 40, 80, 255]))
            .save(path)
            .unwrap();
    }
}
