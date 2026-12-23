use std::path::{Path, PathBuf};

use crate::{import, paths};
use std::fs;

const MARKER: &str = ".arcana-backup";

pub fn logs_bytes() -> u64 {
    dir_size(&paths::logs_dir())
}

pub fn clear_logs() {
    let dir = paths::logs_dir();
    let _ = std::fs::remove_dir_all(&dir);
}

fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries.flatten().fold(0, |sum, entry| {
        let path = entry.path();
        if path.is_dir() {
            sum + dir_size(&path)
        } else {
            sum + entry.metadata().map(|meta| meta.len()).unwrap_or(0)
        }
    })
}

fn access(name: &str) -> std::io::Result<fs::File> {
    let data = paths::data_dir();
    fs::create_dir_all(&data)?;
    fs::File::options()
        .create(true)
        .append(true)
        .open(data.join(name))
}

// Background downloads can overlap. A snapshot must never copy a half-written image.
pub fn artwork_job() -> Result<fs::File, String> {
    shared_access(".artwork.lock")
}

pub fn active_session() -> Result<fs::File, String> {
    shared_access(".sessions.lock")
}

fn shared_access(name: &str) -> Result<fs::File, String> {
    let file = access(name).map_err(|e| e.to_string())?;
    file.lock_shared().map_err(|e| e.to_string())?;
    Ok(file)
}

fn freeze_artwork() -> Result<fs::File, String> {
    let file = access(".artwork.lock").map_err(|e| e.to_string())?;
    file.try_lock().map_err(|e| e.to_string())?;
    Ok(file)
}

pub fn write_backup(dest: &Path) -> Result<(), String> {
    let data = paths::data_dir();
    let stage = tempfile::tempdir().map_err(|e| e.to_string())?;
    {
        let _art = freeze_artwork()?;
        let _lock = import::storage::lock_data(&data)?;
        let stage = stage.path();
        fs::write(stage.join(MARKER), b"arcana").map_err(|e| e.to_string())?;
        for name in ["library.json", "settings.json"] {
            let from = data.join(name);
            let to = stage.join(name);
            if from.is_symlink() || from.try_exists().map_err(|e| e.to_string())? {
                fs::copy(from, &to).map_err(|e| e.to_string())?;
            } else if name == "library.json" {
                if paths::settings_path()
                    .try_exists()
                    .map_err(|e| e.to_string())?
                    || paths::artwork_dir()
                        .try_exists()
                        .map_err(|e| e.to_string())?
                {
                    return Err("Bibliothèque introuvable".into());
                }
                fs::write(&to, br#"{"games":[]}"#).map_err(|e| e.to_string())?;
            }
        }
        import::load_library(&stage.join("library.json"))?;
        import::load_settings(&stage.join("settings.json"))?;
        let art = paths::artwork_dir();
        if art.is_symlink() {
            return Err("Visuels indisponibles".into());
        }
        if art.try_exists().map_err(|e| e.to_string())? {
            copy_tree(&art, &stage.join("artwork"))?;
        }
    }
    let parent = dest.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let status = std::process::Command::new("tar")
        .arg("-czf")
        .arg(temp.path())
        .arg("-C")
        .arg(stage.path())
        .arg(".")
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("archive impossible".into());
    }
    temp.persist(dest).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn restore_backup(
    archive: &Path,
) -> Result<(crate::model::Library, crate::model::AppSettings), String> {
    let data = paths::data_dir();
    fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    let temp = tempfile::tempdir_in(&data).map_err(|e| e.to_string())?;
    let incoming = temp.path().join("incoming");
    fs::create_dir(&incoming).map_err(|e| e.to_string())?;
    let stage = incoming.as_path();
    let status = std::process::Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(stage)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("archive Arcana invalide".into());
    }
    validate_stage(stage)?;
    fs::create_dir_all(stage.join("artwork")).map_err(|e| e.to_string())?;
    if !stage
        .join("settings.json")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        let defaults = serde_json::to_vec_pretty(&crate::model::AppSettings::default())
            .map_err(|e| e.to_string())?;
        fs::write(stage.join("settings.json"), defaults).map_err(|e| e.to_string())?;
    }
    let sessions = access(".sessions.lock").map_err(|e| e.to_string())?;
    sessions.try_lock().map_err(|e| e.to_string())?;
    let _art = freeze_artwork()?;
    let _lock = import::storage::lock_data(&data)?;
    replace_data(&data, stage).map_err(|e| e.to_string())
}

pub fn recover_pending() -> Result<(), String> {
    let _lock = import::storage::lock_data(&paths::data_dir())?;
    Ok(())
}

const PENDING: &str = ".restore-pending";
const CATEGORY_MARKER: &[u8] = b"arcana-categories";

// Recovery must use the same set of files even after the incoming files moved.
fn journal_parts(stage: &Path) -> std::io::Result<&'static [&'static str]> {
    match fs::read(stage.join(MARKER))?.as_slice() {
        b"arcana" => Ok(&["library.json", "settings.json", "artwork"]),
        CATEGORY_MARKER => Ok(&["library.json", "settings.json"]),
        _ => Err(std::io::Error::other("Journal de restauration invalide")),
    }
}

pub(crate) fn replace_categories(
    data: &Path,
    stage: &Path,
) -> std::io::Result<(crate::model::Library, crate::model::AppSettings)> {
    fs::write(stage.join(MARKER), CATEGORY_MARKER)?;
    replace_data(data, stage)
}

fn replace_data(
    data: &Path,
    stage: &Path,
) -> std::io::Result<(crate::model::Library, crate::model::AppSettings)> {
    use std::io::Error;
    let pending = data.join(PENDING);
    let parts = journal_parts(stage)?;
    fs::create_dir(stage.join("old"))?;
    fs::rename(stage, &pending)?;
    let result = (|| {
        for &name in parts {
            let live = data.join(name);
            if live.is_symlink() {
                return Err(Error::other("Destination invalide"));
            }
            if live.try_exists()? {
                if (name == "artwork" && !live.is_dir()) || (name != "artwork" && !live.is_file()) {
                    return Err(Error::other("Destination invalide"));
                }
                fs::rename(&live, pending.join("old").join(name))?;
            }
            fs::rename(pending.join(name), live)?;
        }
        let library = import::load_library(&data.join("library.json")).map_err(Error::other)?;
        let settings = import::load_settings(&data.join("settings.json")).map_err(Error::other)?;
        // Removing the journal name commits the whole set. TempDir cleans up the old files.
        fs::rename(&pending, stage)?;
        Ok((library, settings))
    })();
    if result.is_err() {
        rollback(data)?;
    }
    result
}

// Moving a new resource back to the journal before restoring its predecessor
// makes a second interruption during rollback safe to retry.
pub(crate) fn rollback(data: &Path) -> std::io::Result<()> {
    let pending = data.join(PENDING);
    if !pending.try_exists()? {
        return Ok(());
    }
    if !pending.join("old").is_dir() {
        return Err(std::io::Error::other("Journal de restauration invalide"));
    }
    for &name in journal_parts(&pending)? {
        let new = pending.join(name);
        let old = pending.join("old").join(name);
        let live = data.join(name);
        if !new.try_exists()? {
            fs::rename(&live, new)?;
        }
        if old.try_exists()? {
            fs::rename(old, live)?;
        }
    }
    let cleanup = tempfile::tempdir_in(data)?;
    fs::rename(pending, cleanup.path().join("aborted"))
}

fn validate_stage(stage: &Path) -> Result<(), String> {
    for item in fs::read_dir(stage).map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        let kind = item.file_type().map_err(|e| e.to_string())?;
        match item.file_name().to_str() {
            Some(MARKER | "settings.json" | "library.json") if kind.is_file() => {}
            Some("artwork") if kind.is_dir() => validate_artwork(&item.path())?,
            _ => return Err("Contenu d’archive invalide".into()),
        }
    }
    if fs::read(stage.join(MARKER)).map_err(|e| e.to_string())? != b"arcana" {
        return Err("Marqueur invalide".into());
    }
    import::load_library(&stage.join("library.json"))?;
    import::load_settings(&stage.join("settings.json"))?;
    Ok(())
}

fn validate_artwork(dir: &Path) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            validate_artwork(&entry.path())?;
        } else if !kind.is_file() {
            return Err("Visuel invalide".into());
        }
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let dest = to.join(entry.file_name());
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if !kind.is_dir() && !kind.is_file() {
            return Err("Visuel invalide".into());
        }
        if kind.is_dir() {
            copy_tree(&entry.path(), &dest)?;
        } else {
            std::fs::copy(entry.path(), dest).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

pub fn suggest_backup_name() -> PathBuf {
    PathBuf::from("arcana-backup.tar.gz")
}

#[cfg(test)]
#[path = "backup_tests.rs"]
mod tests;
