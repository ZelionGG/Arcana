use std::collections::HashSet;
use std::path::{Path, PathBuf};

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

pub fn installed_games(steam_roots: &[PathBuf]) -> Vec<InstalledGame> {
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
    games.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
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
    use super::*;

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

        let dota = library_icon("570", &[root.clone()]).unwrap();
        assert!(dota.ends_with("570_icon.jpg"));
        let cs = library_icon("730", &[root.clone()]).unwrap();
        assert!(cs.ends_with("icon.jpg"));
        assert!(library_icon("1", &[root.clone()]).is_none());
        assert!(library_icon("../570", &[root.clone()]).is_none());

        let astroneer = root.join("appcache/librarycache/361420");
        std::fs::create_dir_all(astroneer.join("deadbeef")).unwrap();
        write_png(astroneer.join("header.png"), 460, 215);
        write_png(astroneer.join("wide.png"), 1920, 620);
        write_png(astroneer.join("deadbeef/icon-square.png"), 256, 256);
        let icon = library_icon("361420", &[root.clone()]).unwrap();
        assert!(icon.ends_with("icon-square.png"));

        let _ = std::fs::remove_dir_all(&root);
    }

    fn write_png(path: impl AsRef<std::path::Path>, width: u32, height: u32) {
        image::RgbaImage::from_pixel(width, height, image::Rgba([20, 40, 80, 255]))
            .save(path)
            .unwrap();
    }
}
