use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::model::{AppSettings, ArtMode, Game, GameKind, Library, Trailer};

use super::pixels::{
    bleed_transparent_rgb_1px, decode_best_icon_bytes, fit_within, image_size,
    resize_dynamic_smooth, resize_rgba_smooth, tile_dimensions,
};
use super::ready::{
    banner_dimensions, banner_is_crisp, banner_is_ready, logo_is_ready, shots_are_ready,
    tile_art_is_ready, trailers_settled,
};
use super::shape::{
    art_is_usable, is_square_tile, png_has_alpha, raster_file_extension, shot_thumb_path,
    titles_match,
};
use super::sources::{
    collect_xbox, collect_xbox_tiles, encode_path, extract_sgdb_asset_urls, extract_sgdb_game_id,
    extract_steam_meta, extract_steamcmd_clienticon, extract_steamcmd_group_rels,
    extract_steamcmd_logo_rels, extract_year, fetch_steam_appdetails, fetch_steamcmd_info,
    fetch_steamgriddb_candidates, fetch_xbox_product, get_bytes, get_json_bearer, json_id,
    read_cached_steam_file, sgdb_nsfw_param, steam_candidates_from_data, storesearch_items,
    xbox_product_id, Candidate,
};
use super::{FetchedMetadata, MetadataJob, CRISP_HERO_HEIGHT, TILE_SAVE_EDGE};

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

fn save_best_banner(
    id: &str,
    title: &str,
    app_id: Option<&str>,
    steam_data: Option<&Value>,
    xbox_doc: Option<&Value>,
    steam_cache_dir: Option<&Path>,
    steamcmd_slot: &mut Option<Option<Value>>,
    lang: &str,
    settings: &AppSettings,
    min_height: u32,
    artwork_dir: &Path,
) -> Option<PathBuf> {
    // 0. Local Steam cache: hold 2x (`>= 1000p`) at rank 2 and 1x (`1920x620`) at rank 6
    let mut deferred_local_2x: Option<Vec<u8>> = None;
    let mut deferred_local_1x: Option<Vec<u8>> = None;
    if let (Some(cache_root), Some(aid)) = (steam_cache_dir, app_id) {
        if let Some(cached_path) = read_cached_steam_file(
            &cache_root.join(aid),
            &["library_hero_2x.jpg", "library_hero.jpg"],
        ) {
            if let Ok(bytes) = fs::read(&cached_path) {
                if let Some((w, h)) = tile_dimensions(&bytes) {
                    if art_is_usable(w, h, true) && h >= min_height {
                        if h >= CRISP_HERO_HEIGHT {
                            deferred_local_2x = Some(bytes);
                        } else {
                            deferred_local_1x = Some(bytes);
                        }
                    }
                }
            }
        }
    }

    let mut candidates = Vec::new();

    // 1. Official Xbox PC 16:9 `SuperHeroArt` (rank 0) / `TitledHeroArt` (rank 1) at up to 4K, shots at rank 5
    if let Some(doc) = xbox_doc {
        let mut heroes = Vec::new();
        let mut shots = Vec::new();
        collect_xbox(doc, &mut heroes, &mut shots);
        for mut h in heroes {
            let sep = if h.url.contains('?') { '&' } else { '?' };
            h.url = format!("{}{sep}w=3840&h=2160&q=90", h.url);
            candidates.push(h); // rank 0 = SuperHeroArt, rank 1 = TitledHeroArt
        }
        for mut s in shots {
            let sep = if s.url.contains('?') { '&' } else { '?' };
            s.url = format!("{}{sep}w=2560&h=1440&q=90", s.url);
            s.rank = 5;
            candidates.push(s);
        }
    }

    // 2. Official Steam `library_hero_2x` (rank 2: steamcmd 2x -> CDN 2x) and 1x fallback (rank 6)
    if let Some(aid) = app_id {
        if deferred_local_2x.is_none() {
            if let Some(info) = fetch_steamcmd_info(aid, steamcmd_slot) {
                for rel in extract_steamcmd_group_rels(info, aid, "library_hero", lang, "image2x") {
                    candidates.push(Candidate {
                        url: format!("https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{aid}/{rel}"),
                        allow_wide: true,
                        rank: 2,
                    });
                }
                if min_height < CRISP_HERO_HEIGHT && deferred_local_1x.is_none() {
                    for rel in extract_steamcmd_group_rels(info, aid, "library_hero", lang, "image")
                    {
                        candidates.push(Candidate {
                            url: format!(
                                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{aid}/{rel}"
                            ),
                            allow_wide: true,
                            rank: 6,
                        });
                    }
                }
            }
            candidates.push(Candidate {
                url: format!(
                    "https://cdn.cloudflare.steamstatic.com/steam/apps/{aid}/library_hero_2x.jpg"
                ),
                allow_wide: true,
                rank: 2,
            });
        }
        if min_height < CRISP_HERO_HEIGHT && deferred_local_1x.is_none() {
            candidates.push(Candidate {
                url: format!(
                    "https://cdn.cloudflare.steamstatic.com/steam/apps/{aid}/library_hero.jpg"
                ),
                allow_wide: true,
                rank: 6,
            });
        }
    }

    // 3. Steam `background_raw` (rank 3) and 16:9 `screenshots` (rank 5)
    if let Some(data) = steam_data {
        candidates.extend(steam_candidates_from_data(data));
    }

    // 4. SteamGridDB `heroes`: 2x / high-res at rank 4, 1x fallback at rank 6
    let token = settings.steamgriddb_api_key.trim();
    if !token.is_empty() {
        for (_, full_url, w, h) in fetch_steamgriddb_candidates(
            title,
            app_id,
            token,
            settings.steamgriddb_nsfw,
            "heroes",
            "",
            8,
        ) {
            let is_hd = h >= CRISP_HERO_HEIGHT || w >= 2560 || (w == 0 && h == 0);
            if !is_hd && min_height >= CRISP_HERO_HEIGHT {
                continue;
            }
            candidates.push(Candidate {
                url: full_url,
                allow_wide: true,
                rank: if is_hd { 4 } else { 6 },
            });
        }
    }

    candidates.sort_by_key(|candidate| candidate.rank);
    for candidate in candidates {
        if candidate.rank >= 2 {
            if let Some(bytes) = deferred_local_2x.take() {
                return write_banner_bytes(id, extension(&bytes), &bytes, artwork_dir);
            }
        }
        if candidate.rank >= 6 {
            if let Some(bytes) = deferred_local_1x.take() {
                return write_banner_bytes(id, extension(&bytes), &bytes, artwork_dir);
            }
        }
        let Some(bytes) = get_bytes(&candidate.url) else {
            continue;
        };
        let Some((width, height)) = tile_dimensions(&bytes) else {
            continue;
        };
        if height < min_height || !art_is_usable(width, height, candidate.allow_wide) {
            continue;
        }
        return write_banner_bytes(id, extension(&bytes), &bytes, artwork_dir);
    }
    if let Some(bytes) = deferred_local_2x.or(deferred_local_1x) {
        return write_banner_bytes(id, extension(&bytes), &bytes, artwork_dir);
    }
    None
}

fn save_best_tile(
    job: &MetadataJob,
    app_id: Option<&str>,
    steamcmd_slot: &mut Option<Option<Value>>,
    xbox_slot: &mut Option<Option<Value>>,
    lang: &str,
    settings: &AppSettings,
    artwork_dir: &Path,
) -> Option<PathBuf> {
    // 1. Official Steam `clienticon.ico` (>= 128x128 square layer)
    if let Some(id) = app_id {
        if let Some(info) = fetch_steamcmd_info(id, steamcmd_slot) {
            if let Some(hash) = extract_steamcmd_clienticon(info, id) {
                for url in [
                    format!("https://shared.akamai.steamstatic.com/community_assets/images/apps/{id}/{hash}.ico"),
                    format!("https://cdn.cloudflare.steamstatic.com/steamcommunity/public/images/apps/{id}/{hash}.ico"),
                ] {
                    if let Some(img) = get_bytes(&url).and_then(|b| decode_best_icon_bytes(&b)) {
                        if is_square_tile(img.width(), img.height()) {
                            return save_tile_png(&job.id, img, artwork_dir);
                        }
                    }
                }
            }
        }
    }

    // 2. Existing local `game.icon` (>= 128x128 square)
    if !job.local_icon.is_empty() {
        if let Some(img) = fs::read(&job.local_icon)
            .ok()
            .and_then(|b| decode_best_icon_bytes(&b))
        {
            if is_square_tile(img.width(), img.height()) {
                return save_tile_png(&job.id, img, artwork_dir);
            }
        }
    }

    // 3. Official Xbox PC `BoxArt` (1:1 square)
    if xbox_slot.is_none() {
        *xbox_slot =
            Some(xbox_product_id(&job.title).and_then(|pid| fetch_xbox_product(&pid, lang)));
    }
    if let Some(doc) = xbox_slot.as_ref().and_then(Option::as_ref) {
        let mut tiles = Vec::new();
        collect_xbox_tiles(doc, &mut tiles);
        tiles.sort_by_key(|candidate| candidate.rank);
        for candidate in tiles {
            let sep = if candidate.url.contains('?') {
                '&'
            } else {
                '?'
            };
            let sized = format!("{}{sep}w=512&h=512&q=90", candidate.url);
            if let Some(img) = get_bytes(&sized)
                .or_else(|| get_bytes(&candidate.url))
                .and_then(|b| decode_best_icon_bytes(&b))
            {
                if is_square_tile(img.width(), img.height()) {
                    return save_tile_png(&job.id, img, artwork_dir);
                }
            }
        }
    }

    // 4. SteamGridDB v2 fallback (icons >= 128x128 first, then 1:1 square grids)
    let token = settings.steamgriddb_api_key.trim();
    if !token.is_empty() {
        if let Some(img) =
            fetch_steamgriddb_tile(&job.title, app_id, token, settings.steamgriddb_nsfw)
        {
            return save_tile_png(&job.id, img, artwork_dir);
        }
    }

    None
}

fn save_tile_png(id: &str, img: image::DynamicImage, artwork_dir: &Path) -> Option<PathBuf> {
    let normalized = if img.width() > TILE_SAVE_EDGE || img.height() > TILE_SAVE_EDGE {
        let (nw, nh) = fit_within(img.width(), img.height(), TILE_SAVE_EDGE, TILE_SAVE_EDGE);
        resize_dynamic_smooth(img, nw, nh)
    } else {
        img
    };
    let dest = artwork_dir.join(format!("{id}-tile.png"));
    normalized
        .save_with_format(&dest, image::ImageFormat::Png)
        .ok()?;
    Some(dest)
}

fn fetch_steamgriddb_tile(
    title: &str,
    app_id: Option<&str>,
    token: &str,
    allow_nsfw: bool,
) -> Option<image::DynamicImage> {
    let nsfw = sgdb_nsfw_param(allow_nsfw);
    let mut targets = Vec::new();
    if let Some(id) = app_id {
        targets.push(format!("steam/{id}"));
    }
    for step in 0..2 {
        if step == 1 {
            if title.trim().is_empty() {
                break;
            }
            let search_url = format!(
                "https://www.steamgriddb.com/api/v2/search/autocomplete/{}",
                encode_path(title)
            );
            let Some(resp) = get_json_bearer(&search_url, token) else {
                break;
            };
            let Some(game_id) = extract_sgdb_game_id(&resp, title) else {
                break;
            };
            targets.clear();
            targets.push(format!("game/{game_id}"));
        }
        let Some(target) = targets.first() else {
            continue;
        };

        let icons_url = format!(
            "https://www.steamgriddb.com/api/v2/icons/{target}?types=static&humor=false&nsfw={nsfw}"
        );
        if let Some(resp) = get_json_bearer(&icons_url, token) {
            for url in extract_sgdb_asset_urls(&resp, 6) {
                if let Some(img) = get_bytes(&url).and_then(|b| decode_best_icon_bytes(&b)) {
                    if is_square_tile(img.width(), img.height()) {
                        return Some(img);
                    }
                }
            }
        }

        let grids_url = format!(
            "https://www.steamgriddb.com/api/v2/grids/{target}?dimensions=512x512,1024x1024&types=static&humor=false&nsfw={nsfw}"
        );
        if let Some(resp) = get_json_bearer(&grids_url, token) {
            for url in extract_sgdb_asset_urls(&resp, 4) {
                if let Some(img) = get_bytes(&url).and_then(|b| decode_best_icon_bytes(&b)) {
                    if is_square_tile(img.width(), img.height()) {
                        return Some(img);
                    }
                }
            }
        }
    }
    None
}

fn fetch_best_logo(
    id: &str,
    title: &str,
    app_id: Option<&str>,
    lang: &str,
    artwork_dir: &Path,
    steam_cache_dir: Option<&Path>,
    steamcmd_slot: &mut Option<Option<Value>>,
    settings: &AppSettings,
) -> Option<PathBuf> {
    let dest = artwork_dir.join(format!("{id}-logo.png"));
    if let Some(aid) = app_id {
        if let Some(cache_root) = steam_cache_dir {
            if let Some(bytes) = read_cached_steam_logo(&cache_root.join(aid)) {
                fs::write(&dest, &bytes).ok()?;
                return Some(dest);
            }
        }

        for url in [
            format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{aid}/logo_2x.png"),
            format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{aid}/logo.png"),
        ] {
            if let Some(bytes) = get_bytes(&url).filter(|b| png_has_alpha(b)) {
                fs::write(&dest, &bytes).ok()?;
                return Some(dest);
            }
        }

        if let Some(info) = fetch_steamcmd_info(aid, steamcmd_slot) {
            for rel in extract_steamcmd_logo_rels(info, aid, lang) {
                let url = format!("https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{aid}/{rel}");
                if let Some(bytes) = get_bytes(&url).filter(|b| png_has_alpha(b)) {
                    fs::write(&dest, &bytes).ok()?;
                    return Some(dest);
                }
            }
        }
    }

    let token = settings.steamgriddb_api_key.trim();
    if !token.is_empty() {
        for (_, full_url, _, _) in fetch_steamgriddb_candidates(
            title,
            app_id,
            token,
            settings.steamgriddb_nsfw,
            "logos",
            "",
            5,
        ) {
            if let Some(bytes) = get_bytes(&full_url) {
                if save_logo_bytes(&dest, &bytes) {
                    return Some(dest);
                }
            }
        }
    }
    None
}

fn save_logo_bytes(dest: &Path, bytes: &[u8]) -> bool {
    if png_has_alpha(bytes) {
        return fs::write(dest, bytes).is_ok();
    }
    let Some(img) = decode_best_icon_bytes(bytes) else {
        return false;
    };
    if img.width() < 100 || img.height() < 24 {
        return false;
    }
    let rgba = img.to_rgba8();
    if !rgba.as_raw().chunks_exact(4).any(|px| px[3] < 245) {
        return false;
    }
    let capped = if rgba.width() > 840 || rgba.height() > 336 {
        let (nw, nh) = fit_within(rgba.width(), rgba.height(), 840, 336);
        image::DynamicImage::ImageRgba8(resize_rgba_smooth(&rgba, nw, nh))
    } else {
        let mut clean = rgba;
        bleed_transparent_rgb_1px(&mut clean);
        image::DynamicImage::ImageRgba8(clean)
    };
    capped
        .save_with_format(dest, image::ImageFormat::Png)
        .is_ok()
}

fn read_cached_steam_logo(app_cache: &Path) -> Option<Vec<u8>> {
    let path = read_cached_steam_file(app_cache, &["logo_2x.png", "logo.png"])?;
    let bytes = fs::read(path).ok()?;
    png_has_alpha(&bytes).then_some(bytes)
}

fn extract_xbox_meta(doc: &Value) -> (Vec<String>, String) {
    let mut genres = Vec::new();
    let product = doc.get("Product").unwrap_or(doc);
    if let Some(props) = product.get("Properties") {
        if let Some(items) = props.get("Categories").and_then(Value::as_array) {
            for item in items.iter().filter_map(Value::as_str) {
                let clean = item.trim();
                if !clean.is_empty() && !genres.iter().any(|g| g == clean) {
                    genres.push(clean.to_string());
                    if genres.len() == 4 {
                        break;
                    }
                }
            }
        }
        if genres.is_empty() {
            if let Some(cat) = props.get("Category").and_then(Value::as_str) {
                let clean = cat.trim();
                if !clean.is_empty() {
                    genres.push(clean.to_string());
                }
            }
        }
    }
    let mut year = String::new();
    find_release_year(product, &mut year);
    (genres, year)
}

fn find_release_year(node: &Value, found: &mut String) {
    if !found.is_empty() {
        return;
    }
    match node {
        Value::Object(fields) => {
            if let Some(raw) = fields.get("OriginalReleaseDate").and_then(Value::as_str) {
                if let Some(year) = extract_year(raw) {
                    *found = year;
                    return;
                }
            }
            for value in fields.values() {
                find_release_year(value, found);
            }
        }
        Value::Array(items) => {
            for value in items {
                find_release_year(value, found);
            }
        }
        _ => {}
    }
}

pub(super) fn movie_stream_url(movie: &Value) -> Option<String> {
    for key in ["hls_h264", "dash_h264"] {
        if let Some(url) = movie
            .get(key)
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
        {
            return Some(url.to_string());
        }
    }
    let id = json_id(movie.get("id")?).filter(|id| !id.is_empty())?;
    Some(format!(
        "https://cdn.akamai.steamstatic.com/steam/apps/{id}/movie_max.mp4"
    ))
}

fn save_trailers(id: &str, steam_data: Option<&Value>, artwork_dir: &Path) -> (Vec<Trailer>, bool) {
    let Some(data) = steam_data else {
        return (Vec::new(), false);
    };
    let Some(movies) = data.get("movies").and_then(Value::as_array) else {
        return (Vec::new(), true);
    };
    let mut saved = Vec::new();
    let mut failed = false;
    for (index, movie) in movies.iter().take(2).enumerate() {
        let Some(thumb) = movie
            .get("thumbnail")
            .and_then(Value::as_str)
            .filter(|url| !url.is_empty())
        else {
            continue;
        };
        let Some(url) = movie_stream_url(movie) else {
            failed = true;
            continue;
        };
        let Some(poster_bytes) = get_bytes(thumb) else {
            failed = true;
            continue;
        };
        if image_size(&poster_bytes).is_none() {
            failed = true;
            continue;
        }
        let poster_path =
            artwork_dir.join(format!("{id}-trailer-{index}.{}", extension(&poster_bytes)));
        if fs::write(&poster_path, poster_bytes).is_ok() {
            saved.push(Trailer {
                poster: poster_path.to_string_lossy().into_owned(),
                url,
            });
        } else {
            failed = true;
        }
    }
    (saved, !failed)
}

fn save_screenshots(
    id: &str,
    steam_data: Option<&Value>,
    xbox_doc: Option<&Value>,
    artwork_dir: &Path,
) -> Vec<PathBuf> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(data) = steam_data {
        if let Some(shots) = data.get("screenshots").and_then(Value::as_array) {
            for shot in shots.iter().take(4) {
                let full = shot.get("path_full").and_then(Value::as_str).unwrap_or("");
                let thumb = shot
                    .get("path_thumbnail")
                    .and_then(Value::as_str)
                    .unwrap_or(full);
                if !full.is_empty() {
                    pairs.push((thumb.to_string(), full.to_string()));
                }
            }
        }
    }
    if pairs.is_empty() {
        if let Some(doc) = xbox_doc {
            let mut heroes = Vec::new();
            let mut shots = Vec::new();
            collect_xbox(doc, &mut heroes, &mut shots);
            for shot in shots.into_iter().take(4) {
                let sep = if shot.url.contains('?') { '&' } else { '?' };
                let thumb = format!("{}{sep}w=640&h=360&q=85", shot.url);
                let full = format!("{}{sep}w=1920&h=1080&q=85", shot.url);
                pairs.push((thumb, full));
            }
        }
    }

    let mut saved = Vec::new();
    for (index, (thumb_url, full_url)) in pairs.into_iter().take(4).enumerate() {
        let Some(full_bytes) = get_bytes(&full_url) else {
            continue;
        };
        let Some((w, h)) = image_size(&full_bytes) else {
            continue;
        };
        if w <= h || w < 600 {
            continue;
        }
        let thumb_bytes = get_bytes(&thumb_url)
            .filter(|b| image_size(b).is_some())
            .unwrap_or_else(|| full_bytes.clone());
        let ext = extension(&full_bytes);
        let full_path = artwork_dir.join(format!("{id}-shot-{index}.{ext}"));
        let thumb_path = shot_thumb_path(&full_path);
        if fs::write(&full_path, &full_bytes).is_ok()
            && fs::write(&thumb_path, &thumb_bytes).is_ok()
        {
            saved.push(full_path);
        }
    }
    saved
}

fn steam_app_id(game: &Game) -> Option<String> {
    if game.kind == GameKind::Steam
        && game.path.chars().all(|ch| ch.is_ascii_digit())
        && !game.path.is_empty()
    {
        Some(game.path.clone())
    } else {
        None
    }
}

pub(super) fn write_banner_bytes(
    id: &str,
    ext: &str,
    bytes: &[u8],
    artwork_dir: &Path,
) -> Option<PathBuf> {
    fs::create_dir_all(artwork_dir).ok()?;
    for other in ["jpg", "png", "webp"] {
        if other != ext {
            let _ = fs::remove_file(artwork_dir.join(format!("{id}-background.{other}")));
        }
    }
    let dest = artwork_dir.join(format!("{id}-background.{ext}"));
    fs::write(&dest, bytes).ok()?;
    Some(dest)
}

fn steam_app_for_title(title: &str) -> Option<String> {
    let items = storesearch_items(title)?;
    for item in items.iter().take(5) {
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        if titles_match(title, name) {
            return item.get("id").and_then(json_id);
        }
    }
    None
}

fn extension(bytes: &[u8]) -> &'static str {
    raster_file_extension(bytes).unwrap_or("jpg")
}

#[cfg(test)]
mod tests {
    use super::movie_stream_url;

    #[test]
    fn movie_stream_url_prefers_hls_and_falls_back_to_the_mp4() {
        let movie = serde_json::json!({
            "id": 257482185,
            "hls_h264": "https://video.example/hls.m3u8",
            "dash_h264": "https://video.example/dash.mpd"
        });
        assert_eq!(
            movie_stream_url(&movie).as_deref(),
            Some("https://video.example/hls.m3u8")
        );
        let dash = serde_json::json!({"dash_h264": "https://video.example/dash.mpd"});
        assert_eq!(
            movie_stream_url(&dash).as_deref(),
            Some("https://video.example/dash.mpd")
        );
        let old = serde_json::json!({"id": 256892239});
        assert_eq!(
            movie_stream_url(&old).as_deref(),
            Some("https://cdn.akamai.steamstatic.com/steam/apps/256892239/movie_max.mp4")
        );
        assert!(movie_stream_url(&serde_json::json!({"thumbnail": "http://t"})).is_none());
    }
}
