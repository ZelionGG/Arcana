use std::path::{Path, PathBuf};

pub fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local/share"))
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local/share"))
        .join("arcana")
}

pub fn library_path() -> PathBuf {
    data_dir().join("library.json")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn artwork_dir() -> PathBuf {
    data_dir().join("artwork")
}

pub fn default_prefix_root() -> PathBuf {
    home_dir().join("Arcana")
}

pub fn new_prefix_root() -> PathBuf {
    default_prefix_root()
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

pub fn autostart_desktop_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"))
        .join("autostart")
        .join("arcana.desktop")
}

pub fn effective_prefix_root(custom: &str) -> PathBuf {
    let trimmed = custom.trim();
    if trimmed.is_empty() {
        default_prefix_root()
    } else {
        PathBuf::from(trimmed)
    }
}

pub fn applications_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local/share"))
        .join("applications")
}

pub fn faugus_games_json() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local/share"))
        .join("faugus-launcher")
        .join("games.json")
}

pub fn steam_library_cache_dir() -> PathBuf {
    home_dir().join(".local/share/Steam/appcache/librarycache")
}

pub fn which(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn exe_parent_exists(path: &Path) -> bool {
    path.is_file()
}
