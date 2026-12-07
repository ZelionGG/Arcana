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

fn write_json_atomic<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|error| error.to_string())?;
    fs::rename(&tmp, path).map_err(|error| error.to_string())
}

pub fn save_settings(path: &Path, settings: &AppSettings) -> Result<(), String> {
    write_json_atomic(path, settings)
}

pub fn load_library(path: &Path) -> Result<Library, String> {
    let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
    serde_json::from_str(&text).map_err(|error| error.to_string())
}

pub fn save_library(path: &Path, library: &Library) -> Result<(), String> {
    write_json_atomic(path, library)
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
