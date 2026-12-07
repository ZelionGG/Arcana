use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::model::{game_id_from_arguments, umu_game_id, ArtMode, Game, GameKind, Library};
use crate::DEFAULT_PROTON;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaugusEntry {
    pub id: String,
    pub title: String,
    pub kind: GameKind,
    pub steam_app_id: Option<String>,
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
