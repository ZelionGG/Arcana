use std::path::{Path, PathBuf};

use crate::paths;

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

pub fn write_backup(dest: &Path) -> Result<(), String> {
    let data = paths::data_dir();
    let stage = std::env::temp_dir().join(format!("arcana-backup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).map_err(|error| error.to_string())?;
    std::fs::write(stage.join(MARKER), b"arcana").map_err(|error| error.to_string())?;
    copy_if(&data.join("settings.json"), &stage.join("settings.json"))?;
    copy_if(&data.join("library.json"), &stage.join("library.json"))?;
    let artwork = paths::artwork_dir();
    if artwork.is_dir() {
        copy_tree(&artwork, &stage.join("artwork"))?;
    }
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let status = std::process::Command::new("tar")
        .args([
            "-czf",
            &dest.to_string_lossy(),
            "-C",
            &stage.to_string_lossy(),
            ".",
        ])
        .status()
        .map_err(|error| format!("tar : {error}"))?;
    let _ = std::fs::remove_dir_all(&stage);
    if status.success() {
        Ok(())
    } else {
        Err("archive impossible".into())
    }
}

pub fn restore_backup(archive: &Path) -> Result<(), String> {
    let stage = std::env::temp_dir().join(format!("arcana-restore-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage).map_err(|error| error.to_string())?;
    let status = std::process::Command::new("tar")
        .args([
            "-xzf",
            &archive.to_string_lossy(),
            "-C",
            &stage.to_string_lossy(),
        ])
        .status()
        .map_err(|error| format!("tar : {error}"))?;
    if !status.success() || !stage.join(MARKER).is_file() {
        let _ = std::fs::remove_dir_all(&stage);
        return Err("archive Arcana invalide".into());
    }
    for name in ["library.json", "settings.json"] {
        let path = stage.join(name);
        if path.is_file() {
            let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
            serde_json::from_str::<serde_json::Value>(&text)
                .map_err(|_| format!("{name} illisible"))?;
        }
    }
    let data = paths::data_dir();
    std::fs::create_dir_all(&data).map_err(|error| error.to_string())?;
    copy_if(&stage.join("settings.json"), &data.join("settings.json"))?;
    copy_if(&stage.join("library.json"), &data.join("library.json"))?;
    let artwork = stage.join("artwork");
    if artwork.is_dir() {
        let dest = paths::artwork_dir();
        let _ = std::fs::remove_dir_all(&dest);
        copy_tree(&artwork, &dest)?;
    }
    let _ = std::fs::remove_dir_all(&stage);
    Ok(())
}

fn copy_if(from: &Path, to: &Path) -> Result<(), String> {
    if from.is_file() {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::copy(from, to).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let dest = to.join(entry.file_name());
        if entry.path().is_dir() {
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
