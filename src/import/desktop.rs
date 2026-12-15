use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{AppSettings, Game};

pub(super) const APP_ICON_SVG: &[u8] = include_bytes!("../../assets/arcana.svg");
pub(super) const APP_ICON_PNG: &[u8] = include_bytes!("../../assets/arcana.png");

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
        "[Desktop Entry]\nType=Application\nName=Arcana\nComment=Linux game library\nExec={} %f\nIcon=arcana\nTerminal=false\nCategories=Game;\nMimeType=application/x-ms-dos-executable;application/x-msi;application/x-ms-shortcut;\nStartupNotify=true\nStartupWMClass=arcana\n",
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

pub(super) fn quote_desktop(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn sync_autostart(settings: &AppSettings) -> Result<(), String> {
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

pub fn prefix_shared(games: &[Game], prefix: &str, except_id: &str) -> bool {
    let needle = normalize_prefix(prefix);
    if needle.as_os_str().is_empty() {
        return false;
    }
    games
        .iter()
        .any(|game| game.id != except_id && normalize_prefix(&game.prefix).starts_with(&needle))
}

fn normalize_prefix(prefix: &str) -> PathBuf {
    let path = Path::new(prefix.trim().trim_end_matches(['/', '\\']));
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

pub fn forget_game_files(
    id: &str,
    artwork_dir: &Path,
    applications_dir: &Path,
    prefix: Option<&Path>,
) -> bool {
    let mut cleared = true;
    let mut remove = |path| {
        if let Err(error) = fs::remove_file(path) {
            cleared &= error.kind() == std::io::ErrorKind::NotFound;
        }
    };
    if plain_id(id) {
        for name in [
            format!("{id}-tile.png"),
            format!("{id}-logo.png"),
            format!("{id}-background.jpg"),
            format!("{id}-background.png"),
            format!("{id}-background.webp"),
        ] {
            remove(artwork_dir.join(name));
        }
        let shortcut = shortcut_path(applications_dir, id);
        remove(shortcut);
    }
    if let Some(prefix) = prefix {
        crate::stores::discard_prefix(prefix);
        cleared &= matches!(prefix.try_exists(), Ok(false));
    }
    cleared
}

fn plain_id(id: &str) -> bool {
    !id.is_empty() && !id.contains(['/', '\\']) && !id.contains("..")
}
