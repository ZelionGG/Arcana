use std::fs;
use std::path::Path;

use crate::model::{AppSettings, Library};

use super::faugus::import_faugus;

pub fn load_settings(path: &Path) -> Result<AppSettings, String> {
    if !path.is_file() {
        return Ok(AppSettings::default());
    }
    let text =
        fs::read_to_string(path).map_err(|error| format!("settings.json illisible : {error}"))?;
    serde_json::from_str(&text).map_err(|error| format!("settings.json illisible : {error}"))
}

pub(crate) fn lock_data(dir: &Path) -> Result<fs::File, String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let file = fs::File::options()
        .create(true)
        .append(true)
        .open(dir.join(".arcana.lock"))
        .map_err(|e| e.to_string())?;
    file.lock().map_err(|e| e.to_string())?;
    crate::backup::rollback(dir).map_err(|e| e.to_string())?;
    Ok(file)
}

fn write_json_atomic<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let tmp = prepare_json(path, value)?;
    fs::rename(tmp, path).map_err(|error| error.to_string())
}

fn prepare_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<std::path::PathBuf, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|error| error.to_string())?;
    Ok(tmp)
}

pub fn save_settings(path: &Path, settings: &AppSettings) -> Result<(), String> {
    let _lock = lock_data(path.parent().unwrap())?;
    write_json_atomic(path, settings)
}

pub fn load_library(path: &Path) -> Result<Library, String> {
    let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&text).map_err(|error| error.to_string())
}

pub fn save_library(path: &Path, library: &Library) -> Result<(), String> {
    let _lock = lock_data(path.parent().unwrap())?;
    write_json_atomic(path, library)
}

pub fn update_library(
    path: &Path,
    edit: impl FnOnce(&mut Library) -> Result<(), String>,
) -> Result<Library, String> {
    let _lock = lock_data(path.parent().unwrap())?;
    let mut latest = load_library(path)?;
    edit(&mut latest)?;
    write_json_atomic(path, &latest)?;
    Ok(latest)
}

pub fn load_or_import(
    library_path: &Path,
    faugus_json: &Path,
    artwork_dir: &Path,
) -> Result<Library, String> {
    let _lock = lock_data(library_path.parent().unwrap())?;
    if library_path.try_exists().map_err(|e| e.to_string())? {
        return load_library(library_path);
    }
    let library = if faugus_json.is_file() {
        import_faugus(faugus_json, artwork_dir)?
    } else {
        Library::empty()
    };
    write_json_atomic(library_path, &library)?;
    Ok(library)
}

pub fn commit_library(path: &Path, base: &Library, edited: &Library) -> Result<Library, String> {
    let _lock = lock_data(path.parent().unwrap())?;
    let latest = merge_library(path, base, edited)?;
    write_json_atomic(path, &latest)?;
    Ok(latest)
}

pub fn commit_categories(
    dir: &Path,
    base: &Library,
    edited: &Library,
    settings_for: impl FnOnce(&Library) -> AppSettings,
) -> Result<(Library, AppSettings), String> {
    let _lock = lock_data(dir)?;
    let library_path = dir.join("library.json");
    let settings_path = dir.join("settings.json");
    let latest = merge_library(&library_path, base, edited)?;
    let settings = settings_for(&latest);
    if base == edited {
        write_json_atomic(&settings_path, &settings)?;
        return Ok((latest, settings));
    }
    let stage = tempfile::tempdir_in(dir).map_err(|e| e.to_string())?;
    let library_tmp = prepare_json(&library_path, &latest)?;
    fs::rename(library_tmp, stage.path().join("library.json")).map_err(|e| e.to_string())?;
    let settings_tmp = prepare_json(&settings_path, &settings)?;
    fs::rename(settings_tmp, stage.path().join("settings.json")).map_err(|e| e.to_string())?;
    crate::backup::replace_categories(dir, stage.path()).map_err(|e| e.to_string())
}

// A window edits a snapshot. Replay only the fields it actually changed.
fn merge_library(path: &Path, base: &Library, edited: &Library) -> Result<Library, String> {
    let mut latest = if path.try_exists().map_err(|e| e.to_string())? {
        load_library(path)?
    } else if base.games.is_empty() {
        Library::empty()
    } else {
        return Err("Bibliothèque introuvable".into());
    };
    let old: std::collections::HashMap<_, _> = base.games.iter().map(|g| (&g.id, g)).collect();
    let ids = edited.ids();
    latest
        .games
        .retain(|g| !old.contains_key(&g.id) || ids.contains(&g.id));
    for next in &edited.games {
        let before = old.get(&next.id).copied();
        if before == Some(next) {
            continue;
        }
        let current = latest.games.iter_mut().find(|g| g.id == next.id);
        match (before, current) {
            (None, None) => latest.games.push(next.clone()),
            (None, Some(saved)) if saved != next => {
                return Err(format!("Identifiant déjà utilisé : {}", next.id))
            }
            (Some(base), Some(saved)) if saved == base => *saved = next.clone(),
            (Some(base), Some(saved)) => merge_game(base, next, saved)?,
            // A concurrent deletion wins. A repeated identical addition is harmless.
            _ => {}
        }
    }
    Ok(latest)
}

fn merge_game(
    base: &crate::model::Game,
    next: &crate::model::Game,
    saved: &mut crate::model::Game,
) -> Result<(), String> {
    // Only the interface edits game options. Other processes can update
    // session totals or upgrade local tiles while the editor is open.
    let mut local = next.clone();
    if local.last_played == base.last_played
        || saved.last_played != base.last_played
            && saved.last_played.parse::<u64>().unwrap_or(0)
                > local.last_played.parse::<u64>().unwrap_or(0)
    {
        local.last_played = saved.last_played.clone();
    }
    let mut original = base.clone();
    original.last_played = saved.last_played.clone();
    let fields = |game: &crate::model::Game| serde_json::to_value(game).map_err(|e| e.to_string());
    let before = fields(&original)?;
    let edited = fields(&local)?;
    let mut disk = fields(saved)?;
    for (field, value) in edited.as_object().unwrap() {
        if *value != before[field] {
            if disk[field] != before[field] && disk[field] != *value {
                return Err(format!("Modification concurrente : {} ({field})", next.id));
            }
            disk[field] = value.clone();
        }
    }
    *saved = serde_json::from_value(disk).map_err(|e| e.to_string())?;
    Ok(())
}
