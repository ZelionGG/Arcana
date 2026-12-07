use std::fs;
use std::path::Path;

use crate::model::Game;

use super::pixels::tile_dimensions;
use super::shape::{art_is_usable, is_square_tile, png_has_alpha, shot_thumb_path};
use super::CRISP_HERO_HEIGHT;

pub fn tile_art_is_ready(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    tile_dimensions(&bytes).is_some_and(|(w, h)| is_square_tile(w, h))
}

pub(super) fn banner_dimensions(path: &str) -> Option<(u32, u32)> {
    if path.is_empty() || path.contains("-wallpaper.") {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let (width, height) = tile_dimensions(&bytes)?;
    art_is_usable(width, height, true).then_some((width, height))
}

pub(super) fn banner_is_ready(path: &str) -> bool {
    banner_dimensions(path).is_some()
}

pub(super) fn banner_is_crisp(path: &str) -> bool {
    banner_dimensions(path).is_some_and(|(_, height)| height >= CRISP_HERO_HEIGHT)
}

pub(super) fn logo_is_ready(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    fs::read(path)
        .ok()
        .is_some_and(|bytes| png_has_alpha(&bytes))
}

pub(super) fn trailers_settled(game: &Game) -> bool {
    game.trailers_checked
        && game
            .trailers
            .iter()
            .all(|trailer| Path::new(&trailer.poster).is_file() && !trailer.url.is_empty())
}

pub(super) fn shots_are_ready(paths: &[String]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|raw| {
            let full = Path::new(raw);
            full.is_file() && shot_thumb_path(full).is_file()
        })
}
