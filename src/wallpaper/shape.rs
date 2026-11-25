use std::path::{Path, PathBuf};

use super::{MIN_HEIGHT, MIN_TILE_EDGE, MIN_WIDTH, SHARP_WIDTH};

pub fn is_square_tile(width: u32, height: u32) -> bool {
    width >= MIN_TILE_EDGE && height >= MIN_TILE_EDGE && is_square_aspect(width, height)
}

pub(super) fn is_square_aspect(width: u32, height: u32) -> bool {
    width > 0 && height > 0 && width * 10 >= height * 9 && height * 10 >= width * 9
}

pub fn is_wallpaper(width: u32, height: u32) -> bool {
    is_screen(width, height)
}

pub(super) fn is_screen(width: u32, height: u32) -> bool {
    height > 0
        && width >= MIN_WIDTH
        && height >= MIN_HEIGHT
        && width * 20 <= height * 41
        && width > height
}

pub(super) fn art_is_usable(width: u32, height: u32, allow_wide: bool) -> bool {
    if is_screen(width, height) {
        return true;
    }
    allow_wide && width >= SHARP_WIDTH && height >= 600 && width > height
}

pub fn png_has_alpha(bytes: &[u8]) -> bool {
    if bytes.len() < 29 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return false;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap_or_default());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap_or_default());
    if width < 100 || height < 24 {
        return false;
    }
    let color_type = bytes[25];
    if matches!(color_type, 4 | 6) {
        return true;
    }
    let mut cursor = 8usize;
    while cursor + 8 <= bytes.len() {
        let len =
            u32::from_be_bytes(bytes[cursor..cursor + 4].try_into().unwrap_or_default()) as usize;
        let kind = &bytes[cursor + 4..cursor + 8];
        if kind == b"tRNS" {
            return true;
        }
        if kind == b"IDAT" || kind == b"IEND" {
            break;
        }
        let Some(next) = cursor.checked_add(12).and_then(|n| n.checked_add(len)) else {
            break;
        };
        cursor = next;
    }
    false
}

pub(super) fn raster_file_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

pub fn shot_thumb_path(path: &Path) -> PathBuf {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("shot");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("jpg");
    path.with_file_name(format!("{stem}-thumb.{ext}"))
}

pub fn titles_match(game: &str, steam: &str) -> bool {
    let game = normalize(game);
    let steam = normalize(steam);
    !game.is_empty() && game == steam
}

fn normalize(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}
