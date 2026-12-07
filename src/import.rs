use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::model::{
    game_id_from_arguments, slugify, umu_game_id, AppSettings, ArtMode, Game, GameKind, Library,
};
use crate::steam_library::InstalledGame;
use crate::DEFAULT_PROTON;

pub const ONBOARDING_STEP_WELCOME: i32 = 0;
pub const ONBOARDING_STEP_FAUGUS: i32 = 1;
pub const ONBOARDING_STEP_STEAM: i32 = 2;
pub const ONBOARDING_STEP_ENV: i32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaugusEntry {
    pub id: String,
    pub title: String,
    pub kind: GameKind,
    pub steam_app_id: Option<String>,
}

pub fn load_settings(path: &Path) -> AppSettings {
    let Ok(text) = fs::read_to_string(path) else {
        return AppSettings::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_settings(path: &Path, settings: &AppSettings) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(|error| error.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|error| error.to_string())?;
    fs::rename(&tmp, path).map_err(|error| error.to_string())
}

pub fn load_library(path: &Path) -> Result<Library, String> {
    let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&text).map_err(|error| error.to_string())
}

pub fn save_library(path: &Path, library: &Library) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(library).map_err(|error| error.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|error| error.to_string())?;
    fs::rename(&tmp, path).map_err(|error| error.to_string())
}

pub fn load_or_import(
    library_path: &Path,
    faugus_json: &Path,
    artwork_dir: &Path,
) -> Result<Library, String> {
    if library_path.is_file() {
        return load_library(library_path);
    }
    let library = if faugus_json.is_file() {
        import_faugus(faugus_json, artwork_dir)?
    } else {
        Library::empty()
    };
    save_library(library_path, &library)?;
    Ok(library)
}

pub fn import_faugus(games_json: &Path, artwork_dir: &Path) -> Result<Library, String> {
    let games = import_faugus_filtered(games_json, artwork_dir, None)?;
    Ok(Library { version: 1, games })
}

pub fn peek_faugus_games(games_json: &Path) -> Vec<FaugusEntry> {
    let Ok(text) = fs::read_to_string(games_json) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for entry in entries {
        let Some(id) = entry
            .get("gameid")
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let title = entry
            .get("title")
            .and_then(|value| value.as_str())
            .filter(|title| !title.is_empty())
            .unwrap_or(id)
            .to_string();
        let runner = entry
            .get("runner")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        let kind = if runner == "Steam" {
            GameKind::Steam
        } else if runner == "Linux-Native" {
            GameKind::Native
        } else {
            GameKind::Umu
        };
        let steam_app_id = if kind == GameKind::Steam {
            entry
                .get("path")
                .and_then(|value| value.as_str())
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(ToString::to_string)
        } else {
            None
        };
        rows.push(FaugusEntry {
            id: id.to_string(),
            title,
            kind,
            steam_app_id,
        });
    }
    rows
}

pub fn import_faugus_selected(
    games_json: &Path,
    artwork_dir: &Path,
    selected_ids: &HashSet<String>,
) -> Result<Vec<Game>, String> {
    if selected_ids.is_empty() {
        return Ok(Vec::new());
    }
    import_faugus_filtered(games_json, artwork_dir, Some(selected_ids))
}

fn import_faugus_filtered(
    games_json: &Path,
    artwork_dir: &Path,
    selected_ids: Option<&HashSet<String>>,
) -> Result<Vec<Game>, String> {
    let text = fs::read_to_string(games_json).map_err(|error| error.to_string())?;
    let value: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    let entries = value
        .as_array()
        .ok_or_else(|| "games.json n'est pas une liste".to_string())?;
    fs::create_dir_all(artwork_dir).map_err(|error| error.to_string())?;

    let mut games = Vec::new();
    for entry in entries {
        if let Some(allowed) = selected_ids {
            let Some(id) = entry
                .get("gameid")
                .and_then(|value| value.as_str())
                .map(str::trim)
            else {
                continue;
            };
            if !allowed.contains(id) {
                continue;
            }
        }
        if let Some(game) = game_from_faugus(entry, artwork_dir) {
            games.push(game);
        }
    }
    Ok(games)
}

pub fn onboarding_steps(has_faugus: bool, has_steam: bool) -> Vec<i32> {
    let mut steps = Vec::with_capacity(4);
    steps.push(ONBOARDING_STEP_WELCOME);
    if has_faugus {
        steps.push(ONBOARDING_STEP_FAUGUS);
    }
    if has_steam {
        steps.push(ONBOARDING_STEP_STEAM);
    }
    steps.push(ONBOARDING_STEP_ENV);
    steps
}

pub fn filter_steam_candidates(
    installed: &[InstalledGame],
    existing_games: &[Game],
    selected_faugus_steam_ids: &HashSet<String>,
) -> Vec<InstalledGame> {
    installed
        .iter()
        .filter(|game| {
            !steam_taken(existing_games, &game.app_id)
                && !selected_faugus_steam_ids.contains(&game.app_id)
        })
        .cloned()
        .collect()
}

pub fn merge_onboarding_games(
    library: &mut Library,
    faugus_selected: Vec<Game>,
    steam_selected: &[InstalledGame],
) -> usize {
    let mut added = 0;
    for game in faugus_selected {
        if library.games.iter().any(|existing| existing.id == game.id) {
            continue;
        }
        if game.kind == GameKind::Steam && steam_taken(&library.games, &game.path) {
            continue;
        }
        library.games.push(game);
        added += 1;
    }
    for game in steam_selected {
        if steam_taken(&library.games, &game.app_id) {
            continue;
        }
        let ids = library.ids();
        library
            .games
            .push(new_steam_game(&game.name, &game.app_id, &ids));
        added += 1;
    }
    added
}

fn linux_runtime_from(kind: GameKind, entry: &Value) -> String {
    if kind != GameKind::Native {
        return String::new();
    }
    let value = text_field(entry, "runtime");
    if value == "disable-runtime" || truthy(entry.get("disable_umu")) {
        "disable-runtime".to_string()
    } else if value.is_empty() {
        "umu-steamrt4".to_string()
    } else {
        value
    }
}

fn game_from_faugus(entry: &Value, artwork_dir: &Path) -> Option<Game> {
    let id = entry.get("gameid")?.as_str()?.trim();
    if id.is_empty() {
        return None;
    }
    let title = entry
        .get("title")
        .and_then(|value| value.as_str())
        .filter(|title| !title.is_empty())
        .unwrap_or(id)
        .to_string();
    let runner = entry
        .get("runner")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let kind = if runner == "Steam" {
        GameKind::Steam
    } else if runner == "Linux-Native" {
        GameKind::Native
    } else {
        GameKind::Umu
    };
    let path = entry
        .get("path")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let prefix = entry
        .get("prefix")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let launch_arguments = text_field(entry, "launch_arguments");
    let proton = if kind == GameKind::Steam || kind == GameKind::Native {
        String::new()
    } else if runner.is_empty() || runner == "Default" {
        DEFAULT_PROTON.to_string()
    } else {
        runner.to_string()
    };
    let umu_game_id = if kind == GameKind::Steam {
        String::new()
    } else if let Some(explicit) = game_id_from_arguments(&launch_arguments) {
        explicit
    } else {
        umu_game_id(id)
    };

    let cover_src = entry
        .get("cover")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let cover = copy_if_file(Path::new(cover_src), artwork_dir, id, "cover");
    let banner = sibling_named(Path::new(cover_src), "banners", id)
        .map(|path| copy_if_file(&path, artwork_dir, id, "banner"))
        .unwrap_or_default();
    let icon_src = entry
        .get("icon")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let icon = copy_if_file(Path::new(icon_src), artwork_dir, id, "icon");

    Some(Game {
        id: id.to_string(),
        title,
        kind,
        path,
        prefix,
        proton,
        umu_game_id,
        launch_arguments,
        game_arguments: text_field(entry, "game_arguments"),
        pre_launch: text_field(entry, "pre_launch"),
        gamemode: truthy(entry.get("gamemode")),
        mangohud: truthy(entry.get("mangohud")),
        gamescope: false,
        hidden: truthy(entry.get("hidden")),
        favorite: false,
        categories: categories(entry.get("category")),
        cover,
        banner,
        icon,
        logo: String::new(),
        cover_mode: ArtMode::Auto,
        banner_mode: ArtMode::Auto,
        logo_mode: ArtMode::Auto,
        genres: Vec::new(),
        release_year: String::new(),
        screenshots: Vec::new(),
        trailers: Vec::new(),
        trailers_checked: false,
        playtime_seconds: entry.get("playtime").and_then(json_u64).unwrap_or(0),
        last_session_seconds: 0,
        last_played: text_field(entry, "last_played"),
        runtime: linux_runtime_from(kind, entry),
    })
}

pub fn new_game(
    title: &str,
    exe: &Path,
    prefix_root: &Path,
    existing: &std::collections::HashSet<String>,
) -> Game {
    let title = {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            exe.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("Game")
                .to_string()
        } else {
            trimmed.to_string()
        }
    };
    let id = crate::model::unique_id(&slugify(&title), existing);
    let prefix = prefix_root.join(&id);
    fresh_game(
        id,
        title,
        GameKind::Umu,
        exe.to_string_lossy().into_owned(),
        prefix.to_string_lossy().into_owned(),
        String::new(),
        String::new(),
    )
}

pub fn new_steam_game(
    title: &str,
    app_id: &str,
    existing: &std::collections::HashSet<String>,
) -> Game {
    let title = {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            app_id.to_string()
        } else {
            trimmed.to_string()
        }
    };
    let id = crate::model::unique_id(&slugify(&title), existing);
    fresh_game(
        id,
        title,
        GameKind::Steam,
        app_id.to_string(),
        String::new(),
        String::new(),
        String::new(),
    )
}

pub fn new_linux_game(
    title: &str,
    path: &Path,
    runtime: &str,
    existing: &std::collections::HashSet<String>,
) -> Game {
    let title = {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("Game")
                .to_string()
        } else {
            trimmed.to_string()
        }
    };
    let id = crate::model::unique_id(&slugify(&title), existing);
    let mut game = fresh_game(
        id,
        title,
        GameKind::Native,
        path.to_string_lossy().into_owned(),
        String::new(),
        String::new(),
        String::new(),
    );
    game.runtime = if runtime.is_empty() {
        "umu-steamrt4".to_string()
    } else {
        runtime.to_string()
    };
    game
}

pub fn steam_taken(games: &[Game], app_id: &str) -> bool {
    games
        .iter()
        .any(|game| game.kind == GameKind::Steam && game.path == app_id)
}

pub fn new_client_game(
    id_title: &str,
    title: &str,
    exe: &Path,
    prefix: &Path,
    launch_arguments: &str,
    existing: &std::collections::HashSet<String>,
) -> Game {
    let title = {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            id_title.to_string()
        } else {
            trimmed.to_string()
        }
    };
    let id = crate::model::unique_id(&slugify(id_title), existing);
    fresh_game(
        id,
        title,
        GameKind::Umu,
        exe.to_string_lossy().into_owned(),
        prefix.to_string_lossy().into_owned(),
        String::new(),
        launch_arguments.to_string(),
    )
}

fn fresh_game(
    id: String,
    title: String,
    kind: GameKind,
    path: String,
    prefix: String,
    proton: String,
    launch_arguments: String,
) -> Game {
    let umu = if kind == GameKind::Steam {
        String::new()
    } else {
        umu_game_id(&id)
    };
    Game {
        umu_game_id: umu,
        id,
        title,
        kind,
        path,
        prefix,
        proton,
        launch_arguments,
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
        runtime: if kind == GameKind::Native {
            "umu-steamrt4".to_string()
        } else {
            String::new()
        },
    }
}

const APP_ICON_SVG: &[u8] = include_bytes!("../assets/arcana.svg");
const APP_ICON_PNG: &[u8] = include_bytes!("../assets/arcana.png");

pub fn install_app_launcher(data_home: &Path, executable: &Path) -> Result<(), String> {
    write_if_changed(
        &data_home.join("icons/hicolor/scalable/apps/arcana.svg"),
        APP_ICON_SVG,
    )?;
    write_if_changed(
        &data_home.join("icons/hicolor/256x256/apps/arcana.png"),
        APP_ICON_PNG,
    )?;
    let desktop = app_desktop_entry(executable);
    write_if_changed(
        &data_home.join("applications/arcana.desktop"),
        desktop.as_bytes(),
    )
}

fn app_desktop_entry(executable: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Arcana\nComment=Bibliothèque de jeux Linux\nExec={} %f\nIcon=arcana\nTerminal=false\nCategories=Game;\nMimeType=application/x-ms-dos-executable;application/x-msi;application/x-ms-shortcut;\nStartupNotify=true\nStartupWMClass=arcana\n",
        quote_desktop(&executable.to_string_lossy())
    )
}

fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if fs::read(path).ok().as_deref() == Some(bytes) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, bytes).map_err(|error| error.to_string())
}

pub fn shortcut_path(applications_dir: &Path, id: &str) -> PathBuf {
    applications_dir.join(format!("arcana-{}.desktop", sanitize_file_name(id)))
}

pub fn rewrite_shortcut_if_present(
    game: &Game,
    applications_dir: &Path,
    executable: &Path,
) -> Result<bool, String> {
    let destination = shortcut_path(applications_dir, &game.id);
    if !destination.is_file() {
        return Ok(false);
    }
    write_shortcut(game, applications_dir, executable)?;
    Ok(true)
}

pub fn write_shortcut(
    game: &Game,
    applications_dir: &Path,
    executable: &Path,
) -> Result<PathBuf, String> {
    fs::create_dir_all(applications_dir).map_err(|error| error.to_string())?;
    let destination = shortcut_path(applications_dir, &game.id);
    let icon = if !game.icon.is_empty() {
        &game.icon
    } else {
        &game.cover
    };
    let exec = format!(
        "{} --launch {}",
        quote_desktop(&executable.to_string_lossy()),
        quote_desktop(&game.id)
    );
    let mut body = format!(
        "[Desktop Entry]\nType=Application\nName={}\nComment=Arcana\nExec={exec}\nCategories=Game;\nStartupNotify=true\n",
        game.title.replace('\n', " ")
    );
    if !icon.is_empty() {
        body.push_str(&format!("Icon={icon}\n"));
    }
    fs::write(&destination, body).map_err(|error| error.to_string())?;
    Ok(destination)
}

fn quote_desktop(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn sync_autostart(settings: &crate::model::AppSettings) -> Result<(), String> {
    let path = crate::paths::autostart_desktop_path();
    if !settings.autostart {
        if path.is_file() {
            fs::remove_file(&path).map_err(|error| error.to_string())?;
        }
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut exec = quote_desktop(&exe.to_string_lossy());
    if settings.start_minimized && settings.system_tray {
        exec.push_str(" --hidden");
    }
    let body = format!(
        "[Desktop Entry]\nType=Application\nName=Arcana\nExec={exec}\nIcon=arcana\nTerminal=false\nCategories=Game;\nX-GNOME-Autostart-enabled=true\n"
    );
    fs::write(path, body).map_err(|error| error.to_string())
}

fn sanitize_file_name(id: &str) -> String {
    id.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' {
                ch
            } else {
                '-'
            }
        })
        .collect()
}

fn text_field(entry: &Value, key: &str) -> String {
    entry
        .get(key)
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string()
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) => {
            let text = text.trim();
            !text.is_empty() && !matches!(text, "0" | "False" | "false" | "None" | "none")
        }
        Some(Value::Number(number)) => number.as_i64().unwrap_or(0) != 0,
        _ => false,
    }
}

fn categories(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(text)) if !text.is_empty() && text != "False" => vec![text.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str())
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn json_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().map(|number| number.max(0) as u64))
}

fn copy_if_file(source: &Path, artwork_dir: &Path, id: &str, role: &str) -> String {
    if !source.is_file() {
        return String::new();
    }
    let extension = source
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("png");
    let destination = artwork_dir.join(format!("{id}-{role}.{extension}"));
    if fs::copy(source, &destination).is_ok() {
        destination.to_string_lossy().into_owned()
    } else {
        String::new()
    }
}

fn sibling_named(cover: &Path, folder: &str, id: &str) -> Option<PathBuf> {
    let root = cover.parent()?.parent()?.join(folder);
    for extension in ["png", "jpg", "jpeg", "webp"] {
        let candidate = root.join(format!("{id}.{extension}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn prefix_shared(games: &[Game], prefix: &str, except_id: &str) -> bool {
    let needle = normalize_prefix(prefix);
    if needle.is_empty() {
        return false;
    }
    games
        .iter()
        .any(|game| game.id != except_id && normalize_prefix(&game.prefix) == needle)
}

fn normalize_prefix(prefix: &str) -> String {
    prefix.trim().trim_end_matches(['/', '\\']).to_string()
}

pub fn forget_game_files(
    id: &str,
    artwork_dir: &Path,
    applications_dir: &Path,
    prefix: Option<&Path>,
) -> bool {
    if plain_id(id) {
        for name in [
            format!("{id}-tile.png"),
            format!("{id}-logo.png"),
            format!("{id}-background.jpg"),
            format!("{id}-background.png"),
            format!("{id}-background.webp"),
        ] {
            let _ = fs::remove_file(artwork_dir.join(name));
        }
        let shortcut = shortcut_path(applications_dir, id);
        let _ = fs::remove_file(shortcut);
    }
    let Some(prefix) = prefix else {
        return true;
    };
    if prefix.components().count() < 3 {
        return !prefix.exists();
    }
    crate::stores::discard_prefix(prefix);
    !prefix.exists()
}

fn plain_id(id: &str) -> bool {
    !id.is_empty() && !id.contains(['/', '\\']) && !id.contains("..")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_PROTON;

    #[test]
    fn install_app_launcher_writes_desktop_and_icons() {
        let root = std::env::temp_dir().join(format!(
            "arcana-launcher-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&root);
        let exe = root.join("bin/arcana");
        install_app_launcher(&root, &exe).unwrap();
        let desktop = fs::read_to_string(root.join("applications/arcana.desktop")).unwrap();
        assert!(desktop.contains("Name=Arcana\n"));
        assert!(desktop.contains("Icon=arcana\n"));
        assert!(desktop.contains("StartupWMClass=arcana\n"));
        assert!(desktop.contains(&format!(
            "Exec={} %f\n",
            quote_desktop(&exe.to_string_lossy())
        )));
        assert_eq!(
            fs::read(root.join("icons/hicolor/scalable/apps/arcana.svg")).unwrap(),
            APP_ICON_SVG
        );
        assert_eq!(
            fs::read(root.join("icons/hicolor/256x256/apps/arcana.png")).unwrap(),
            APP_ICON_PNG
        );
        let before = fs::metadata(root.join("applications/arcana.desktop"))
            .unwrap()
            .modified()
            .unwrap();
        install_app_launcher(&root, &exe).unwrap();
        let after = fs::metadata(root.join("applications/arcana.desktop"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(before, after);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn import_keeps_prefixes_and_resolves_default() {
        let root = std::env::temp_dir().join(format!("arcana-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let covers = root.join("covers");
        fs::create_dir_all(&covers).unwrap();
        fs::write(covers.join("sample.png"), b"png").unwrap();
        let games = root.join("games.json");
        let cover = covers.join("sample.png");
        let body = format!(
            r#"[
                {{
                    "gameid": "sample",
                    "title": "Sample",
                    "runner": "Default",
                    "path": "/games/Sample.exe",
                    "prefix": "/home/player/Faugus/sample",
                    "launch_arguments": "GAMEID=umu-explicit",
                    "game_arguments": "",
                    "pre_launch": "echo go",
                    "gamemode": true,
                    "mangohud": "",
                    "hidden": false,
                    "category": ["Special"],
                    "cover": "{}",
                    "playtime": 120,
                    "last_played": "2026-01-01T00:00:00"
                }},
                {{
                    "gameid": "store",
                    "title": "Store",
                    "runner": "Steam",
                    "path": "12200",
                    "prefix": "/home/player/Faugus/store",
                    "category": "Launchers",
                    "playtime": 5
                }}
            ]"#,
            cover.display()
        );
        fs::write(&games, body).unwrap();
        let artwork = root.join("artwork");
        let library = import_faugus(&games, &artwork).unwrap();
        assert_eq!(library.games.len(), 2);

        let sample = &library.games[0];
        assert_eq!(sample.proton, DEFAULT_PROTON);
        assert_eq!(sample.prefix, "/home/player/Faugus/sample");
        assert_eq!(sample.umu_game_id, "umu-explicit");
        assert!(sample.gamemode);
        assert!(!sample.mangohud);
        assert_eq!(sample.categories, vec!["Special".to_string()]);
        assert!(sample.cover.contains("sample-cover"));
        assert!(
            cover.is_file(),
            "le fichier Faugus d'origine reste en place"
        );
        assert_eq!(sample.pre_launch, "echo go");
        assert_eq!(sample.playtime_seconds, 120);

        let store = &library.games[1];
        assert_eq!(store.kind, GameKind::Steam);
        assert!(store.proton.is_empty());
        assert_eq!(store.categories, vec!["Launchers".to_string()]);

        let faugus_bytes = fs::read(&games).unwrap();
        assert!(!faugus_bytes.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn existing_library_is_not_imported_again() {
        let root = std::env::temp_dir().join(format!("arcana-keep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let library_path = root.join("library.json");
        let library = Library {
            version: 1,
            games: vec![new_game(
                "Kept",
                Path::new("/tmp/Kept.exe"),
                &root.join("prefixes"),
                &Default::default(),
            )],
        };
        save_library(&library_path, &library).unwrap();
        let faugus = root.join("games.json");
        fs::write(&faugus, "[]").unwrap();
        let loaded = load_or_import(&library_path, &faugus, &root.join("art")).unwrap();
        assert_eq!(loaded.games[0].title, "Kept");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn settings_default_when_missing_and_roundtrip_cleanly() {
        let root = std::env::temp_dir().join(format!("arcana-settings-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let path = root.join("settings.json");
        assert_eq!(load_settings(&path), AppSettings::default());

        let saved = AppSettings {
            steamgriddb_api_key: "token-123".into(),
            steamgriddb_nsfw: true,
            hidden_pin_fails: 3,
            hidden_pin_window: 1_700_000_000,
            ..AppSettings::default()
        };
        save_settings(&path, &saved).unwrap();
        assert_eq!(load_settings(&path), saved);
        fs::write(&path, r#"{"steamgriddb_api_key":"old"}"#).unwrap();
        let legacy = load_settings(&path);
        assert!(legacy.umu_auto_update);
        assert!(legacy.gamepad_navigation);
        assert!(legacy.quit_steam_on_close);
        assert!(!legacy.start_fullscreen);
        assert!(!legacy.onboarding_done);
        assert!(legacy.hidden_pin.is_empty());
        assert_eq!(legacy.hidden_pin_fails, 0);
        assert_eq!(legacy.hidden_pin_window, 0);
        assert_eq!(
            legacy.hidden_relock,
            crate::model::HiddenRelock::LeaveHidden
        );
        assert_eq!(legacy.default_proton, crate::DEFAULT_PROTON);
        assert!(!legacy.wayland_driver);
        assert_eq!(legacy.startup_game, crate::model::StartupGame::First);
        assert_eq!(legacy.startup_category, crate::model::StartupCategory::All);
        assert!(legacy.last_selected_id.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    fn sample(id: &str, prefix: &str) -> Game {
        fresh_game(
            id.into(),
            id.into(),
            GameKind::Umu,
            format!("{id}.exe"),
            prefix.into(),
            "Proton".into(),
            String::new(),
        )
    }

    #[test]
    fn prefix_shared_matches_another_game_and_ignores_itself() {
        let games = [
            sample("a", "/home/user/Games/Arcana/same/"),
            sample("b", "/home/user/Games/Arcana/same"),
            sample("c", "/home/user/Games/Arcana/other"),
        ];
        assert!(prefix_shared(&games, "/home/user/Games/Arcana/same", "a"));
        assert!(!prefix_shared(&games, "/home/user/Games/Arcana/other", "c"));
        assert!(!prefix_shared(&games, "", "a"));
        assert!(!prefix_shared(&games, "   ", "b"));
    }

    #[test]
    fn forget_game_files_drops_artwork_and_the_shortcut() {
        let root = std::env::temp_dir().join(format!("arcana-forget-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let art = root.join("art");
        let apps = root.join("apps");
        fs::create_dir_all(&art).unwrap();
        fs::create_dir_all(&apps).unwrap();
        fs::write(art.join("dota-tile.png"), b"t").unwrap();
        fs::write(art.join("dota-logo.png"), b"l").unwrap();
        fs::write(art.join("dota-background.jpg"), b"b").unwrap();
        fs::write(art.join("dota-background.png"), b"b").unwrap();
        fs::write(art.join("keep-tile.png"), b"k").unwrap();
        let game = sample("dota", "/tmp/unused");
        write_shortcut(&game, &apps, &root.join("arcana")).unwrap();
        let prefix = root.join("Games").join("Arcana").join("dota");
        fs::create_dir_all(&prefix).unwrap();
        fs::write(prefix.join("keep.txt"), b"p").unwrap();

        assert!(forget_game_files("dota", &art, &apps, None));
        assert!(!art.join("dota-tile.png").exists());
        assert!(!art.join("dota-logo.png").exists());
        assert!(!art.join("dota-background.jpg").exists());
        assert!(!art.join("dota-background.png").exists());
        assert!(art.join("keep-tile.png").exists());
        assert!(!apps.join("arcana-dota.desktop").exists());
        assert!(prefix.join("keep.txt").exists());

        assert!(forget_game_files("dota", &art, &apps, Some(&prefix)));
        assert!(!prefix.exists());

        let short = Path::new("/");
        assert!(short.exists());
        assert!(short.components().count() < 3);
        assert!(!forget_game_files("dota", &art, &apps, Some(short)));
        assert!(short.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn typed_title_wins_and_an_empty_title_uses_the_source_name() {
        let ids = std::collections::HashSet::new();
        let typed = new_game(
            "  Hades II  ",
            Path::new("/games/setup.exe"),
            Path::new("/pfx"),
            &ids,
        );
        assert_eq!(typed.title, "Hades II");
        assert_eq!(typed.id, "hades-ii");
        let from_file = new_game(" ", Path::new("/games/setup.exe"), Path::new("/pfx"), &ids);
        assert_eq!(from_file.title, "setup");
        assert_eq!(from_file.id, "setup");
        let steam = new_steam_game(" ", "570", &ids);
        assert_eq!(steam.title, "570");
        let named = new_steam_game("Dota 2", "570", &ids);
        assert_eq!(named.title, "Dota 2");
        let linux = new_linux_game(" ", Path::new("/opt/celeste"), "", &ids);
        assert_eq!(linux.title, "celeste");
        let client = new_client_game(
            "Battle.net",
            "  ",
            Path::new("/bnet.exe"),
            Path::new("/pfx"),
            "",
            &ids,
        );
        assert_eq!(client.title, "Battle.net");
        let client_named = new_client_game(
            "Battle.net",
            "Shop",
            Path::new("/bnet.exe"),
            Path::new("/pfx"),
            "",
            &ids,
        );
        assert_eq!(client_named.title, "Shop");
        assert_eq!(client_named.id, "battlenet");
    }

    #[test]
    fn rewrite_shortcut_updates_an_existing_name_and_skips_a_missing_file() {
        let root = std::env::temp_dir().join(format!("arcana-rename-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let apps = root.join("apps");
        fs::create_dir_all(&apps).unwrap();
        let mut game = sample("dota", "/tmp/unused");
        game.title = "Dota".into();
        let exe = root.join("arcana");
        assert!(!rewrite_shortcut_if_present(&game, &apps, &exe).unwrap());
        assert!(!shortcut_path(&apps, "dota").exists());
        write_shortcut(&game, &apps, &exe).unwrap();
        game.title = "Dota 2".into();
        assert!(rewrite_shortcut_if_present(&game, &apps, &exe).unwrap());
        let path = shortcut_path(&apps, "dota");
        let body = fs::read_to_string(&path).unwrap();
        assert!(body.contains("Name=Dota 2\n"));
        assert!(path.ends_with("arcana-dota.desktop"));
        assert_eq!(
            shortcut_path(Path::new("/apps"), "a b")
                .file_name()
                .and_then(|name| name.to_str()),
            Some("arcana-a-b.desktop")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn onboarding_steps_adapt_to_faugus_and_steam_availability() {
        assert_eq!(
            onboarding_steps(false, false),
            vec![ONBOARDING_STEP_WELCOME, ONBOARDING_STEP_ENV]
        );
        assert_eq!(
            onboarding_steps(true, false),
            vec![
                ONBOARDING_STEP_WELCOME,
                ONBOARDING_STEP_FAUGUS,
                ONBOARDING_STEP_ENV
            ]
        );
        assert_eq!(
            onboarding_steps(false, true),
            vec![
                ONBOARDING_STEP_WELCOME,
                ONBOARDING_STEP_STEAM,
                ONBOARDING_STEP_ENV
            ]
        );
        assert_eq!(
            onboarding_steps(true, true),
            vec![
                ONBOARDING_STEP_WELCOME,
                ONBOARDING_STEP_FAUGUS,
                ONBOARDING_STEP_STEAM,
                ONBOARDING_STEP_ENV
            ]
        );
    }

    #[test]
    fn onboarding_filters_and_merges_faugus_subset_and_steam_without_duplicates() {
        let root = std::env::temp_dir().join(format!("arcana-onboard-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let faugus_json = root.join("games.json");
        let artwork = root.join("artwork");
        fs::write(
            &faugus_json,
            r#"[
                {"gameid":"cyberpunk","title":"Cyberpunk 2077","runner":"Proton","path":"/games/cp.exe","prefix":"/p/cp"},
                {"gameid":"portal-2","title":"Portal 2","runner":"Steam","path":"620"}
            ]"#,
        )
        .unwrap();

        let entries = peek_faugus_games(&faugus_json);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, "cyberpunk");
        assert_eq!(entries[0].steam_app_id, None);
        assert_eq!(entries[1].id, "portal-2");
        assert_eq!(entries[1].steam_app_id.as_deref(), Some("620"));
        assert!(!artwork.exists());

        let installed = vec![
            InstalledGame {
                app_id: "620".into(),
                name: "Portal 2".into(),
            },
            InstalledGame {
                app_id: "553850".into(),
                name: "Helldivers 2".into(),
            },
        ];

        // When only Cyberpunk is selected from Faugus, Portal 2 stays available in Steam.
        let faugus_steam: HashSet<String> = HashSet::new();
        let candidates = filter_steam_candidates(&installed, &[], &faugus_steam);
        assert_eq!(candidates.len(), 2);

        // When Portal 2 is selected from Faugus, only Helldivers 2 remains for Steam.
        let faugus_steam: HashSet<String> = ["620".to_string()].into_iter().collect();
        let candidates = filter_steam_candidates(&installed, &[], &faugus_steam);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].app_id, "553850");

        let selected_ids: HashSet<String> = ["portal-2".to_string()].into_iter().collect();
        let faugus_selected =
            import_faugus_selected(&faugus_json, &artwork, &selected_ids).unwrap();
        assert_eq!(faugus_selected.len(), 1);
        assert_eq!(faugus_selected[0].id, "portal-2");

        let mut library = Library::empty();
        let added = merge_onboarding_games(&mut library, faugus_selected, &installed);
        assert_eq!(added, 2);
        assert_eq!(library.games.len(), 2);
        assert!(steam_taken(&library.games, "620"));
        assert!(steam_taken(&library.games, "553850"));

        let _ = fs::remove_dir_all(&root);
    }
}
