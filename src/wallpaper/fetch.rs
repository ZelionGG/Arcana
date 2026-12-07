use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::model::{AppSettings, ArtMode, Library};

use super::pixels::decode_best_icon_bytes;
use super::ready::{
    banner_dimensions, banner_is_crisp, banner_is_ready, logo_is_ready, shots_are_ready,
    tile_art_is_ready, trailers_settled,
};
use super::save_art::{fetch_best_logo, save_best_banner, save_best_tile, save_tile_png};
use super::save_media::{
    extract_xbox_meta, save_screenshots, save_trailers, steam_app_for_title, steam_app_id,
};
use super::shape::is_square_tile;
use super::sources::{
    extract_steam_meta, fetch_steam_appdetails, fetch_xbox_product, xbox_product_id,
};
use super::{FetchedMetadata, MetadataJob, CRISP_HERO_HEIGHT};

pub(super) use super::save_art::write_banner_bytes;

pub fn jobs(library: &Library) -> Vec<MetadataJob> {
    library
        .games
        .iter()
        .filter_map(|game| {
            let need_tile = game.cover_mode == ArtMode::Auto && !tile_art_is_ready(&game.cover);
            let (need_banner, min_banner_height) = if game.banner_mode != ArtMode::Auto {
                (false, 0)
            } else {
                match banner_dimensions(&game.banner) {
                    None => (true, 0),
                    Some((_, h)) if h < CRISP_HERO_HEIGHT => (true, CRISP_HERO_HEIGHT),
                    Some(_) => (false, 0),
                }
            };
            let need_logo = game.logo_mode == ArtMode::Auto && !logo_is_ready(&game.logo);
            let need_meta = game.genres.is_empty() && game.release_year.is_empty();
            let need_shots = !shots_are_ready(&game.screenshots);
            let need_trailers = steam_app_id(game).is_some() && !trailers_settled(game);
            if !(need_tile || need_banner || need_logo || need_meta || need_shots || need_trailers)
            {
                return None;
            }
            Some(MetadataJob {
                id: game.id.clone(),
                title: game.title.clone(),
                app_id: steam_app_id(game),
                local_icon: game.icon.clone(),
                need_tile,
                need_banner,
                min_banner_height,
                need_logo,
                need_meta,
                need_shots,
                need_trailers,
            })
        })
        .collect()
}

pub fn upgrade_local_tiles(library: &mut Library, artwork_dir: &Path) -> bool {
    if fs::create_dir_all(artwork_dir).is_err() {
        return false;
    }
    let mut changed = false;
    for game in &mut library.games {
        if game.cover_mode != ArtMode::Auto
            || tile_art_is_ready(&game.cover)
            || game.icon.is_empty()
        {
            continue;
        }
        let Some(bytes) = fs::read(&game.icon).ok() else {
            continue;
        };
        let Some(img) = decode_best_icon_bytes(&bytes) else {
            continue;
        };
        if !is_square_tile(img.width(), img.height()) {
            continue;
        }
        if let Some(saved) = save_tile_png(&game.id, img, artwork_dir) {
            let saved_str = saved.to_string_lossy().into_owned();
            game.cover = saved_str.clone();
            if game.icon.to_ascii_lowercase().ends_with(".ico") {
                game.icon = saved_str;
            }
            changed = true;
        }
    }
    changed
}

pub fn fetch_metadata(
    job: &MetadataJob,
    artwork_dir: &Path,
    steam_cache_dir: Option<&Path>,
    lang: &str,
    settings: &AppSettings,
) -> FetchedMetadata {
    let mut out = FetchedMetadata::default();
    if fs::create_dir_all(artwork_dir).is_err() {
        return out;
    }

    let app_id = job
        .app_id
        .clone()
        .or_else(|| steam_app_for_title(&job.title));

    let steam_data = if let Some(ref id) = app_id {
        if job.need_banner || job.need_meta || job.need_shots || job.need_trailers {
            fetch_steam_appdetails(id, lang)
        } else {
            None
        }
    } else {
        None
    };

    let mut steamcmd_slot: Option<Option<Value>> = None;
    let mut xbox_slot: Option<Option<Value>> = None;

    if job.need_banner || (steam_data.is_none() && (job.need_meta || job.need_shots)) {
        xbox_slot =
            Some(xbox_product_id(&job.title).and_then(|pid| fetch_xbox_product(&pid, lang)));
    }

    if job.need_tile {
        out.tile = save_best_tile(
            job,
            app_id.as_deref(),
            &mut steamcmd_slot,
            &mut xbox_slot,
            lang,
            settings,
            artwork_dir,
        );
    }

    let xbox_doc = xbox_slot.as_ref().and_then(Option::as_ref);

    if job.need_banner {
        out.banner = save_best_banner(
            &job.id,
            &job.title,
            app_id.as_deref(),
            steam_data.as_ref(),
            xbox_doc,
            steam_cache_dir,
            &mut steamcmd_slot,
            lang,
            settings,
            job.min_banner_height,
            artwork_dir,
        );
    }

    if job.need_logo {
        out.logo = fetch_best_logo(
            &job.id,
            &job.title,
            app_id.as_deref(),
            lang,
            artwork_dir,
            steam_cache_dir,
            &mut steamcmd_slot,
            settings,
        );
    }

    if job.need_meta {
        if let Some(ref data) = steam_data {
            let (genres, year) = extract_steam_meta(data);
            out.genres = genres;
            out.release_year = year;
        }
        if out.genres.is_empty() && out.release_year.is_empty() {
            if let Some(doc) = xbox_doc {
                let (genres, year) = extract_xbox_meta(doc);
                out.genres = genres;
                out.release_year = year;
            }
        }
    }

    if job.need_shots {
        out.screenshots = save_screenshots(&job.id, steam_data.as_ref(), xbox_doc, artwork_dir);
    }

    if job.need_trailers {
        let (trailers, checked) = save_trailers(&job.id, steam_data.as_ref(), artwork_dir);
        out.trailers = trailers;
        out.trailers_checked = checked;
    }

    out
}

pub fn remember_metadata(library: &mut Library, id: &str, fetched: FetchedMetadata) -> bool {
    let Some(game) = library.games.iter_mut().find(|game| game.id == id) else {
        return false;
    };
    let mut changed = false;
    if let Some(path) = fetched.tile {
        if game.cover_mode == ArtMode::Auto {
            let path_str = path.to_string_lossy().into_owned();
            if game.cover != path_str {
                game.cover = path_str.clone();
                changed = true;
            }
            if !tile_art_is_ready(&game.icon) {
                game.icon = path_str;
                changed = true;
            }
        }
    }
    if let Some(path) = fetched.banner {
        let next_banner = path.to_string_lossy().into_owned();
        if game.banner_mode == ArtMode::Auto
            && (!banner_is_ready(&game.banner) || banner_is_crisp(&next_banner))
        {
            game.banner = next_banner;
            changed = true;
        }
    }
    if let Some(path) = fetched.logo {
        if game.logo_mode == ArtMode::Auto && !logo_is_ready(&game.logo) {
            game.logo = path.to_string_lossy().into_owned();
            changed = true;
        }
    }
    if game.genres.is_empty() && !fetched.genres.is_empty() {
        game.genres = fetched.genres;
        changed = true;
    }
    if game.release_year.is_empty() && !fetched.release_year.is_empty() {
        game.release_year = fetched.release_year;
        changed = true;
    }
    if !shots_are_ready(&game.screenshots) && !fetched.screenshots.is_empty() {
        game.screenshots = fetched
            .screenshots
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        changed = true;
    }
    if fetched.trailers_checked && (!game.trailers_checked || game.trailers != fetched.trailers) {
        game.trailers = fetched.trailers;
        game.trailers_checked = true;
        changed = true;
    }
    changed
}
