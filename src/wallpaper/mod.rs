use std::path::PathBuf;

use crate::model::Trailer;

const MIN_WIDTH: u32 = 1280;
const MIN_HEIGHT: u32 = 720;
const SHARP_WIDTH: u32 = 1920;
const CRISP_HERO_HEIGHT: u32 = 1000;
pub const HERO_MAX_W: u32 = 3840;
pub const HERO_MAX_H: u32 = 2160;
const MIN_TILE_EDGE: u32 = 128;
const TILE_SAVE_EDGE: u32 = 256;
pub const MAX_CANDIDATES_PER_SLOT: usize = 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtSlot {
    Tile,
    Banner,
    Logo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtSource {
    Current,
    Steam,
    Xbox,
    SteamGridDb,
    Local,
}

impl ArtSource {
    pub fn badge(self, lang: &str) -> &'static str {
        match self {
            Self::Current => {
                if lang == "fr" {
                    "Actuel"
                } else {
                    "Current"
                }
            }
            Self::Steam => "Steam",
            Self::Xbox => "Xbox",
            Self::SteamGridDb => "SteamGridDB",
            Self::Local => "Local",
        }
    }

    pub fn filter_code(self) -> i32 {
        match self {
            Self::Steam => 1,
            Self::Xbox => 2,
            Self::SteamGridDb => 3,
            Self::Current | Self::Local => 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ArtCandidate {
    pub key: String,
    pub slot: ArtSlot,
    pub source: ArtSource,
    pub badge: String,
    pub detail: String,
    pub thumb_url: String,
    pub full_url: String,
    pub is_local: bool,
}

#[derive(Debug, Default, Clone)]
pub struct ArtCatalog {
    pub tiles: Vec<ArtCandidate>,
    pub banners: Vec<ArtCandidate>,
    pub logos: Vec<ArtCandidate>,
}

#[derive(Debug, Default, Clone)]
pub struct CurrentArtPaths {
    pub tile: String,
    pub banner: String,
    pub logo: String,
    pub local_icon: String,
}

#[derive(Clone)]
pub enum PreparedArt {
    Tile {
        source_rgba: RawPixels,
        stage_thumb: RawPixels,
    },
    Banner {
        source_file: (Vec<u8>, &'static str),
        stage_rgb: RawPixels,
    },
    Logo(RawPixels),
}

#[derive(Debug, Clone)]
pub struct MetadataJob {
    pub id: String,
    pub title: String,
    pub app_id: Option<String>,
    pub local_icon: String,
    pub need_tile: bool,
    pub need_banner: bool,
    pub min_banner_height: u32,
    pub need_logo: bool,
    pub need_meta: bool,
    pub need_shots: bool,
    pub need_trailers: bool,
}

#[derive(Debug, Default)]
pub struct FetchedMetadata {
    pub tile: Option<PathBuf>,
    pub banner: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub genres: Vec<String>,
    pub release_year: String,
    pub screenshots: Vec<PathBuf>,
    pub trailers: Vec<Trailer>,
    pub trailers_checked: bool,
}

#[derive(Debug, Clone)]
pub struct RawPixels {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub rgba: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IconAccent {
    pub bg: [u8; 3],
    pub hover_bg: [u8; 3],
    pub dark_text: bool,
}

mod accent;
mod blur;
mod catalog;
mod decode;
mod fetch;
mod pixels;
mod ready;
mod shape;
mod sources;

pub use catalog::{
    candidate_from_local_file, discover_art_catalog, load_candidate_thumb, prepare_candidate_art,
    save_prepared_art,
};
pub use fetch::{fetch_metadata, jobs, remember_metadata, upgrade_local_tiles};
pub use pixels::{
    blur_hero_rgb, cap_hero_rgb, decode_best_icon_bytes, extract_icon_accent, image_size,
    inlay_screenshot_rgba, inlay_screenshot_rgba_scaled, load_cover_thumb_rgba,
    load_cover_thumb_rgba_scaled, load_hero_rgb, load_hero_rgb_for_viewport, load_inlaid_shot_rgba,
    load_inlaid_shot_rgba_scaled, load_trimmed_logo_rgba, load_trimmed_logo_rgba_scaled,
    prepare_stage_hero_rgb, prepare_stage_hero_rgb_for_viewport, scale_hero_raw_for_viewport,
    scale_logo_raw, square_cover_thumb, trim_logo_rgba,
};
pub use ready::tile_art_is_ready;
pub use shape::{is_square_tile, is_wallpaper, png_has_alpha, shot_thumb_path, titles_match};

#[cfg(test)]
mod tests;
