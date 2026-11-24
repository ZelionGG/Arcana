use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::model::{AppSettings, ArtMode, Game, GameKind, Library};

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
    pub fn badge(self) -> &'static str {
        match self {
            Self::Current => "Actuel",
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

struct Candidate {
    url: String,
    allow_wide: bool,
    rank: u8,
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
}

#[derive(Debug, Default)]
pub struct FetchedMetadata {
    pub tile: Option<PathBuf>,
    pub banner: Option<PathBuf>,
    pub logo: Option<PathBuf>,
    pub genres: Vec<String>,
    pub release_year: String,
    pub screenshots: Vec<PathBuf>,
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
            if !(need_tile || need_banner || need_logo || need_meta || need_shots) {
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

pub fn shot_thumb_path(path: &Path) -> PathBuf {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("shot");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("jpg");
    path.with_file_name(format!("{stem}-thumb.{ext}"))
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
        if job.need_banner || job.need_meta || job.need_shots {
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

fn fetch_steamcmd_info<'a>(app_id: &str, slot: &'a mut Option<Option<Value>>) -> Option<&'a Value> {
    if slot.is_none() {
        let info_url = format!("https://api.steamcmd.net/v1/info/{app_id}");
        let parsed = get_bytes(&info_url).and_then(|bytes| serde_json::from_slice(&bytes).ok());
        *slot = Some(parsed);
    }
    slot.as_ref().and_then(Option::as_ref)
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

fn extract_steamcmd_clienticon(info: &Value, app_id: &str) -> Option<String> {
    let raw = info
        .get("data")?
        .get(app_id)?
        .get("common")?
        .get("clienticon")?
        .as_str()?
        .trim();
    (!raw.is_empty() && raw.chars().all(|ch| ch.is_ascii_hexdigit())).then(|| raw.to_string())
}

fn sgdb_nsfw_param(allow_nsfw: bool) -> &'static str {
    if allow_nsfw {
        "any"
    } else {
        "false"
    }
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

fn extract_sgdb_game_id(resp: &Value, title: &str) -> Option<String> {
    let items = resp.get("data")?.as_array()?;
    for item in items {
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        if titles_match(title, name) {
            if let Some(id) = item.get("id").and_then(json_id) {
                return Some(id);
            }
        }
    }
    items
        .first()
        .and_then(|item| item.get("id"))
        .and_then(json_id)
}

fn extract_sgdb_asset_urls(resp: &Value, limit: usize) -> Vec<String> {
    let Some(items) = resp.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    for item in items {
        let w = item.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
        let h = item.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
        if (w > 0 && w < MIN_TILE_EDGE) || (h > 0 && h < MIN_TILE_EDGE) {
            continue;
        }
        if w > 0 && h > 0 && !is_square_aspect(w, h) {
            continue;
        }
        if let Some(url) = item
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
        {
            urls.push(url.to_string());
            if urls.len() >= limit {
                break;
            }
        }
    }
    urls
}

fn fetch_steamgriddb_candidates(
    title: &str,
    app_id: Option<&str>,
    token: &str,
    allow_nsfw: bool,
    endpoint: &str,
    extra_query: &str,
    limit: usize,
) -> Vec<(String, String, u32, u32)> {
    let nsfw = sgdb_nsfw_param(allow_nsfw);
    let mut resolved_game_id: Option<String> = None;
    for step in 0..2 {
        let target = if step == 0 {
            let Some(id) = app_id else {
                continue;
            };
            format!("steam/{id}")
        } else {
            if resolved_game_id.is_none() {
                if title.trim().is_empty() {
                    break;
                }
                let search_url = format!(
                    "https://www.steamgriddb.com/api/v2/search/autocomplete/{}",
                    encode_path(title)
                );
                resolved_game_id = get_json_bearer(&search_url, token)
                    .and_then(|resp| extract_sgdb_game_id(&resp, title));
            }
            let Some(ref gid) = resolved_game_id else {
                break;
            };
            format!("game/{gid}")
        };

        let url = format!(
            "https://www.steamgriddb.com/api/v2/{endpoint}/{target}?types=static&humor=false&nsfw={nsfw}{extra_query}"
        );
        if let Some(resp) = get_json_bearer(&url, token) {
            let items = if endpoint == "heroes" {
                extract_sgdb_heroes(&resp, limit)
            } else {
                extract_sgdb_items(&resp, limit)
            };
            if !items.is_empty() {
                return items;
            }
        }
    }
    Vec::new()
}

fn extract_sgdb_items(resp: &Value, limit: usize) -> Vec<(String, String, u32, u32)> {
    let Some(items) = resp.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(full) = item
            .get("url")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
        else {
            continue;
        };
        let thumb = item
            .get("thumb")
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
            .unwrap_or(full);
        let w = item.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
        let h = item.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
        out.push((thumb.to_string(), full.to_string(), w, h));
        if out.len() >= limit {
            break;
        }
    }
    out
}

fn extract_sgdb_heroes(resp: &Value, limit: usize) -> Vec<(String, String, u32, u32)> {
    let mut pool = extract_sgdb_items(resp, limit.max(24));
    pool.sort_by_key(|(_, _, w, h)| {
        if *h >= CRISP_HERO_HEIGHT || *w >= 2560 {
            0u8
        } else {
            1u8
        }
    });
    pool.truncate(limit);
    pool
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

fn read_cached_steam_file(app_cache: &Path, names: &[&str]) -> Option<PathBuf> {
    if !app_cache.is_dir() {
        return None;
    }
    for name in names {
        let direct = app_cache.join(name);
        if direct.is_file() {
            return Some(direct);
        }
    }
    let entries = fs::read_dir(app_cache).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn read_cached_steam_logo(app_cache: &Path) -> Option<Vec<u8>> {
    let path = read_cached_steam_file(app_cache, &["logo_2x.png", "logo.png"])?;
    let bytes = fs::read(path).ok()?;
    png_has_alpha(&bytes).then_some(bytes)
}

fn extract_steamcmd_logo_rels(info: &Value, app_id: &str, lang: &str) -> Vec<String> {
    extract_steamcmd_asset_rels(info, app_id, "library_logo", lang)
}

fn extract_steamcmd_asset_rels(
    info: &Value,
    app_id: &str,
    asset_key: &str,
    lang: &str,
) -> Vec<String> {
    let mut out = extract_steamcmd_group_rels(info, app_id, asset_key, lang, "image2x");
    for rel in extract_steamcmd_group_rels(info, app_id, asset_key, lang, "image") {
        if !out.iter().any(|existing| existing == &rel) {
            out.push(rel);
        }
    }
    out
}

fn extract_steamcmd_group_rels(
    info: &Value,
    app_id: &str,
    asset_key: &str,
    lang: &str,
    group: &str,
) -> Vec<String> {
    let Some(map) = info
        .get("data")
        .and_then(|d| d.get(app_id))
        .and_then(|a| a.get("common"))
        .and_then(|c| c.get("library_assets_full"))
        .and_then(|l| l.get(asset_key))
        .and_then(|a| a.get(group))
    else {
        return Vec::new();
    };
    let steam_lang = if lang == "fr" { "french" } else { "english" };
    let mut out = Vec::new();
    for key in [steam_lang, "english"] {
        if let Some(rel) = map.get(key).and_then(Value::as_str) {
            if !rel.is_empty() && !out.iter().any(|existing| existing == rel) {
                out.push(rel.to_string());
            }
        }
    }
    out
}

fn extract_steam_meta(data: &Value) -> (Vec<String>, String) {
    let mut genres = Vec::new();
    if let Some(items) = data.get("genres").and_then(Value::as_array) {
        for item in items {
            if let Some(desc) = item.get("description").and_then(Value::as_str) {
                let clean = desc.trim();
                if !clean.is_empty() && !genres.iter().any(|g| g == clean) {
                    genres.push(clean.to_string());
                    if genres.len() == 4 {
                        break;
                    }
                }
            }
        }
    }
    let year = data
        .get("release_date")
        .and_then(|r| r.get("date"))
        .and_then(Value::as_str)
        .and_then(extract_year)
        .unwrap_or_default();
    (genres, year)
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

fn extract_year(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.len() < 4 {
        return None;
    }
    for idx in 0..=bytes.len() - 4 {
        let slice = &bytes[idx..idx + 4];
        if !slice.iter().all(u8::is_ascii_digit) {
            continue;
        }
        let prev_digit = idx > 0 && bytes[idx - 1].is_ascii_digit();
        let next_digit = idx + 4 < bytes.len() && bytes[idx + 4].is_ascii_digit();
        if prev_digit || next_digit {
            continue;
        }
        let candidate = std::str::from_utf8(slice).ok()?;
        if let Ok(year) = candidate.parse::<u32>() {
            if (1970..=2099).contains(&year) {
                return Some(candidate.to_string());
            }
        }
    }
    None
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

pub fn is_square_tile(width: u32, height: u32) -> bool {
    width >= MIN_TILE_EDGE && height >= MIN_TILE_EDGE && is_square_aspect(width, height)
}

fn is_square_aspect(width: u32, height: u32) -> bool {
    width > 0 && height > 0 && width * 10 >= height * 9 && height * 10 >= width * 9
}

pub fn tile_art_is_ready(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    tile_dimensions(&bytes).is_some_and(|(w, h)| is_square_tile(w, h))
}

fn banner_dimensions(path: &str) -> Option<(u32, u32)> {
    if path.is_empty() || path.contains("-wallpaper.") {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let (width, height) = tile_dimensions(&bytes)?;
    art_is_usable(width, height, true).then_some((width, height))
}

fn banner_is_ready(path: &str) -> bool {
    banner_dimensions(path).is_some()
}

fn banner_is_crisp(path: &str) -> bool {
    banner_dimensions(path).is_some_and(|(_, height)| height >= CRISP_HERO_HEIGHT)
}

fn write_banner_bytes(id: &str, ext: &str, bytes: &[u8], artwork_dir: &Path) -> Option<PathBuf> {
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

fn logo_is_ready(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    fs::read(path)
        .ok()
        .is_some_and(|bytes| png_has_alpha(&bytes))
}

fn shots_are_ready(paths: &[String]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|raw| {
            let full = Path::new(raw);
            full.is_file() && shot_thumb_path(full).is_file()
        })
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

pub fn is_wallpaper(width: u32, height: u32) -> bool {
    is_screen(width, height)
}

fn is_screen(width: u32, height: u32) -> bool {
    height > 0
        && width >= MIN_WIDTH
        && height >= MIN_HEIGHT
        && width * 20 <= height * 41
        && width > height
}

fn art_is_usable(width: u32, height: u32, allow_wide: bool) -> bool {
    if is_screen(width, height) {
        return true;
    }
    allow_wide && width >= SHARP_WIDTH && height >= 600 && width > height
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

fn steam_app_for_title(title: &str) -> Option<String> {
    if title.trim().is_empty() {
        return None;
    }
    let url = format!(
        "https://store.steampowered.com/api/storesearch/?term={}&l=english",
        encode(title)
    );
    let value: Value = serde_json::from_slice(&get_bytes(&url)?).ok()?;
    let items = value.get("items")?.as_array()?;
    for item in items.iter().take(5) {
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        if titles_match(title, name) {
            return item.get("id").and_then(json_id);
        }
    }
    None
}

fn fetch_steam_appdetails(app_id: &str, lang: &str) -> Option<Value> {
    let steam_lang = if lang == "fr" { "french" } else { "english" };
    let url =
        format!("https://store.steampowered.com/api/appdetails?appids={app_id}&l={steam_lang}");
    let value: Value = serde_json::from_slice(&get_bytes(&url)?).ok()?;
    value.get(app_id)?.get("data").cloned()
}

fn steam_candidates_from_data(data: &Value) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    if let Some(raw) = data.get("background_raw").and_then(Value::as_str) {
        if !raw.is_empty() {
            candidates.push(Candidate {
                url: raw.to_string(),
                allow_wide: false,
                rank: 3,
            });
        }
    }
    if let Some(shots) = data.get("screenshots").and_then(Value::as_array) {
        for shot in shots.iter().take(4) {
            if let Some(full) = shot.get("path_full").and_then(Value::as_str) {
                if !full.is_empty() {
                    candidates.push(Candidate {
                        url: full.to_string(),
                        allow_wide: false,
                        rank: 5,
                    });
                }
            }
        }
    }
    candidates
}

fn xbox_product_id(title: &str) -> Option<String> {
    if title.trim().is_empty() {
        return None;
    }
    let url = format!(
        "https://storeedgefd.dsx.mp.microsoft.com/v9.0/pages/searchResults?market=US&locale=en-US&deviceFamily=Windows.Desktop&query={}",
        encode(title)
    );
    let value: Value = serde_json::from_slice(&get_bytes(&url)?).ok()?;
    let mut found = None;
    find_product(&value, title, &mut found);
    found
}

fn find_product(node: &Value, title: &str, found: &mut Option<String>) {
    if found.is_some() {
        return;
    }
    match node {
        Value::Object(fields) => {
            let name = fields.get("Title").and_then(Value::as_str).unwrap_or("");
            if titles_match(title, name) {
                if let Some(id) = fields.get("ProductId").and_then(Value::as_str) {
                    if !id.is_empty() {
                        *found = Some(id.to_string());
                        return;
                    }
                }
            }
            for value in fields.values() {
                find_product(value, title, found);
            }
        }
        Value::Array(items) => {
            for value in items {
                find_product(value, title, found);
            }
        }
        _ => {}
    }
}

fn fetch_xbox_product(product_id: &str, lang: &str) -> Option<Value> {
    let (market, locale) = if lang == "fr" {
        ("FR", "fr-FR")
    } else {
        ("US", "en-US")
    };
    let url = format!("https://displaycatalog.mp.microsoft.com/v7.0/products/{product_id}?market={market}&languages={locale}");
    serde_json::from_slice::<Value>(&get_bytes(&url)?).ok()
}

fn collect_xbox(node: &Value, heroes: &mut Vec<Candidate>, shots: &mut Vec<Candidate>) {
    match node {
        Value::Object(fields) => {
            let purpose = fields
                .get("ImagePurpose")
                .and_then(Value::as_str)
                .unwrap_or("");
            let uri = fields.get("Uri").and_then(Value::as_str).unwrap_or("");
            let width = fields.get("Width").and_then(Value::as_u64).unwrap_or(0) as u32;
            let height = fields.get("Height").and_then(Value::as_u64).unwrap_or(0) as u32;
            if !uri.is_empty() && (width == 0 || is_screen(width, height)) {
                let url = if let Some(rest) = uri.strip_prefix("//") {
                    format!("https://{rest}")
                } else {
                    uri.to_string()
                };
                if let Some(rank) = match purpose {
                    "SuperHeroArt" => Some(0),
                    "TitledHeroArt" => Some(1),
                    "Screenshot" => Some(2),
                    _ => None,
                } {
                    let candidate = Candidate {
                        url,
                        allow_wide: false,
                        rank,
                    };
                    if rank < 2 {
                        heroes.push(candidate);
                    } else {
                        shots.push(candidate);
                    }
                }
            }
            for value in fields.values() {
                collect_xbox(value, heroes, shots);
            }
        }
        Value::Array(items) => {
            for value in items {
                collect_xbox(value, heroes, shots);
            }
        }
        _ => {}
    }
}

fn collect_xbox_tiles(node: &Value, tiles: &mut Vec<Candidate>) {
    match node {
        Value::Object(fields) => {
            let purpose = fields
                .get("ImagePurpose")
                .and_then(Value::as_str)
                .unwrap_or("");
            let uri = fields.get("Uri").and_then(Value::as_str).unwrap_or("");
            let width = fields.get("Width").and_then(Value::as_u64).unwrap_or(0) as u32;
            let height = fields.get("Height").and_then(Value::as_u64).unwrap_or(0) as u32;
            let square_ok = (width == 0 && height == 0) || is_square_tile(width, height);
            if !uri.is_empty() && square_ok {
                if let Some(rank) = match purpose {
                    "BoxArt" => Some(0),
                    "FeaturePromotionalSquareArt" => Some(1),
                    _ => None,
                } {
                    let url = if let Some(rest) = uri.strip_prefix("//") {
                        format!("https://{rest}")
                    } else {
                        uri.to_string()
                    };
                    tiles.push(Candidate {
                        url,
                        allow_wide: false,
                        rank,
                    });
                }
            }
            for value in fields.values() {
                collect_xbox_tiles(value, tiles);
            }
        }
        Value::Array(items) => {
            for value in items {
                collect_xbox_tiles(value, tiles);
            }
        }
        _ => {}
    }
}

fn json_id(value: &Value) -> Option<String> {
    value
        .as_u64()
        .map(|id| id.to_string())
        .or_else(|| value.as_str().map(str::to_string))
}

fn get_bytes(url: &str) -> Option<Vec<u8>> {
    get_bytes_capped(url, 16 * 1024 * 1024)
}

fn get_bytes_capped(url: &str, max_bytes: u64) -> Option<Vec<u8>> {
    let response = ureq::get(url)
        .timeout(Duration::from_secs(12))
        .set("User-Agent", "arcana")
        .call()
        .ok()?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(max_bytes)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.is_empty() {
        None
    } else {
        Some(bytes)
    }
}

fn get_json_bearer(url: &str, token: &str) -> Option<Value> {
    let response = ureq::get(url)
        .timeout(Duration::from_secs(12))
        .set("User-Agent", "arcana")
        .set("Authorization", &format!("Bearer {}", token.trim()))
        .call()
        .ok()?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(8 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn raster_file_extension(bytes: &[u8]) -> Option<&'static str> {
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

fn extension(bytes: &[u8]) -> &'static str {
    raster_file_extension(bytes).unwrap_or("jpg")
}

pub fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    png_size(bytes).or_else(|| jpeg_size(bytes))
}

fn tile_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() >= 22 && &bytes[0..4] == &[0, 0, 1, 0] {
        return ico_best_dimensions(bytes);
    }
    image_size(bytes).or_else(|| {
        image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()
    })
}

fn ico_best_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 22 || &bytes[0..4] != &[0, 0, 1, 0] {
        return None;
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    let dir_end = 6usize.checked_add(count.checked_mul(16)?)?;
    if count == 0 || dir_end > bytes.len() {
        return None;
    }
    let mut best: Option<(u64, u16, u32, u32)> = None;
    for i in 0..count {
        let entry = &bytes[6 + i * 16..6 + (i + 1) * 16];
        let mut w = if entry[0] == 0 {
            256u32
        } else {
            entry[0] as u32
        };
        let mut h = if entry[1] == 0 {
            256u32
        } else {
            entry[1] as u32
        };
        let raw_bpp = u16::from_le_bytes([entry[6], entry[7]]);
        let len = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let off = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let Some(end) = off.checked_add(len) else {
            continue;
        };
        if len == 0 || end > bytes.len() {
            continue;
        }
        let payload = &bytes[off..end];
        if let Some((pw, ph)) = png_size(payload) {
            w = pw;
            h = ph;
        }
        let eff_bpp = if payload.starts_with(b"\x89PNG\r\n\x1a\n") || raw_bpp == 0 {
            32u16.max(raw_bpp)
        } else {
            raw_bpp
        };
        let cand = (w as u64 * h as u64, eff_bpp, w, h);
        if best.is_none_or(|prev| (cand.0, cand.1) > (prev.0, prev.1)) {
            best = Some(cand);
        }
    }
    best.map(|(_, _, w, h)| (w, h))
}

pub fn decode_best_icon_bytes(bytes: &[u8]) -> Option<image::DynamicImage> {
    if bytes.len() >= 22 && &bytes[0..4] == &[0, 0, 1, 0] {
        let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
        if let Some(dir_end) = 6usize.checked_add(count.checked_mul(16)?) {
            if count > 0 && dir_end <= bytes.len() {
                let mut candidates: Vec<(u64, u16, u8, usize)> = Vec::new();
                for i in 0..count {
                    let entry = &bytes[6 + i * 16..6 + (i + 1) * 16];
                    let mut w = if entry[0] == 0 {
                        256u32
                    } else {
                        entry[0] as u32
                    };
                    let mut h = if entry[1] == 0 {
                        256u32
                    } else {
                        entry[1] as u32
                    };
                    let raw_bpp = u16::from_le_bytes([entry[6], entry[7]]);
                    let len =
                        u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
                    let off =
                        u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
                    let Some(end) = off.checked_add(len) else {
                        continue;
                    };
                    if len == 0 || end > bytes.len() {
                        continue;
                    }
                    let payload = &bytes[off..end];
                    let is_png = payload.starts_with(b"\x89PNG\r\n\x1a\n");
                    if let Some((pw, ph)) = png_size(payload) {
                        w = pw;
                        h = ph;
                    }
                    let eff_bpp = if is_png || raw_bpp == 0 {
                        32u16.max(raw_bpp)
                    } else {
                        raw_bpp
                    };
                    candidates.push((w as u64 * h as u64, eff_bpp, u8::from(is_png), i));
                }
                candidates.sort_by(|a, b| b.cmp(a));
                for (_, _, _, idx) in candidates {
                    let entry = &bytes[6 + idx * 16..6 + (idx + 1) * 16];
                    let len =
                        u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
                    let off =
                        u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
                    let payload = &bytes[off..off + len];
                    if payload.starts_with(b"\x89PNG\r\n\x1a\n") {
                        if let Ok(img) =
                            image::load_from_memory_with_format(payload, image::ImageFormat::Png)
                        {
                            return Some(img);
                        }
                    } else {
                        let mut single = Vec::with_capacity(22 + payload.len());
                        single.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
                        single.extend_from_slice(&entry[0..12]);
                        single.extend_from_slice(&22u32.to_le_bytes());
                        single.extend_from_slice(payload);
                        if let Ok(img) =
                            image::load_from_memory_with_format(&single, image::ImageFormat::Ico)
                        {
                            return Some(img);
                        }
                    }
                }
            }
        }
    }
    image::load_from_memory(bytes).ok()
}

fn decode_image_file(path: &Path) -> Option<image::DynamicImage> {
    if !path.is_file() {
        return None;
    }
    let reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    if reader.format() == Some(image::ImageFormat::Ico) {
        let bytes = fs::read(path).ok()?;
        return decode_best_icon_bytes(&bytes);
    }
    reader.decode().ok()
}

pub fn cap_hero_rgb(img: image::DynamicImage, max_w: u32, max_h: u32) -> RawPixels {
    let resized = if img.width() > max_w || img.height() > max_h {
        let (nw, nh) = fit_within(img.width(), img.height(), max_w, max_h);
        resize_dynamic_smooth(img, nw, nh)
    } else {
        img
    };
    let rgb = resized.into_rgb8();
    let (width, height) = (rgb.width(), rgb.height());
    RawPixels {
        bytes: rgb.into_raw(),
        width,
        height,
        rgba: false,
    }
}

pub fn prepare_stage_hero_rgb(img: image::DynamicImage) -> RawPixels {
    let (w, h) = (img.width(), img.height());
    if w > HERO_MAX_W || h > HERO_MAX_H {
        return cap_hero_rgb(img, HERO_MAX_W, HERO_MAX_H);
    }
    if w >= MIN_WIDTH && h >= 600 && h < 1080 {
        let scale_h = 1240.0 / (h as f32);
        let scale_w = (HERO_MAX_W as f32) / (w as f32);
        let scale = scale_h.min(scale_w).min(2.0);
        if scale > 1.05 {
            let nw = ((w as f32) * scale).round() as u32;
            let nh = ((h as f32) * scale).round() as u32;
            let rgb = img
                .resize_exact(nw, nh, image::imageops::FilterType::CatmullRom)
                .into_rgb8();
            let (width, height) = (rgb.width(), rgb.height());
            return RawPixels {
                bytes: rgb.into_raw(),
                width,
                height,
                rgba: false,
            };
        }
    }
    let rgb = img.into_rgb8();
    let (width, height) = (rgb.width(), rgb.height());
    RawPixels {
        bytes: rgb.into_raw(),
        width,
        height,
        rgba: false,
    }
}

fn cover_ceiling_dims(w: u32, h: u32, viewport_w: u32, viewport_h: u32) -> (u32, u32) {
    let ceil_w = (((viewport_w.max(640) as f32) * 1.15).round() as u32).clamp(640, HERO_MAX_W);
    let ceil_h = (((viewport_h.max(360) as f32) * 1.15).round() as u32).clamp(360, HERO_MAX_H);
    let excess = ((w as f32) / (ceil_w as f32)).min((h as f32) / (ceil_h as f32));
    let (cw, ch) = if excess > 1.02 {
        (
            (((w as f32) / excess).round() as u32).max(1),
            (((h as f32) / excess).round() as u32).max(1),
        )
    } else {
        (w, h)
    };
    fit_within(cw, ch, HERO_MAX_W, HERO_MAX_H)
}

pub fn prepare_stage_hero_rgb_for_viewport(
    img: image::DynamicImage,
    viewport_w: u32,
    viewport_h: u32,
) -> RawPixels {
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return RawPixels {
            bytes: Vec::new(),
            width: 0,
            height: 0,
            rgba: false,
        };
    }
    let (target_w, target_h) = cover_ceiling_dims(w, h, viewport_w, viewport_h);
    if target_w < w || target_h < h {
        let rgb = resize_dynamic_smooth(img, target_w, target_h).into_rgb8();
        let (width, height) = (rgb.width(), rgb.height());
        return RawPixels {
            bytes: rgb.into_raw(),
            width,
            height,
            rgba: false,
        };
    }
    let ceil_h = (((viewport_h.max(360) as f32) * 1.15).round() as u32).clamp(360, HERO_MAX_H);
    if w >= MIN_WIDTH && h >= 600 && h < 1080 && h < ceil_h {
        let desired_h = ceil_h.min(1240);
        let scale_h = (desired_h as f32) / (h as f32);
        let scale_w = (HERO_MAX_W as f32) / (w as f32);
        let scale = scale_h.min(scale_w).min(2.0);
        if scale > 1.05 {
            let nw = ((w as f32) * scale).round() as u32;
            let nh = ((h as f32) * scale).round() as u32;
            let rgb = img
                .resize_exact(nw, nh, image::imageops::FilterType::CatmullRom)
                .into_rgb8();
            let (width, height) = (rgb.width(), rgb.height());
            return RawPixels {
                bytes: rgb.into_raw(),
                width,
                height,
                rgba: false,
            };
        }
    }
    let rgb = img.into_rgb8();
    let (width, height) = (rgb.width(), rgb.height());
    RawPixels {
        bytes: rgb.into_raw(),
        width,
        height,
        rgba: false,
    }
}

pub fn scale_hero_raw_for_viewport(raw: &RawPixels, viewport_w: u32, viewport_h: u32) -> RawPixels {
    if raw.rgba || raw.width == 0 || raw.height == 0 {
        return raw.clone();
    }
    let (target_w, target_h) = cover_ceiling_dims(raw.width, raw.height, viewport_w, viewport_h);
    if target_w >= raw.width && target_h >= raw.height {
        return raw.clone();
    }
    let Some(src) = image::RgbImage::from_raw(raw.width, raw.height, raw.bytes.clone()) else {
        return raw.clone();
    };
    let resized = resize_rgb_smooth(&src, target_w, target_h);
    let (width, height) = (resized.width(), resized.height());
    RawPixels {
        bytes: resized.into_raw(),
        width,
        height,
        rgba: false,
    }
}

pub fn load_hero_rgb(path: &str) -> Option<RawPixels> {
    if path.is_empty() {
        return None;
    }
    let img = decode_image_file(Path::new(path))?;
    Some(prepare_stage_hero_rgb(img))
}

pub fn load_hero_rgb_for_viewport(
    path: &str,
    viewport_w: u32,
    viewport_h: u32,
) -> Option<RawPixels> {
    if path.is_empty() {
        return None;
    }
    let img = decode_image_file(Path::new(path))?;
    Some(prepare_stage_hero_rgb_for_viewport(
        img, viewport_w, viewport_h,
    ))
}

pub fn trim_logo_rgba(src_rgba: &[u8], w: u32, h: u32) -> Option<RawPixels> {
    if w == 0 || h == 0 || src_rgba.len() != (w as usize) * (h as usize) * 4 {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for y in 0..h {
        let row = (y * w) as usize;
        for x in 0..w {
            if src_rgba[(row + x as usize) * 4 + 3] > 4 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    if x0 == 0 && y0 == 0 && x1 == w && y1 == h {
        return Some(RawPixels {
            bytes: src_rgba.to_vec(),
            width: w,
            height: h,
            rgba: true,
        });
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut out = vec![0u8; (cw as usize) * (ch as usize) * 4];
    let row_bytes = (cw as usize) * 4;
    for y in 0..ch {
        let src_start = (((y0 + y) * w + x0) as usize) * 4;
        let dst_start = (y as usize) * row_bytes;
        out[dst_start..dst_start + row_bytes]
            .copy_from_slice(&src_rgba[src_start..src_start + row_bytes]);
    }
    Some(RawPixels {
        bytes: out,
        width: cw,
        height: ch,
        rgba: true,
    })
}

pub fn load_trimmed_logo_rgba(path: &str) -> Option<RawPixels> {
    load_trimmed_logo_rgba_scaled(path, 840, 336)
}

pub fn load_trimmed_logo_rgba_scaled(path: &str, max_w: u32, max_h: u32) -> Option<RawPixels> {
    if path.is_empty() {
        return None;
    }
    let rgba = decode_image_file(Path::new(path))?.into_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let trimmed = trim_logo_rgba(rgba.as_raw(), w, h)?;
    Some(scale_logo_raw(trimmed, max_w, max_h))
}

pub fn scale_logo_raw(raw: RawPixels, max_w: u32, max_h: u32) -> RawPixels {
    let max_w = max_w.max(1);
    let max_h = max_h.max(1);
    if !raw.rgba || raw.width == 0 || raw.height == 0 {
        return raw;
    }
    let Some(mut src_img) = image::RgbaImage::from_raw(raw.width, raw.height, raw.bytes) else {
        return RawPixels {
            bytes: Vec::new(),
            width: 0,
            height: 0,
            rgba: true,
        };
    };
    if src_img.width() <= max_w && src_img.height() <= max_h {
        bleed_transparent_rgb_1px(&mut src_img);
        let (width, height) = (src_img.width(), src_img.height());
        return RawPixels {
            bytes: src_img.into_raw(),
            width,
            height,
            rgba: true,
        };
    }
    let (nw, nh) = fit_within(src_img.width(), src_img.height(), max_w, max_h);
    let resized = resize_rgba_smooth(&src_img, nw, nh);
    let (width, height) = (resized.width(), resized.height());
    RawPixels {
        bytes: resized.into_raw(),
        width,
        height,
        rgba: true,
    }
}

fn fit_within(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let w = w.max(1) as u64;
    let h = h.max(1) as u64;
    let mw = max_w.max(1) as u64;
    let mh = max_h.max(1) as u64;
    if w <= mw && h <= mh {
        return (w as u32, h as u32);
    }
    if w * mh >= h * mw {
        let nw = mw;
        let nh = ((h * mw + w / 2) / w).max(1);
        (nw as u32, nh as u32)
    } else {
        let nh = mh;
        let nw = ((w * mh + h / 2) / h).max(1);
        (nw as u32, nh as u32)
    }
}

fn bleed_transparent_rgb_1px(rgba: &mut image::RgbaImage) {
    let (w, h) = (rgba.width(), rgba.height());
    if w == 0 || h == 0 {
        return;
    }
    let src = rgba.as_raw().clone();
    let dst = rgba.as_mut();
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) as usize) * 4;
            if src[idx + 3] > 0 {
                continue;
            }
            let (mut sr, mut sg, mut sb, mut sw) = (0u32, 0u32, 0u32, 0u32);
            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(h - 1);
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(w - 1);
            for ny in y0..=y1 {
                for nx in x0..=x1 {
                    let nidx = ((ny * w + nx) as usize) * 4;
                    let na = src[nidx + 3] as u32;
                    if na > 0 {
                        sr += src[nidx] as u32 * na;
                        sg += src[nidx + 1] as u32 * na;
                        sb += src[nidx + 2] as u32 * na;
                        sw += na;
                    }
                }
            }
            if sw > 0 {
                dst[idx] = ((sr + sw / 2) / sw).min(255) as u8;
                dst[idx + 1] = ((sg + sw / 2) / sw).min(255) as u8;
                dst[idx + 2] = ((sb + sw / 2) / sw).min(255) as u8;
            }
        }
    }
}

fn resize_rgba_smooth(src: &image::RgbaImage, dst_w: u32, dst_h: u32) -> image::RgbaImage {
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    if src.width() == dst_w && src.height() == dst_h {
        let mut out = src.clone();
        bleed_transparent_rgb_1px(&mut out);
        return out;
    }
    let mut cur = src.clone();
    for px in cur.chunks_exact_mut(4) {
        let a = px[3] as u32;
        px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
        px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
        px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
    }
    while cur.width() > dst_w.saturating_mul(2) || cur.height() > dst_h.saturating_mul(2) {
        let nw = (cur.width() / 2).max(dst_w);
        let nh = (cur.height() / 2).max(dst_h);
        cur = image::imageops::resize(&cur, nw, nh, image::imageops::FilterType::Triangle);
    }
    let mut out = if cur.width() != dst_w || cur.height() != dst_h {
        image::imageops::resize(&cur, dst_w, dst_h, image::imageops::FilterType::CatmullRom)
    } else {
        cur
    };
    for px in out.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if a > 0 && a < 255 {
            px[0] = ((px[0] as u32 * 255 + a / 2) / a).min(255) as u8;
            px[1] = ((px[1] as u32 * 255 + a / 2) / a).min(255) as u8;
            px[2] = ((px[2] as u32 * 255 + a / 2) / a).min(255) as u8;
        }
    }
    bleed_transparent_rgb_1px(&mut out);
    out
}

fn resize_rgb_smooth(src: &image::RgbImage, dst_w: u32, dst_h: u32) -> image::RgbImage {
    let dst_w = dst_w.max(1);
    let dst_h = dst_h.max(1);
    if src.width() == dst_w && src.height() == dst_h {
        return src.clone();
    }
    let mut cur = src.clone();
    while cur.width() > dst_w.saturating_mul(2) || cur.height() > dst_h.saturating_mul(2) {
        let nw = (cur.width() / 2).max(dst_w);
        let nh = (cur.height() / 2).max(dst_h);
        cur = image::imageops::resize(&cur, nw, nh, image::imageops::FilterType::Triangle);
    }
    if cur.width() != dst_w || cur.height() != dst_h {
        image::imageops::resize(&cur, dst_w, dst_h, image::imageops::FilterType::CatmullRom)
    } else {
        cur
    }
}

fn resize_dynamic_smooth(img: image::DynamicImage, dst_w: u32, dst_h: u32) -> image::DynamicImage {
    if img.color().has_alpha() {
        image::DynamicImage::ImageRgba8(resize_rgba_smooth(&img.into_rgba8(), dst_w, dst_h))
    } else {
        image::DynamicImage::ImageRgb8(resize_rgb_smooth(&img.into_rgb8(), dst_w, dst_h))
    }
}

pub fn blur_hero_rgb(hero: &RawPixels) -> RawPixels {
    let channels = if hero.rgba { 4usize } else { 3usize };
    let sw = hero.width as usize;
    let sh = hero.height as usize;
    if sw == 0 || sh == 0 || hero.bytes.len() < sw.saturating_mul(sh).saturating_mul(channels) {
        return RawPixels {
            bytes: Vec::new(),
            width: 0,
            height: 0,
            rgba: false,
        };
    }

    let bw = sw.min(320).max(1);
    let bh = ((sh * bw + sw / 2) / sw).max(1);
    let mut cur = vec![0u8; bw * bh * 3];

    for by in 0..bh {
        let y0 = (by * sh) / bh;
        let y1 = (((by + 1) * sh) / bh).max(y0 + 1).min(sh);
        let sy_step = ((y1 - y0) / 4).max(1);
        for bx in 0..bw {
            let x0 = (bx * sw) / bw;
            let x1 = (((bx + 1) * sw) / bw).max(x0 + 1).min(sw);
            let sx_step = ((x1 - x0) / 4).max(1);
            let (mut r, mut g, mut b, mut count) = (0u32, 0u32, 0u32, 0u32);
            let mut sy = y0;
            while sy < y1 {
                let mut sx = x0;
                while sx < x1 {
                    let idx = (sy * sw + sx) * channels;
                    r += hero.bytes[idx] as u32;
                    g += hero.bytes[idx + 1] as u32;
                    b += hero.bytes[idx + 2] as u32;
                    count += 1;
                    sx += sx_step;
                }
                sy += sy_step;
            }
            let out_idx = (by * bw + bx) * 3;
            if count > 0 {
                cur[out_idx] = (r / count) as u8;
                cur[out_idx + 1] = (g / count) as u8;
                cur[out_idx + 2] = (b / count) as u8;
            }
        }
    }

    let radius = (bw / 50).clamp(2, 7);
    let diam = (radius * 2 + 1) as u32;
    let mut tmp = vec![0u8; bw * bh * 3];

    for _ in 0..3 {
        // Horizontal box blur
        for y in 0..bh {
            let row = y * bw;
            let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
            for ix in 0..=(radius * 2) {
                let cx = ix.saturating_sub(radius).min(bw - 1);
                let p = (row + cx) * 3;
                sr += cur[p] as u32;
                sg += cur[p + 1] as u32;
                sb += cur[p + 2] as u32;
            }
            for x in 0..bw {
                let out_p = (row + x) * 3;
                tmp[out_p] = ((sr + diam / 2) / diam) as u8;
                tmp[out_p + 1] = ((sg + diam / 2) / diam) as u8;
                tmp[out_p + 2] = ((sb + diam / 2) / diam) as u8;
                let left_x = x.saturating_sub(radius);
                let right_x = (x + radius + 1).min(bw - 1);
                let lp = (row + left_x) * 3;
                let rp = (row + right_x) * 3;
                sr = sr + cur[rp] as u32 - cur[lp] as u32;
                sg = sg + cur[rp + 1] as u32 - cur[lp + 1] as u32;
                sb = sb + cur[rp + 2] as u32 - cur[lp + 2] as u32;
            }
        }
        // Vertical box blur
        for x in 0..bw {
            let (mut sr, mut sg, mut sb) = (0u32, 0u32, 0u32);
            for iy in 0..=(radius * 2) {
                let cy = iy.saturating_sub(radius).min(bh - 1);
                let p = (cy * bw + x) * 3;
                sr += tmp[p] as u32;
                sg += tmp[p + 1] as u32;
                sb += tmp[p + 2] as u32;
            }
            for y in 0..bh {
                let out_p = (y * bw + x) * 3;
                cur[out_p] = ((sr + diam / 2) / diam) as u8;
                cur[out_p + 1] = ((sg + diam / 2) / diam) as u8;
                cur[out_p + 2] = ((sb + diam / 2) / diam) as u8;
                let top_y = y.saturating_sub(radius);
                let bot_y = (y + radius + 1).min(bh - 1);
                let tp = (top_y * bw + x) * 3;
                let bp = (bot_y * bw + x) * 3;
                sr = sr + tmp[bp] as u32 - tmp[tp] as u32;
                sg = sg + tmp[bp + 1] as u32 - tmp[tp + 1] as u32;
                sb = sb + tmp[bp + 2] as u32 - tmp[tp + 2] as u32;
            }
        }
    }

    RawPixels {
        bytes: cur,
        width: bw as u32,
        height: bh as u32,
        rgba: false,
    }
}

pub fn load_inlaid_shot_rgba(full_path: &str) -> Option<RawPixels> {
    load_inlaid_shot_rgba_scaled(full_path, 624)
}

pub fn load_inlaid_shot_rgba_scaled(full_path: &str, max_w: u32) -> Option<RawPixels> {
    if full_path.is_empty() {
        return None;
    }
    let max_w = max_w.clamp(128, 1280);
    let full = Path::new(full_path);
    let thumb = shot_thumb_path(full);
    let img = if max_w > 640 && full.is_file() {
        decode_image_file(full).or_else(|| decode_image_file(&thumb))?
    } else {
        decode_image_file(&thumb).or_else(|| decode_image_file(full))?
    };
    let rgba = img.into_rgba8();
    let (bytes, width, height) =
        inlay_screenshot_rgba_scaled(rgba.as_raw(), rgba.width(), rgba.height(), max_w)?;
    Some(RawPixels {
        bytes,
        width,
        height,
        rgba: true,
    })
}

pub fn square_cover_thumb(img: image::DynamicImage, max_edge: u32) -> RawPixels {
    let (w, h) = (img.width(), img.height());
    let canvas_edge = max_edge.max(1);

    if img.color().has_alpha() && is_square_aspect(w, h) {
        let rgba = img.to_rgba8();
        if has_cutout_transparency(&rgba) {
            if let Some((x0, y0, cw, ch)) = alpha_bounds(&rgba, 8) {
                let cropped = image::imageops::crop_imm(&rgba, x0, y0, cw, ch).to_image();
                let inner_box = ((canvas_edge * 80) / 100).max(1);
                let max_dim = cw.max(ch).max(1);
                let fit_box = inner_box.min(max_dim.saturating_mul(3) / 2).max(1);
                let nw = ((cw as u64 * fit_box as u64 + (max_dim / 2) as u64) / max_dim as u64)
                    .max(1) as u32;
                let nh = ((ch as u64 * fit_box as u64 + (max_dim / 2) as u64) / max_dim as u64)
                    .max(1) as u32;
                let fitted = if (nw, nh) != (cw, ch) {
                    resize_rgba_smooth(&cropped, nw, nh)
                } else {
                    let mut clean = cropped;
                    bleed_transparent_rgb_1px(&mut clean);
                    clean
                };
                let mut canvas = image::RgbaImage::new(canvas_edge, canvas_edge);
                let ox = ((canvas_edge - nw) / 2) as i64;
                let oy = ((canvas_edge - nh) / 2) as i64;
                image::imageops::replace(&mut canvas, &fitted, ox, oy);
                bleed_transparent_rgb_1px(&mut canvas);
                return RawPixels {
                    bytes: canvas.into_raw(),
                    width: canvas_edge,
                    height: canvas_edge,
                    rgba: true,
                };
            }
        }
    }

    let side = w.min(h).max(1);
    let cropped = if w != h {
        img.crop_imm((w - side) / 2, (h - side) / 2, side, side)
    } else {
        img
    };
    let scaled = if side > canvas_edge {
        resize_dynamic_smooth(cropped, canvas_edge, canvas_edge)
    } else {
        cropped
    };
    if scaled.color().has_alpha() {
        let rgba = scaled.into_rgba8();
        let (width, height) = (rgba.width(), rgba.height());
        let any_transparent = rgba.as_raw().chunks_exact(4).any(|px| px[3] < 255);
        if any_transparent {
            RawPixels {
                bytes: rgba.into_raw(),
                width,
                height,
                rgba: true,
            }
        } else {
            let rgb = image::DynamicImage::ImageRgba8(rgba).into_rgb8();
            RawPixels {
                bytes: rgb.into_raw(),
                width,
                height,
                rgba: false,
            }
        }
    } else {
        let rgb = scaled.into_rgb8();
        let (width, height) = (rgb.width(), rgb.height());
        RawPixels {
            bytes: rgb.into_raw(),
            width,
            height,
            rgba: false,
        }
    }
}

fn has_cutout_transparency(rgba: &image::RgbaImage) -> bool {
    let (w, h) = (rgba.width(), rgba.height());
    if w < 16 || h < 16 {
        return false;
    }
    let wf = w as f32;
    let hf = h as f32;
    let rad = (w.min(h) as f32 * 0.14).max(2.0);
    let raw = rgba.as_raw();
    let mut ring_total = 0u32;
    let mut ring_clear = 0u32;
    let mut area_total = 0u32;
    let mut area_clear = 0u32;

    for y in 0..h {
        let py = y as f32 + 0.5;
        let dy = (rad - py).max(0.0).max(py - (hf - rad));
        for x in 0..w {
            let px = x as f32 + 0.5;
            let dx = (rad - px).max(0.0).max(px - (wf - rad));
            let inside_dist = if dx > 0.0 || dy > 0.0 {
                rad - (dx * dx + dy * dy).sqrt()
            } else {
                px.min(wf - px).min(py).min(hf - py)
            };
            if inside_dist < 2.0 {
                continue;
            }
            let alpha = raw[((y * w + x) as usize) * 4 + 3];
            area_total += 1;
            if alpha < 200 {
                area_clear += 1;
            }
            if inside_dist <= 6.0 {
                ring_total += 1;
                if alpha < 200 {
                    ring_clear += 1;
                }
            }
        }
    }

    (ring_total > 0 && ring_clear * 100 >= ring_total * 6)
        || (area_total > 0 && area_clear * 100 >= area_total * 8)
}

fn alpha_bounds(rgba: &image::RgbaImage, min_alpha: u8) -> Option<(u32, u32, u32, u32)> {
    let (w, h) = (rgba.width(), rgba.height());
    let raw = rgba.as_raw();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for y in 0..h {
        let row = (y * w) as usize;
        for x in 0..w {
            if raw[(row + x as usize) * 4 + 3] > min_alpha {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    (x0 < x1 && y0 < y1).then_some((x0, y0, x1 - x0, y1 - y0))
}

pub fn load_cover_thumb_rgba(path: &str) -> Option<RawPixels> {
    load_cover_thumb_rgba_scaled(path, 256)
}

pub fn load_cover_thumb_rgba_scaled(path: &str, target_edge: u32) -> Option<RawPixels> {
    if path.is_empty() {
        return None;
    }
    let img = decode_image_file(Path::new(path))?;
    Some(square_cover_thumb(img, target_edge.clamp(96, 512)))
}

pub fn extract_icon_accent(raw: &RawPixels) -> Option<IconAccent> {
    let channels = if raw.rgba { 4usize } else { 3usize };
    let expected = (raw.width as usize)
        .checked_mul(raw.height as usize)?
        .checked_mul(channels)?;
    if raw.width == 0 || raw.height == 0 || raw.bytes.len() < expected {
        return None;
    }

    let step = (raw.width.min(raw.height) / 64).max(1);
    let mut opaque_count = 0usize;
    let mut chromatic_count = 0usize;
    let mut bucket_w = [0.0f32; 24];
    let mut bucket_r = [0.0f32; 24];
    let mut bucket_g = [0.0f32; 24];
    let mut bucket_b = [0.0f32; 24];

    let mut y = 0u32;
    while y < raw.height {
        let mut x = 0u32;
        while x < raw.width {
            let idx = ((y * raw.width + x) as usize) * channels;
            let a = if raw.rgba { raw.bytes[idx + 3] } else { 255 };
            if a >= 128 {
                opaque_count += 1;
                let r = raw.bytes[idx] as f32 / 255.0;
                let g = raw.bytes[idx + 1] as f32 / 255.0;
                let b = raw.bytes[idx + 2] as f32 / 255.0;
                let max = r.max(g).max(b);
                let min = r.min(g).min(b);
                let delta = max - min;
                let s = if max <= 1e-5 { 0.0 } else { delta / max };
                let v = max;

                if v >= 0.16 && s >= 0.22 && !(v > 0.92 && s < 0.28) {
                    chromatic_count += 1;
                    let mut hue = if delta <= 1e-5 {
                        0.0
                    } else if (max - r).abs() <= 1e-5 {
                        60.0 * (((g - b) / delta).rem_euclid(6.0))
                    } else if (max - g).abs() <= 1e-5 {
                        60.0 * (((b - r) / delta) + 2.0)
                    } else {
                        60.0 * (((r - g) / delta) + 4.0)
                    };
                    if hue < 0.0 {
                        hue += 360.0;
                    }
                    let bucket = ((hue / 15.0).floor() as usize) % 24;
                    let weight = s * v.sqrt();
                    bucket_w[bucket] += weight;
                    bucket_r[bucket] += r * weight;
                    bucket_g[bucket] += g * weight;
                    bucket_b[bucket] += b * weight;
                }
            }
            x += step;
        }
        y += step;
    }

    if opaque_count == 0 || chromatic_count * 100 < opaque_count * 4 {
        return None;
    }

    let mut best_bucket = 0usize;
    let mut best_score = -1.0f32;
    for b in 0..24 {
        let prev = (b + 23) % 24;
        let next = (b + 1) % 24;
        let score = bucket_w[b] + 0.5 * (bucket_w[prev] + bucket_w[next]);
        if score > best_score {
            best_score = score;
            best_bucket = b;
        }
    }
    if best_score <= 0.0 {
        return None;
    }

    let neighbors = [(best_bucket + 23) % 24, best_bucket, (best_bucket + 1) % 24];
    let mut total_w = 0.0f32;
    let mut sum_r = 0.0f32;
    let mut sum_g = 0.0f32;
    let mut sum_b = 0.0f32;
    for nb in neighbors {
        total_w += bucket_w[nb];
        sum_r += bucket_r[nb];
        sum_g += bucket_g[nb];
        sum_b += bucket_b[nb];
    }
    if total_w <= 1e-5 {
        return None;
    }

    let (h, s, l) = rgb_to_hsl(sum_r / total_w, sum_g / total_w, sum_b / total_w);
    let tuned_s = s.clamp(0.42, 0.88);
    let tuned_l = l.clamp(0.36, 0.68);
    let bg = hsl_to_rgb_u8(h, tuned_s, tuned_l);
    let hover_bg = hsl_to_rgb_u8(h, tuned_s, (tuned_l + 0.065).min(0.78));
    let dark_text = relative_luminance(bg) > 0.36;

    Some(IconAccent {
        bg,
        hover_bg,
        dark_text,
    })
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = 0.5 * (max + min);
    let delta = max - min;
    if delta <= 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = delta / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
    let mut h = if (max - r).abs() <= 1e-5 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= 1e-5 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb_u8(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h_prime = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (h_prime.rem_euclid(2.0) - 1.0).abs());
    let (r1, g1, b1) = if h_prime < 1.0 {
        (c, x, 0.0)
    } else if h_prime < 2.0 {
        (x, c, 0.0)
    } else if h_prime < 3.0 {
        (0.0, c, x)
    } else if h_prime < 4.0 {
        (0.0, x, c)
    } else if h_prime < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = l - 0.5 * c;
    [
        ((r1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((g1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((b1 + m).clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn relative_luminance(rgb: [u8; 3]) -> f32 {
    let lin = |v: u8| {
        let c = v as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
}

fn push_unique_candidate(list: &mut Vec<ArtCandidate>, cand: ArtCandidate) {
    if list.len() >= MAX_CANDIDATES_PER_SLOT {
        return;
    }
    if !list
        .iter()
        .any(|existing| existing.full_url == cand.full_url)
    {
        list.push(cand);
    }
}

pub fn candidate_from_local_file(
    slot: ArtSlot,
    path: &Path,
    source: ArtSource,
) -> Option<ArtCandidate> {
    if !path.is_file() {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let (w, h) = tile_dimensions(&bytes)?;
    if slot == ArtSlot::Logo && w < 64 {
        return None;
    }
    let path_str = path.to_string_lossy().into_owned();
    Some(ArtCandidate {
        key: format!("local:{slot:?}:{path_str}"),
        slot,
        source,
        badge: source.badge().to_string(),
        detail: format!("{w}×{h}"),
        thumb_url: path_str.clone(),
        full_url: path_str,
        is_local: true,
    })
}

fn steam_app_for_query(query: &str) -> Option<String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let url = format!(
        "https://store.steampowered.com/api/storesearch/?term={}&l=english",
        encode(trimmed)
    );
    let value: Value = serde_json::from_slice(&get_bytes(&url)?).ok()?;
    let items = value.get("items")?.as_array()?;
    for item in items.iter().take(5) {
        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
        if titles_match(trimmed, name) {
            return item.get("id").and_then(json_id);
        }
    }
    items
        .first()
        .and_then(|item| item.get("id"))
        .and_then(json_id)
}

pub fn discover_art_catalog(
    query: &str,
    app_id_hint: Option<&str>,
    current: &CurrentArtPaths,
    steam_cache_dir: Option<&Path>,
    lang: &str,
    settings: &AppSettings,
) -> ArtCatalog {
    let mut catalog = ArtCatalog::default();
    let clean_query = query.trim();

    if !current.tile.is_empty() {
        if let Some(c) =
            candidate_from_local_file(ArtSlot::Tile, Path::new(&current.tile), ArtSource::Current)
        {
            push_unique_candidate(&mut catalog.tiles, c);
        }
    }
    if !current.banner.is_empty() {
        if let Some(c) = candidate_from_local_file(
            ArtSlot::Banner,
            Path::new(&current.banner),
            ArtSource::Current,
        ) {
            push_unique_candidate(&mut catalog.banners, c);
        }
    }
    if !current.logo.is_empty() {
        if let Some(c) =
            candidate_from_local_file(ArtSlot::Logo, Path::new(&current.logo), ArtSource::Current)
        {
            push_unique_candidate(&mut catalog.logos, c);
        }
    }

    if clean_query.is_empty() && app_id_hint.is_none() {
        return catalog;
    }

    let app_id = app_id_hint
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .or_else(|| steam_app_for_query(clean_query));

    let token = settings.steamgriddb_api_key.trim().to_string();
    let allow_nsfw = settings.steamgriddb_nsfw;

    let ((steam_data, steamcmd_info), xbox_doc, (sgdb_icons, sgdb_grids, sgdb_heroes, sgdb_logos)) =
        std::thread::scope(|scope| {
            let aid_ref = app_id.as_deref();
            let steam_task = scope.spawn(move || {
                let Some(aid) = aid_ref else {
                    return (None, None);
                };
                let details = fetch_steam_appdetails(aid, lang);
                let mut slot = None;
                let _ = fetch_steamcmd_info(aid, &mut slot);
                (details, slot.flatten())
            });
            let xbox_task = scope.spawn(move || {
                if clean_query.is_empty() {
                    return None;
                }
                xbox_product_id(clean_query).and_then(|pid| fetch_xbox_product(&pid, lang))
            });
            let sgdb_task = scope.spawn(move || {
                if token.is_empty() || (clean_query.is_empty() && aid_ref.is_none()) {
                    return (Vec::new(), Vec::new(), Vec::new(), Vec::new());
                }
                let icons = fetch_steamgriddb_candidates(
                    clean_query,
                    aid_ref,
                    &token,
                    allow_nsfw,
                    "icons",
                    "",
                    10,
                );
                let grids = fetch_steamgriddb_candidates(
                    clean_query,
                    aid_ref,
                    &token,
                    allow_nsfw,
                    "grids",
                    "&dimensions=512x512,1024x1024",
                    8,
                );
                let heroes = fetch_steamgriddb_candidates(
                    clean_query,
                    aid_ref,
                    &token,
                    allow_nsfw,
                    "heroes",
                    "",
                    12,
                );
                let logos = fetch_steamgriddb_candidates(
                    clean_query,
                    aid_ref,
                    &token,
                    allow_nsfw,
                    "logos",
                    "",
                    12,
                );
                (icons, grids, heroes, logos)
            });
            (
                steam_task.join().unwrap_or((None, None)),
                xbox_task.join().unwrap_or(None),
                sgdb_task
                    .join()
                    .unwrap_or_else(|_| (Vec::new(), Vec::new(), Vec::new(), Vec::new())),
            )
        });

    // --- TILES (Steam clienticon -> Local icon -> Xbox BoxArt -> SGDB icons -> SGDB 1:1 grids) ---
    if let (Some(ref aid), Some(ref info)) = (&app_id, &steamcmd_info) {
        if let Some(hash) = extract_steamcmd_clienticon(info, aid) {
            let url = format!("https://shared.akamai.steamstatic.com/community_assets/images/apps/{aid}/{hash}.ico");
            push_unique_candidate(
                &mut catalog.tiles,
                ArtCandidate {
                    key: format!("steam:ico:{aid}"),
                    slot: ArtSlot::Tile,
                    source: ArtSource::Steam,
                    badge: "Steam".into(),
                    detail: "Icône".into(),
                    thumb_url: url.clone(),
                    full_url: url,
                    is_local: false,
                },
            );
        }
    }
    if !current.local_icon.is_empty() && current.local_icon != current.tile {
        if let Ok(bytes) = fs::read(&current.local_icon) {
            if tile_dimensions(&bytes).is_some_and(|(w, h)| is_square_tile(w, h)) {
                if let Some(c) = candidate_from_local_file(
                    ArtSlot::Tile,
                    Path::new(&current.local_icon),
                    ArtSource::Local,
                ) {
                    push_unique_candidate(&mut catalog.tiles, c);
                }
            }
        }
    }
    if let Some(ref doc) = xbox_doc {
        let mut xtiles = Vec::new();
        collect_xbox_tiles(doc, &mut xtiles);
        xtiles.sort_by_key(|c| c.rank);
        for (idx, xt) in xtiles.into_iter().take(4).enumerate() {
            let sep = if xt.url.contains('?') { '&' } else { '?' };
            push_unique_candidate(
                &mut catalog.tiles,
                ArtCandidate {
                    key: format!("xbox:tile:{idx}:{}", xt.url),
                    slot: ArtSlot::Tile,
                    source: ArtSource::Xbox,
                    badge: "Xbox".into(),
                    detail: "BoxArt".into(),
                    thumb_url: format!("{}{sep}w=160&h=160&q=80", xt.url),
                    full_url: format!("{}{sep}w=512&h=512&q=90", xt.url),
                    is_local: false,
                },
            );
        }
    }
    for (idx, (thumb, full, w, h)) in sgdb_icons.into_iter().enumerate() {
        if (w > 0 && w < MIN_TILE_EDGE) || (h > 0 && h < MIN_TILE_EDGE) {
            continue;
        }
        if w > 0 && h > 0 && !is_square_aspect(w, h) {
            continue;
        }
        let detail = if w > 0 && h > 0 {
            format!("{w}×{h}")
        } else {
            "Icône".into()
        };
        push_unique_candidate(
            &mut catalog.tiles,
            ArtCandidate {
                key: format!("sgdb:icon:{idx}:{full}"),
                slot: ArtSlot::Tile,
                source: ArtSource::SteamGridDb,
                badge: "SteamGridDB".into(),
                detail,
                thumb_url: thumb,
                full_url: full,
                is_local: false,
            },
        );
    }
    for (idx, (thumb, full, w, h)) in sgdb_grids.into_iter().enumerate() {
        if w > 0 && h > 0 && !is_square_tile(w, h) {
            continue;
        }
        let detail = if w > 0 && h > 0 {
            format!("{w}×{h}")
        } else {
            "1:1".into()
        };
        push_unique_candidate(
            &mut catalog.tiles,
            ArtCandidate {
                key: format!("sgdb:grid:{idx}:{full}"),
                slot: ArtSlot::Tile,
                source: ArtSource::SteamGridDb,
                badge: "SteamGridDB".into(),
                detail,
                thumb_url: thumb,
                full_url: full,
                is_local: false,
            },
        );
    }

    // --- BANNERS (Xbox SuperHeroArt 16:9 4K -> Steam library_hero_2x -> Steam background_raw -> SGDB heroes -> 16:9 captures) ---
    let mut xbox_shots_deferred = Vec::new();
    if let Some(ref doc) = xbox_doc {
        let mut heroes = Vec::new();
        let mut shots = Vec::new();
        collect_xbox(doc, &mut heroes, &mut shots);
        heroes.sort_by_key(|c| c.rank);
        for (idx, h) in heroes.into_iter().take(4).enumerate() {
            let sep = if h.url.contains('?') { '&' } else { '?' };
            push_unique_candidate(
                &mut catalog.banners,
                ArtCandidate {
                    key: format!("xbox:hero:{idx}:{}", h.url),
                    slot: ArtSlot::Banner,
                    source: ArtSource::Xbox,
                    badge: "Xbox".into(),
                    detail: "Hero 16:9".into(),
                    thumb_url: format!("{}{sep}w=320&h=180&q=80", h.url),
                    full_url: format!("{}{sep}w=3840&h=2160&q=90", h.url),
                    is_local: false,
                },
            );
        }
        xbox_shots_deferred = shots;
    }

    if let Some(ref aid) = app_id {
        let mut local_hero_cand = None;
        let mut local_hero_is_crisp = false;
        if let Some(cache_root) = steam_cache_dir {
            if let Some(cached_hero) = read_cached_steam_file(
                &cache_root.join(aid),
                &["library_hero_2x.jpg", "library_hero.jpg"],
            ) {
                let dims = fs::read(&cached_hero)
                    .ok()
                    .and_then(|b| tile_dimensions(&b));
                local_hero_is_crisp = dims.is_some_and(|(_, h)| h >= CRISP_HERO_HEIGHT);
                if let Some(mut c) =
                    candidate_from_local_file(ArtSlot::Banner, &cached_hero, ArtSource::Steam)
                {
                    c.detail = if local_hero_is_crisp {
                        "Hero 2×".into()
                    } else {
                        "Hero".into()
                    };
                    local_hero_cand = Some(c);
                }
            }
        }
        if local_hero_is_crisp {
            if let Some(c) = local_hero_cand {
                push_unique_candidate(&mut catalog.banners, c);
            }
        } else {
            let mut pushed_cmd_hero = false;
            if let Some(ref info) = steamcmd_info {
                let rels_2x =
                    extract_steamcmd_group_rels(info, aid, "library_hero", lang, "image2x");
                let rels_all = extract_steamcmd_asset_rels(info, aid, "library_hero", lang);
                if let Some(full_rel) = rels_2x.first().or_else(|| rels_all.first()) {
                    let thumb_rel = rels_all.last().unwrap_or(full_rel);
                    let detail = if !rels_2x.is_empty() {
                        "Hero 2×"
                    } else {
                        "Hero"
                    };
                    push_unique_candidate(
                        &mut catalog.banners,
                        ArtCandidate {
                            key: format!("steam:cmdhero:{aid}"),
                            slot: ArtSlot::Banner,
                            source: ArtSource::Steam,
                            badge: "Steam".into(),
                            detail: detail.into(),
                            thumb_url: format!(
                                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{aid}/{thumb_rel}"
                            ),
                            full_url: format!(
                                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{aid}/{full_rel}"
                            ),
                            is_local: false,
                        },
                    );
                    pushed_cmd_hero = true;
                }
            }
            if !pushed_cmd_hero {
                push_unique_candidate(
                    &mut catalog.banners,
                    ArtCandidate {
                        key: format!("steam:cdnhero:{aid}"),
                        slot: ArtSlot::Banner,
                        source: ArtSource::Steam,
                        badge: "Steam".into(),
                        detail: "Hero 2×".into(),
                        thumb_url: format!("https://cdn.cloudflare.steamstatic.com/steam/apps/{aid}/library_hero.jpg"),
                        full_url: format!(
                            "https://cdn.cloudflare.steamstatic.com/steam/apps/{aid}/library_hero_2x.jpg"
                        ),
                        is_local: false,
                    },
                );
            }
            if let Some(c) = local_hero_cand {
                push_unique_candidate(&mut catalog.banners, c);
            }
        }
    }

    if let Some(ref data) = steam_data {
        if let Some(raw) = data
            .get("background_raw")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let thumb = data
                .get("background")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(raw);
            push_unique_candidate(
                &mut catalog.banners,
                ArtCandidate {
                    key: format!("steam:bgraw:{raw}"),
                    slot: ArtSlot::Banner,
                    source: ArtSource::Steam,
                    badge: "Steam".into(),
                    detail: "Fond".into(),
                    thumb_url: thumb.to_string(),
                    full_url: raw.to_string(),
                    is_local: false,
                },
            );
        }
    }

    for (idx, (thumb, full, w, h)) in sgdb_heroes.into_iter().enumerate() {
        let detail = if w > 0 && h > 0 {
            format!("{w}×{h}")
        } else {
            "Hero".into()
        };
        push_unique_candidate(
            &mut catalog.banners,
            ArtCandidate {
                key: format!("sgdb:hero:{idx}:{full}"),
                slot: ArtSlot::Banner,
                source: ArtSource::SteamGridDb,
                badge: "SteamGridDB".into(),
                detail,
                thumb_url: thumb,
                full_url: full,
                is_local: false,
            },
        );
    }

    if let Some(ref data) = steam_data {
        if let Some(shots) = data.get("screenshots").and_then(Value::as_array) {
            for (idx, shot) in shots.iter().take(4).enumerate() {
                let full = shot.get("path_full").and_then(Value::as_str).unwrap_or("");
                let thumb = shot
                    .get("path_thumbnail")
                    .and_then(Value::as_str)
                    .unwrap_or(full);
                if !full.is_empty() {
                    push_unique_candidate(
                        &mut catalog.banners,
                        ArtCandidate {
                            key: format!("steam:shot:{idx}:{full}"),
                            slot: ArtSlot::Banner,
                            source: ArtSource::Steam,
                            badge: "Steam".into(),
                            detail: "Capture".into(),
                            thumb_url: thumb.to_string(),
                            full_url: full.to_string(),
                            is_local: false,
                        },
                    );
                }
            }
        }
    }
    for (idx, s) in xbox_shots_deferred.into_iter().take(3).enumerate() {
        let sep = if s.url.contains('?') { '&' } else { '?' };
        push_unique_candidate(
            &mut catalog.banners,
            ArtCandidate {
                key: format!("xbox:shot:{idx}:{}", s.url),
                slot: ArtSlot::Banner,
                source: ArtSource::Xbox,
                badge: "Xbox".into(),
                detail: "Capture".into(),
                thumb_url: format!("{}{sep}w=320&h=180&q=80", s.url),
                full_url: format!("{}{sep}w=2560&h=1440&q=90", s.url),
                is_local: false,
            },
        );
    }

    // --- LOGOS (Steam official -> SteamGridDB logos) ---
    if let Some(ref aid) = app_id {
        let mut added_local_logo = false;
        if let Some(cache_root) = steam_cache_dir {
            if let Some(cached_logo) =
                read_cached_steam_file(&cache_root.join(aid), &["logo_2x.png", "logo.png"])
            {
                if let Ok(bytes) = fs::read(&cached_logo) {
                    if png_has_alpha(&bytes) {
                        if let Some(mut c) =
                            candidate_from_local_file(ArtSlot::Logo, &cached_logo, ArtSource::Steam)
                        {
                            c.detail = "Logo".into();
                            push_unique_candidate(&mut catalog.logos, c);
                            added_local_logo = true;
                        }
                    }
                }
            }
        }
        if !added_local_logo {
            let mut pushed_cmd_logo = false;
            if let Some(ref info) = steamcmd_info {
                let rels = extract_steamcmd_logo_rels(info, aid, lang);
                if let Some(full_rel) = rels.first() {
                    let thumb_rel = rels.last().unwrap_or(full_rel);
                    push_unique_candidate(
                        &mut catalog.logos,
                        ArtCandidate {
                            key: format!("steam:cmdlogo:{aid}"),
                            slot: ArtSlot::Logo,
                            source: ArtSource::Steam,
                            badge: "Steam".into(),
                            detail: "Logo".into(),
                            thumb_url: format!(
                                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{aid}/{thumb_rel}"
                            ),
                            full_url: format!(
                                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{aid}/{full_rel}"
                            ),
                            is_local: false,
                        },
                    );
                    pushed_cmd_logo = true;
                }
            }
            if !pushed_cmd_logo {
                push_unique_candidate(
                    &mut catalog.logos,
                    ArtCandidate {
                        key: format!("steam:cdnlogo:{aid}"),
                        slot: ArtSlot::Logo,
                        source: ArtSource::Steam,
                        badge: "Steam".into(),
                        detail: "Logo".into(),
                        thumb_url: format!(
                            "https://cdn.cloudflare.steamstatic.com/steam/apps/{aid}/logo.png"
                        ),
                        full_url: format!(
                            "https://cdn.cloudflare.steamstatic.com/steam/apps/{aid}/logo_2x.png"
                        ),
                        is_local: false,
                    },
                );
            }
        }
    }
    for (idx, (thumb, full, w, h)) in sgdb_logos.into_iter().enumerate() {
        let detail = if w > 0 && h > 0 {
            format!("{w}×{h}")
        } else {
            "Logo".into()
        };
        push_unique_candidate(
            &mut catalog.logos,
            ArtCandidate {
                key: format!("sgdb:logo:{idx}:{full}"),
                slot: ArtSlot::Logo,
                source: ArtSource::SteamGridDb,
                badge: "SteamGridDB".into(),
                detail,
                thumb_url: thumb,
                full_url: full,
                is_local: false,
            },
        );
    }

    catalog
}

fn read_candidate_bytes(url_or_path: &str, is_local: bool, max_bytes: u64) -> Option<Vec<u8>> {
    if is_local {
        fs::read(url_or_path).ok()
    } else {
        get_bytes_capped(url_or_path, max_bytes)
    }
}

pub fn load_candidate_thumb(cand: &ArtCandidate) -> Option<RawPixels> {
    let bytes =
        read_candidate_bytes(&cand.thumb_url, cand.is_local, 4 * 1024 * 1024).or_else(|| {
            (!cand.is_local && cand.full_url != cand.thumb_url)
                .then(|| get_bytes_capped(&cand.full_url, 6 * 1024 * 1024))
                .flatten()
        })?;
    let img = decode_best_icon_bytes(&bytes)?;
    drop(bytes);

    match cand.slot {
        ArtSlot::Tile => {
            if !cand.is_local
                && cand.thumb_url == cand.full_url
                && !is_square_tile(img.width(), img.height())
            {
                return None;
            }
            Some(square_cover_thumb(img, 96))
        }
        ArtSlot::Banner => {
            let (w, h) = (img.width(), img.height());
            if w < 160 || h < 60 || w <= h {
                return None;
            }
            let (cx, cy, cw, ch) = if w * 9 > h * 16 {
                let w16 = (h * 16 / 9).max(1).min(w);
                ((w - w16) / 2, 0, w16, h)
            } else {
                let h9 = (w * 9 / 16).max(1).min(h);
                (0, (h - h9) / 2, w, h9)
            };
            let cropped = img.crop_imm(cx, cy, cw, ch);
            let scaled = cropped
                .resize_exact(240, 135, image::imageops::FilterType::Triangle)
                .into_rgb8();
            Some(RawPixels {
                bytes: scaled.into_raw(),
                width: 240,
                height: 135,
                rgba: false,
            })
        }
        ArtSlot::Logo => {
            let rgba = img.into_rgba8();
            let trimmed = trim_logo_rgba(rgba.as_raw(), rgba.width(), rgba.height())?;
            Some(scale_logo_raw(trimmed, 220, 88))
        }
    }
}

pub fn prepare_candidate_art(cand: &ArtCandidate) -> Option<PreparedArt> {
    let max_bytes = if cand.slot == ArtSlot::Banner {
        24 * 1024 * 1024
    } else {
        14 * 1024 * 1024
    };
    let bytes = read_candidate_bytes(&cand.full_url, cand.is_local, max_bytes).or_else(|| {
        (!cand.is_local && cand.thumb_url != cand.full_url)
            .then(|| get_bytes_capped(&cand.thumb_url, 6 * 1024 * 1024))
            .flatten()
    })?;
    let img = decode_best_icon_bytes(&bytes)?;

    match cand.slot {
        ArtSlot::Tile => {
            drop(bytes);
            if !cand.is_local && !is_square_tile(img.width(), img.height()) {
                return None;
            }
            let square_src = if !is_square_aspect(img.width(), img.height()) {
                let side = img.width().min(img.height()).max(1);
                img.crop_imm(
                    (img.width() - side) / 2,
                    (img.height() - side) / 2,
                    side,
                    side,
                )
            } else {
                img
            };
            let normalized =
                if square_src.width() > TILE_SAVE_EDGE || square_src.height() > TILE_SAVE_EDGE {
                    resize_dynamic_smooth(square_src, TILE_SAVE_EDGE, TILE_SAVE_EDGE)
                } else {
                    square_src
                };
            let stage_thumb = square_cover_thumb(normalized.clone(), 256);
            let rgba = normalized.into_rgba8();
            let (width, height) = (rgba.width(), rgba.height());
            Some(PreparedArt::Tile {
                source_rgba: RawPixels {
                    bytes: rgba.into_raw(),
                    width,
                    height,
                    rgba: true,
                },
                stage_thumb,
            })
        }
        ArtSlot::Banner => {
            let (orig_w, orig_h) = (img.width(), img.height());
            if !cand.is_local && !art_is_usable(orig_w, orig_h, true) {
                return None;
            }
            let source_file = if orig_w <= HERO_MAX_W && orig_h <= HERO_MAX_H {
                if let Some(ext) = raster_file_extension(&bytes) {
                    Some((bytes, ext))
                } else {
                    drop(bytes);
                    encode_rgb_jpeg(&img.to_rgb8(), 92).map(|jpg| (jpg, "jpg"))
                }
            } else {
                drop(bytes);
                None
            };
            let stage_rgb = prepare_stage_hero_rgb(img);
            let source_file = match source_file {
                Some(pair) => pair,
                None => {
                    let buf = image::RgbImage::from_raw(
                        stage_rgb.width,
                        stage_rgb.height,
                        stage_rgb.bytes.clone(),
                    )?;
                    (encode_rgb_jpeg(&buf, 92)?, "jpg")
                }
            };
            Some(PreparedArt::Banner {
                source_file,
                stage_rgb,
            })
        }
        ArtSlot::Logo => {
            drop(bytes);
            let rgba = img.into_rgba8();
            if !cand.is_local && !rgba.as_raw().chunks_exact(4).any(|px| px[3] < 245) {
                return None;
            }
            let trimmed = trim_logo_rgba(rgba.as_raw(), rgba.width(), rgba.height())?;
            Some(PreparedArt::Logo(scale_logo_raw(trimmed, 840, 336)))
        }
    }
}

fn encode_rgb_jpeg(buf: &image::RgbImage, quality: u8) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    enc.encode_image(buf).ok()?;
    Some(out)
}

pub fn save_prepared_art(id: &str, prepared: &PreparedArt, artwork_dir: &Path) -> Option<PathBuf> {
    fs::create_dir_all(artwork_dir).ok()?;
    match prepared {
        PreparedArt::Tile { source_rgba, .. } => {
            let buf = image::RgbaImage::from_raw(
                source_rgba.width,
                source_rgba.height,
                source_rgba.bytes.clone(),
            )?;
            let dest = artwork_dir.join(format!("{id}-tile.png"));
            image::DynamicImage::ImageRgba8(buf)
                .save_with_format(&dest, image::ImageFormat::Png)
                .ok()?;
            Some(dest)
        }
        PreparedArt::Banner {
            source_file: (bytes, ext),
            ..
        } => write_banner_bytes(id, ext, bytes, artwork_dir),
        PreparedArt::Logo(raw) => {
            let buf = image::RgbaImage::from_raw(raw.width, raw.height, raw.bytes.clone())?;
            let dest = artwork_dir.join(format!("{id}-logo.png"));
            image::DynamicImage::ImageRgba8(buf)
                .save_with_format(&dest, image::ImageFormat::Png)
                .ok()?;
            Some(dest)
        }
    }
}

pub fn inlay_screenshot_rgba(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
) -> Option<(Vec<u8>, u32, u32)> {
    inlay_screenshot_rgba_scaled(src_rgba, src_w, src_h, 624)
}

pub fn inlay_screenshot_rgba_scaled(
    src_rgba: &[u8],
    src_w: u32,
    src_h: u32,
    max_w: u32,
) -> Option<(Vec<u8>, u32, u32)> {
    let (sw, sh) = (src_w as usize, src_h as usize);
    if sw < 4 || sh < 4 || src_rgba.len() != sw * sh * 4 {
        return None;
    }

    let (cx0, cy0, cw, ch) = if sw * 9 > sh * 16 {
        let w16 = (sh * 16 / 9).max(4).min(sw);
        ((sw - w16) / 2, 0, w16, sh)
    } else {
        let h9 = (sw * 9 / 16).max(4).min(sh);
        (0, (sh - h9) / 2, sw, h9)
    };

    let mut cropped = image::RgbImage::new(cw as u32, ch as u32);
    let cropped_raw = cropped.as_mut();
    for y in 0..ch {
        let src_row = (cy0 + y) * sw;
        let dst_row = y * cw * 3;
        for x in 0..cw {
            let s = (src_row + cx0 + x) * 4;
            let d = dst_row + x * 3;
            cropped_raw[d] = src_rgba[s];
            cropped_raw[d + 1] = src_rgba[s + 1];
            cropped_raw[d + 2] = src_rgba[s + 2];
        }
    }

    let cap_w = max_w.clamp(64, 1280) as usize;
    let fitted = if cw > cap_w {
        let nw = cap_w as u32;
        let nh = ((cap_w * 9 + 8) / 16).max(4) as u32;
        resize_rgb_smooth(&cropped, nw, nh)
    } else {
        cropped
    };
    let (w, h) = (fitted.width() as usize, fitted.height() as usize);
    let fitted_raw = fitted.as_raw();
    let mut rgb = Vec::with_capacity(w * h);
    for px in fitted_raw.chunks_exact(3) {
        rgb.push([px[0], px[1], px[2]]);
    }

    let max_r = (h as f32 * 0.036).clamp(2.0, 14.0);
    let pass1 = variable_blur_pass(&rgb, w, h, max_r);
    let blurred = variable_blur_pass(&pass1, w, h, max_r);

    let rad = (w as f32 * (12.0 / 312.0)).clamp(3.0, 32.0);
    let (wf, hf) = (w as f32, h as f32);
    let denom = (h.saturating_sub(1).max(1)) as f32;
    let mut out = vec![0u8; w * h * 4];

    for y in 0..h {
        let t = y as f32 / denom;
        let u = ((t - 0.22) / (0.96 - 0.22)).clamp(0.0, 1.0);
        let smooth = u * u * (3.0 - 2.0 * u);
        let v_alpha = (1.0 - smooth).powf(1.30);
        let py = y as f32 + 0.5;
        let dy = (rad - py).max(0.0).max(py - (hf - rad));
        let rim_fade = (1.0 - (t / 0.42)).clamp(0.0, 1.0);

        for x in 0..w {
            let px = x as f32 + 0.5;
            let dx = (rad - px).max(0.0).max(px - (wf - rad));
            let dist = if dx > 0.0 || dy > 0.0 {
                (dx * dx + dy * dy).sqrt() - rad
            } else {
                -(px.min(wf - px).min(py).min(hf - py))
            };
            let corner_cov = (0.5 - dist).clamp(0.0, 1.0);
            let alpha = (v_alpha * corner_cov * 255.0).round() as u8;
            let mut c = blurred[y * w + x];

            if rim_fade > 0.0 && dist > -1.4 && dist < 0.4 {
                let k = 0.11 * rim_fade * (1.0 - (dist + 0.5).abs().min(1.0));
                c[0] = (c[0] as f32 + (239.0 - c[0] as f32) * k).round() as u8;
                c[1] = (c[1] as f32 + (233.0 - c[1] as f32) * k).round() as u8;
                c[2] = (c[2] as f32 + (222.0 - c[2] as f32) * k).round() as u8;
            }

            let o = (y * w + x) * 4;
            out[o] = c[0];
            out[o + 1] = c[1];
            out[o + 2] = c[2];
            out[o + 3] = alpha;
        }
    }

    Some((out, w as u32, h as u32))
}

fn variable_blur_pass(src: &[[u8; 3]], w: usize, h: usize, max_r: f32) -> Vec<[u8; 3]> {
    let stride = w + 1;
    let mut sat = vec![[0u32; 3]; stride * (h + 1)];
    for y in 0..h {
        let mut row_sum = [0u32; 3];
        for x in 0..w {
            let p = src[y * w + x];
            row_sum[0] += p[0] as u32;
            row_sum[1] += p[1] as u32;
            row_sum[2] += p[2] as u32;
            let above = sat[y * stride + x + 1];
            let dst = &mut sat[(y + 1) * stride + x + 1];
            dst[0] = above[0] + row_sum[0];
            dst[1] = above[1] + row_sum[1];
            dst[2] = above[2] + row_sum[2];
        }
    }

    let denom = (h.saturating_sub(1).max(1)) as f32;
    let mut out = vec![[0u8; 3]; w * h];
    for y in 0..h {
        let t = y as f32 / denom;
        let u = ((t - 0.26) / 0.74).clamp(0.0, 1.0);
        let rf = max_r * u * u;
        if rf <= 0.02 {
            out[y * w..(y + 1) * w].copy_from_slice(&src[y * w..(y + 1) * w]);
            continue;
        }
        let r0 = rf.floor() as usize;
        let frac = rf - r0 as f32;
        for x in 0..w {
            let a0 = sat_box_avg(&sat, stride, w, h, x, y, r0);
            let mixed = if frac > 0.01 {
                let a1 = sat_box_avg(&sat, stride, w, h, x, y, r0 + 1);
                [
                    a0[0] + (a1[0] - a0[0]) * frac,
                    a0[1] + (a1[1] - a0[1]) * frac,
                    a0[2] + (a1[2] - a0[2]) * frac,
                ]
            } else {
                a0
            };
            out[y * w + x] = [
                mixed[0].round() as u8,
                mixed[1].round() as u8,
                mixed[2].round() as u8,
            ];
        }
    }
    out
}

#[inline]
fn sat_box_avg(
    sat: &[[u32; 3]],
    stride: usize,
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    r: usize,
) -> [f32; 3] {
    let x0 = x.saturating_sub(r);
    let y0 = y.saturating_sub(r);
    let x1 = (x + r + 1).min(w);
    let y1 = (y + r + 1).min(h);
    let br = sat[y1 * stride + x1];
    let tr = sat[y0 * stride + x1];
    let bl = sat[y1 * stride + x0];
    let tl = sat[y0 * stride + x0];
    let inv = 1.0 / ((x1 - x0) * (y1 - y0)) as f32;
    [
        (br[0] + tl[0] - tr[0] - bl[0]) as f32 * inv,
        (br[1] + tl[1] - tr[1] - bl[1]) as f32 * inv,
        (br[2] + tl[2] - tr[2] - bl[2]) as f32 * inv,
    ]
}

fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((width, height))
}

fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut index = 2;
    while index + 8 < bytes.len() {
        if bytes[index] != 0xFF {
            index += 1;
            continue;
        }
        let marker = bytes[index + 1];
        if matches!(marker, 0xC0 | 0xC1 | 0xC2) {
            let height = u16::from_be_bytes([bytes[index + 5], bytes[index + 6]]) as u32;
            let width = u16::from_be_bytes([bytes[index + 7], bytes[index + 8]]) as u32;
            return Some((width, height));
        }
        if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            index += 2;
            continue;
        }
        let length = u16::from_be_bytes([bytes[index + 2], bytes[index + 3]]) as usize;
        if length < 2 {
            return None;
        }
        index += 2 + length;
    }
    None
}

fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn encode_path(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portrait_cover_is_not_a_wallpaper() {
        assert!(!is_wallpaper(460, 690));
        assert!(!is_wallpaper(460, 215));
        assert!(is_wallpaper(1438, 810));
        assert!(is_wallpaper(1920, 1080));
        assert!(is_wallpaper(3840, 2160));
        assert!(!is_wallpaper(3840, 1240));
        assert!(art_is_usable(3840, 1240, true));
        assert!(!art_is_usable(3840, 1240, false));
    }

    #[test]
    fn title_match_ignores_case_and_punctuation() {
        assert!(titles_match("AION 2", "AION 2"));
        assert!(titles_match("The Sims 4", "the sims 4"));
        assert!(!titles_match("Battle.net", "Hearthstone"));
    }

    #[test]
    fn xbox_hero_comes_before_a_screenshot() {
        let value = serde_json::json!({
            "Images": [
                {"ImagePurpose": "Screenshot", "Uri": "https://example.test/shot.jpg", "Width": 1920, "Height": 2160},
                {"ImagePurpose": "Screenshot", "Uri": "https://example.test/wide.jpg", "Width": 1920, "Height": 1080},
                {"ImagePurpose": "SuperHeroArt", "Uri": "//example.test/hero.jpg", "Width": 3840, "Height": 2160},
                {"ImagePurpose": "Poster", "Uri": "https://example.test/poster.jpg", "Width": 1440, "Height": 2160}
            ]
        });
        let mut heroes = Vec::new();
        let mut shots = Vec::new();
        collect_xbox(&value, &mut heroes, &mut shots);
        heroes.extend(shots);
        heroes.sort_by_key(|candidate| candidate.rank);
        assert_eq!(heroes.len(), 2);
        assert_eq!(heroes[0].url, "https://example.test/hero.jpg");
        assert_eq!(heroes[1].rank, 2);
    }

    #[test]
    fn xbox_search_keeps_the_exact_title() {
        let value = serde_json::json!([
            {"Title": "Hades II", "ProductId": "wrong"},
            {"Payload": {"SearchResults": [{"Title": "Hades", "ProductId": "right"}]}}
        ]);
        let mut found = None;
        find_product(&value, "Hades", &mut found);
        assert_eq!(found.as_deref(), Some("right"));
    }

    #[test]
    fn saved_page_background_is_fetched_again() {
        let dir = std::env::temp_dir().join(format!("arcana-art-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let bytes = png_header_with_color(1920, 1080, 6);
        let old = dir.join("game-wallpaper.png");
        let fresh = dir.join("game-background.png");
        fs::write(&old, &bytes).unwrap();
        fs::write(&fresh, &bytes).unwrap();
        assert!(!banner_is_ready(&old.to_string_lossy()));
        assert!(banner_is_ready(&fresh.to_string_lossy()));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn png_alpha_accepts_rgba_and_rejects_opaque_or_jpeg() {
        let rgba = png_header_with_color(640, 240, 6);
        let rgb = png_header_with_color(640, 240, 2);
        let tiny = png_header_with_color(32, 32, 6);
        let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
        assert!(png_has_alpha(&rgba));
        assert!(!png_has_alpha(&rgb));
        assert!(!png_has_alpha(&tiny));
        assert!(!png_has_alpha(&jpeg));
    }

    #[test]
    fn steam_and_steamcmd_metadata_extract_cleanly() {
        let app = serde_json::json!({
            "genres": [
                {"description": "Action"},
                {"description": "Aventure"},
                {"description": "RPG"}
            ],
            "release_date": {"date": "17 sept. 2020"}
        });
        let (genres, year) = extract_steam_meta(&app);
        assert_eq!(genres, vec!["Action", "Aventure", "RPG"]);
        assert_eq!(year, "2020");

        let cmd = serde_json::json!({
            "data": {
                "3393110": {
                    "common": {
                        "library_assets_full": {
                            "library_logo": {
                                "image": {"english": "hash/logo.png"},
                                "image2x": {"english": "hash/logo_2x.png"}
                            }
                        }
                    }
                }
            }
        });
        assert_eq!(
            extract_steamcmd_logo_rels(&cmd, "3393110", "fr"),
            vec!["hash/logo_2x.png", "hash/logo.png"]
        );
    }

    #[test]
    fn png_size_reads_the_header() {
        assert_eq!(
            image_size(&png_header_with_color(1920, 1080, 6)),
            Some((1920, 1080))
        );
    }

    #[test]
    fn screenshot_inlay_keeps_top_sharp_and_dissolves_bottom() {
        let (w, h) = (160u32, 90u32);
        let mut raw = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let v = if ((x / 2) + (y / 2)) % 2 == 0 {
                    240u8
                } else {
                    20u8
                };
                let i = ((y * w + x) * 4) as usize;
                raw[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let (out, ow, oh) = inlay_screenshot_rgba(&raw, w, h).expect("inlay");
        assert_eq!((ow, oh), (160, 90));

        // Top-center stays opaque and sharp
        let top_mid = ((10 * ow + ow / 2) * 4) as usize;
        let top_next = ((10 * ow + ow / 2 + 2) * 4) as usize;
        assert_eq!(out[top_mid + 3], 255);
        let top_contrast = (out[top_mid] as i32 - out[top_next] as i32).abs();
        assert!(top_contrast > 180);

        // Lower-quarter checkerboard is strongly smoothed by progressive blur
        let low_y = oh * 3 / 4;
        let low_mid = ((low_y * ow + ow / 2) * 4) as usize;
        let low_next = ((low_y * ow + ow / 2 + 2) * 4) as usize;
        let low_contrast = (out[low_mid] as i32 - out[low_next] as i32).abs();
        assert!(low_contrast < 40);
        assert!(out[low_mid + 3] > 0 && out[low_mid + 3] < 120);

        // Bottom row dissolves completely to transparent (zero hard seam)
        for x in 0..ow {
            let bot = (((oh - 1) * ow + x) * 4) as usize;
            assert_eq!(out[bot + 3], 0);
        }
    }

    #[test]
    fn hero_capping_logo_trimming_and_cover_thumb_work() {
        let big = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            3840,
            2160,
            image::Rgb([40, 80, 120]),
        ));
        let hero = cap_hero_rgb(big, 1920, 1080);
        assert_eq!((hero.width, hero.height, hero.rgba), (1920, 1080, false));
        assert_eq!(hero.bytes.len(), 1920 * 1080 * 3);

        let mut logo = vec![0u8; 40 * 20 * 4];
        for y in 4..14 {
            for x in 10..30 {
                let idx = (y * 40 + x) * 4;
                logo[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let trimmed = trim_logo_rgba(&logo, 40, 20).expect("trimmed logo");
        assert_eq!(
            (trimmed.width, trimmed.height, trimmed.rgba),
            (20, 10, true)
        );

        let portrait = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            460,
            690,
            image::Rgb([180, 90, 30]),
        ));
        let cover = square_cover_thumb(portrait, 256);
        assert_eq!((cover.width, cover.height, cover.rgba), (256, 256, false));
    }

    #[test]
    fn ico_decoder_prefers_256px_zero_bpp_png_over_32px_32bpp_layer() {
        let small = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            32,
            32,
            image::Rgba([200, 10, 10, 255]),
        ));
        let large = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            256,
            256,
            image::Rgba([10, 190, 80, 255]),
        ));
        let mut small_png = Vec::new();
        small
            .write_to(&mut Cursor::new(&mut small_png), image::ImageFormat::Png)
            .unwrap();
        let mut large_png = Vec::new();
        large
            .write_to(&mut Cursor::new(&mut large_png), image::ImageFormat::Png)
            .unwrap();

        let off0 = (6 + 2 * 16) as u32;
        let off1 = off0 + small_png.len() as u32;
        let mut ico = Vec::new();
        ico.extend_from_slice(&[0, 0, 1, 0, 2, 0]);
        // Entry 0: 32x32 with explicit 32 bpp
        ico.extend_from_slice(&[32, 32, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(small_png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&off0.to_le_bytes());
        // Entry 1: 256x256 (0, 0) with 0 bpp ("unspecified", common in Windows PNG-in-ICO)
        ico.extend_from_slice(&[0, 0, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&0u16.to_le_bytes());
        ico.extend_from_slice(&(large_png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&off1.to_le_bytes());
        ico.extend_from_slice(&small_png);
        ico.extend_from_slice(&large_png);

        assert_eq!(tile_dimensions(&ico), Some((256, 256)));
        let decoded = decode_best_icon_bytes(&ico).expect("256x256 ico");
        assert_eq!((decoded.width(), decoded.height()), (256, 256));
        let px = decoded.to_rgba8();
        assert_eq!(px.get_pixel(128, 128).0, [10, 190, 80, 255]);
    }

    #[test]
    fn square_tile_gate_and_adaptive_cutout_padding_behave_cleanly() {
        assert!(is_square_tile(256, 256));
        assert!(is_square_tile(128, 128));
        assert!(is_square_tile(512, 512));
        assert!(!is_square_tile(48, 48));
        assert!(!is_square_tile(32, 32));
        assert!(!is_square_tile(460, 690));

        // 1. Cutout circular icon touching 0..256 edges gets centered inside ~204x204 (~26px padding)
        let mut circle = image::RgbaImage::new(256, 256);
        for y in 0..256 {
            for x in 0..256 {
                let dx = x as f32 - 127.5;
                let dy = y as f32 - 127.5;
                if dx * dx + dy * dy <= 126.0 * 126.0 {
                    circle.put_pixel(x, y, image::Rgba([230, 180, 60, 255]));
                }
            }
        }
        let padded = square_cover_thumb(image::DynamicImage::ImageRgba8(circle), 256);
        assert_eq!((padded.width, padded.height, padded.rgba), (256, 256, true));
        // Top-center at y=10 (within 26px margin) is now transparent breathing room:
        assert_eq!(padded.bytes[(10 * 256 + 128) * 4 + 3], 0);
        // Center is opaque:
        assert_eq!(padded.bytes[(128 * 256 + 128) * 4 + 3], 255);
        // Inner edge around y=30 (just inside 26px margin) is opaque:
        assert_eq!(padded.bytes[(30 * 256 + 128) * 4 + 3], 255);

        // 2. Full-bleed opaque RGBA square stays 100% edge-to-edge (0px margin) and packs into RGB8
        let opaque_rgba = image::RgbaImage::from_pixel(256, 256, image::Rgba([40, 90, 200, 255]));
        let bleed = square_cover_thumb(image::DynamicImage::ImageRgba8(opaque_rgba), 256);
        assert_eq!((bleed.width, bleed.height, bleed.rgba), (256, 256, false));
        assert_eq!(&bleed.bytes[0..3], &[40, 90, 200]);
    }

    #[test]
    fn xbox_boxart_and_steamgriddb_extractors_filter_square_assets() {
        let xbox = serde_json::json!({
            "Images": [
                {"ImagePurpose": "Poster", "Uri": "//example.test/poster.png", "Width": 720, "Height": 1080},
                {"ImagePurpose": "FeaturePromotionalSquareArt", "Uri": "//example.test/promo.png", "Width": 1080, "Height": 1080},
                {"ImagePurpose": "BoxArt", "Uri": "https://example.test/box.png", "Width": 1080, "Height": 1080},
                {"ImagePurpose": "BoxArt", "Uri": "https://example.test/tiny.png", "Width": 64, "Height": 64}
            ]
        });
        let mut tiles = Vec::new();
        collect_xbox_tiles(&xbox, &mut tiles);
        tiles.sort_by_key(|c| c.rank);
        assert_eq!(tiles.len(), 2);
        assert_eq!(tiles[0].url, "https://example.test/box.png");
        assert_eq!(tiles[1].url, "https://example.test/promo.png");

        let cmd = serde_json::json!({
            "data": {"553850": {"common": {"clienticon": "8bb33f9fa1b3fb001122"}}}
        });
        assert_eq!(
            extract_steamcmd_clienticon(&cmd, "553850").as_deref(),
            Some("8bb33f9fa1b3fb001122")
        );

        assert_eq!(sgdb_nsfw_param(false), "false");
        assert_eq!(sgdb_nsfw_param(true), "any");

        let sgdb_search = serde_json::json!({
            "data": [
                {"id": 99, "name": "Other Edition"},
                {"id": 42, "name": "Subnautica 2"}
            ]
        });
        assert_eq!(
            extract_sgdb_game_id(&sgdb_search, "Subnautica 2").as_deref(),
            Some("42")
        );

        let sgdb_icons = serde_json::json!({
            "data": [
                {"url": "https://sgdb.test/tiny.png", "width": 32, "height": 32},
                {"url": "https://sgdb.test/wide.png", "width": 920, "height": 430},
                {"url": "https://sgdb.test/ico_untyped.ico", "width": 0, "height": 0},
                {"url": "https://sgdb.test/crisp.png", "width": 256, "height": 256}
            ]
        });
        assert_eq!(
            extract_sgdb_asset_urls(&sgdb_icons, 4),
            vec![
                "https://sgdb.test/ico_untyped.ico".to_string(),
                "https://sgdb.test/crisp.png".to_string()
            ]
        );
    }

    #[test]
    fn candidate_thumbs_stay_strictly_within_ram_caps_and_art_modes_gate_jobs() {
        let root = std::env::temp_dir().join(format!("arcana-cand-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let tile_path = root.join("src-tile.png");
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            512,
            512,
            image::Rgba([40, 110, 220, 255]),
        ))
        .save(&tile_path)
        .unwrap();
        let banner_path = root.join("src-banner.png");
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            3840,
            2160,
            image::Rgb([30, 60, 90]),
        ))
        .save(&banner_path)
        .unwrap();
        let mut logo_img = image::RgbaImage::new(1000, 400);
        for y in 100..300 {
            for x in 100..900 {
                logo_img.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        let logo_path = root.join("src-logo.png");
        image::DynamicImage::ImageRgba8(logo_img)
            .save(&logo_path)
            .unwrap();

        let tc = candidate_from_local_file(ArtSlot::Tile, &tile_path, ArtSource::Local).unwrap();
        let bc =
            candidate_from_local_file(ArtSlot::Banner, &banner_path, ArtSource::Local).unwrap();
        let lc = candidate_from_local_file(ArtSlot::Logo, &logo_path, ArtSource::Local).unwrap();

        let t_thumb = load_candidate_thumb(&tc).unwrap();
        assert_eq!((t_thumb.width, t_thumb.height), (96, 96));
        assert!(t_thumb.bytes.len() <= 96 * 96 * 4);

        let b_thumb = load_candidate_thumb(&bc).unwrap();
        assert_eq!(
            (b_thumb.width, b_thumb.height, b_thumb.rgba),
            (240, 135, false)
        );
        assert_eq!(b_thumb.bytes.len(), 240 * 135 * 3);

        let l_thumb = load_candidate_thumb(&lc).unwrap();
        assert!(l_thumb.width <= 220 && l_thumb.height <= 88 && l_thumb.rgba);

        // Verify ArtMode::None and ArtMode::Custom block automatic re-fetching in `jobs()`
        let lib = Library {
            version: 1,
            games: vec![Game {
                id: "locked-art".into(),
                title: "Locked Art".into(),
                kind: GameKind::Umu,
                path: "/bin/true".into(),
                prefix: String::new(),
                proton: String::new(),
                umu_game_id: String::new(),
                launch_arguments: String::new(),
                game_arguments: String::new(),
                pre_launch: String::new(),
                gamemode: false,
                mangohud: false,
                gamescope: false,
                hidden: false,
                favorite: false,
                categories: Vec::new(),
                cover: String::new(),
                banner: String::new(),
                icon: String::new(),
                logo: String::new(),
                cover_mode: ArtMode::Custom,
                banner_mode: ArtMode::None,
                logo_mode: ArtMode::None,
                genres: vec!["Action".into()],
                release_year: "2024".into(),
                screenshots: vec![tile_path.to_string_lossy().into_owned()],
                playtime_seconds: 0,
                last_session_seconds: 0,
                last_played: String::new(),
            }],
        };
        let pending = jobs(&lib);
        assert_eq!(pending.len(), 1); // only screenshots thumb missing
        assert!(!pending[0].need_tile);
        assert!(!pending[0].need_banner);
        assert!(!pending[0].need_logo);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn high_res_heroes_keep_native_pixels_upscale_1x_stage_and_upgrade_auto_banners() {
        let root = std::env::temp_dir().join(format!("arcana-hdhero-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        // 1. 3840x1240 (2x Steam/SGDB hero) stays native 3840x1240 on stage AND lossless on disk
        let hero_2x_path = root.join("hero_2x.png");
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            3840,
            1240,
            image::Rgb([24, 68, 120]),
        ))
        .save(&hero_2x_path)
        .unwrap();
        let stage_2x = load_hero_rgb(&hero_2x_path.to_string_lossy()).expect("2x hero");
        assert_eq!(
            (stage_2x.width, stage_2x.height, stage_2x.rgba),
            (3840, 1240, false)
        );

        let cand_2x =
            candidate_from_local_file(ArtSlot::Banner, &hero_2x_path, ArtSource::Local).unwrap();
        let prep_2x = prepare_candidate_art(&cand_2x).expect("prepared 2x");
        let saved_2x = save_prepared_art("helldivers-2", &prep_2x, &root).expect("saved 2x");
        assert!(saved_2x
            .to_string_lossy()
            .ends_with("helldivers-2-background.png"));
        assert_eq!(
            banner_dimensions(&saved_2x.to_string_lossy()),
            Some((3840, 1240))
        );

        // 2. 1920x620 (1x hero) keeps 1920x620 on disk when saved, while bicubic stage buffer reaches 3840x1240
        let hero_1x_path = root.join("hero_1x.png");
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            1920,
            620,
            image::Rgb([90, 40, 20]),
        ))
        .save(&hero_1x_path)
        .unwrap();
        let cand_1x =
            candidate_from_local_file(ArtSlot::Banner, &hero_1x_path, ArtSource::Local).unwrap();
        let prep_1x = prepare_candidate_art(&cand_1x).expect("prepared 1x");
        let saved_1x = save_prepared_art("bully", &prep_1x, &root).expect("saved 1x");
        assert_eq!(
            banner_dimensions(&saved_1x.to_string_lossy()),
            Some((1920, 620))
        );
        let stage_1x = load_hero_rgb(&saved_1x.to_string_lossy()).expect("1x stage");
        assert_eq!((stage_1x.width, stage_1x.height), (3840, 1240));

        // 3. Oversized > 4K (5120x2880) caps cleanly at 3840x2160
        let huge = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            5120,
            2880,
            image::Rgb([12, 34, 56]),
        ));
        let capped = prepare_stage_hero_rgb(huge);
        assert_eq!((capped.width, capped.height), (3840, 2160));

        // 4. SteamGridDB hero extractor puts 3840x1240 / >=1000p heroes ahead of 1920x620 while preserving order
        let sgdb_resp = serde_json::json!({
            "data": [
                {"url": "https://sgdb.test/h1_1x.png", "width": 1920, "height": 620},
                {"url": "https://sgdb.test/h2_2x.png", "width": 3840, "height": 1240},
                {"url": "https://sgdb.test/h3_1x.png", "width": 1920, "height": 620},
                {"url": "https://sgdb.test/h4_2x.png", "width": 3840, "height": 1240}
            ]
        });
        let ordered: Vec<String> = extract_sgdb_heroes(&sgdb_resp, 4)
            .into_iter()
            .map(|(_, full, _, _)| full)
            .collect();
        assert_eq!(
            ordered,
            vec![
                "https://sgdb.test/h2_2x.png",
                "https://sgdb.test/h4_2x.png",
                "https://sgdb.test/h1_1x.png",
                "https://sgdb.test/h3_1x.png",
            ]
        );

        // 5. Auto 1920x620 banner requests a >=1000px upgrade, upgrades when 2x arrives, and Custom stays untouched
        let shot_full = root.join("shot-0.png");
        let shot_thumb = shot_thumb_path(&shot_full);
        let dummy_png = png_header_with_color(256, 256, 6);
        fs::write(&shot_full, &dummy_png).unwrap();
        fs::write(&shot_thumb, &dummy_png).unwrap();

        let mut lib = Library {
            version: 1,
            games: vec![
                Game {
                    id: "auto-1x".into(),
                    title: "No Man's Sky".into(),
                    kind: GameKind::Steam,
                    path: "275850".into(),
                    prefix: String::new(),
                    proton: String::new(),
                    umu_game_id: String::new(),
                    launch_arguments: String::new(),
                    game_arguments: String::new(),
                    pre_launch: String::new(),
                    gamemode: false,
                    mangohud: false,
                    gamescope: false,
                    hidden: false,
                    favorite: false,
                    categories: Vec::new(),
                    cover: shot_full.to_string_lossy().into_owned(),
                    banner: saved_1x.to_string_lossy().into_owned(),
                    icon: shot_full.to_string_lossy().into_owned(),
                    logo: shot_full.to_string_lossy().into_owned(),
                    cover_mode: ArtMode::Auto,
                    banner_mode: ArtMode::Auto,
                    logo_mode: ArtMode::Auto,
                    genres: vec!["Exploration".into()],
                    release_year: "2016".into(),
                    screenshots: vec![shot_full.to_string_lossy().into_owned()],
                    playtime_seconds: 0,
                    last_session_seconds: 0,
                    last_played: String::new(),
                },
                Game {
                    id: "custom-1x".into(),
                    title: "Subnautica 2".into(),
                    kind: GameKind::Umu,
                    path: "/bin/true".into(),
                    prefix: String::new(),
                    proton: String::new(),
                    umu_game_id: String::new(),
                    launch_arguments: String::new(),
                    game_arguments: String::new(),
                    pre_launch: String::new(),
                    gamemode: false,
                    mangohud: false,
                    gamescope: false,
                    hidden: false,
                    favorite: false,
                    categories: Vec::new(),
                    cover: shot_full.to_string_lossy().into_owned(),
                    banner: saved_1x.to_string_lossy().into_owned(),
                    icon: shot_full.to_string_lossy().into_owned(),
                    logo: shot_full.to_string_lossy().into_owned(),
                    cover_mode: ArtMode::Auto,
                    banner_mode: ArtMode::Custom,
                    logo_mode: ArtMode::Auto,
                    genres: vec!["Survie".into()],
                    release_year: "2026".into(),
                    screenshots: vec![shot_full.to_string_lossy().into_owned()],
                    playtime_seconds: 0,
                    last_session_seconds: 0,
                    last_played: String::new(),
                },
            ],
        };
        let pending = jobs(&lib);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, "auto-1x");
        assert!(pending[0].need_banner);
        assert_eq!(pending[0].min_banner_height, CRISP_HERO_HEIGHT);

        let changed = remember_metadata(
            &mut lib,
            "auto-1x",
            FetchedMetadata {
                banner: Some(saved_2x.clone()),
                ..Default::default()
            },
        );
        assert!(changed);
        assert_eq!(lib.games[0].banner, saved_2x.to_string_lossy().as_ref());
        assert!(jobs(&lib).is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    fn png_header_with_color(width: u32, height: u32, color_type: u8) -> Vec<u8> {
        let mut bytes = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, color_type, 0, 0, 0]);
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes
    }

    #[test]
    fn icon_accent_extracts_vibrant_hue_and_rejects_monochrome() {
        // 1. Monochrome white/black/grey icon -> None (fallback #efe9de)
        let mut mono = Vec::with_capacity(32 * 32 * 4);
        for i in 0..(32 * 32) {
            let v = if i % 2 == 0 { 245 } else { 25 };
            mono.extend_from_slice(&[v, v, v, 255]);
        }
        let mono_raw = RawPixels {
            bytes: mono,
            width: 32,
            height: 32,
            rgba: true,
        };
        assert_eq!(extract_icon_accent(&mono_raw), None);

        // 2. Dark background (80%) + vivid crimson emblem (20%) -> red accent, light text
        let mut red_icon = Vec::with_capacity(32 * 32 * 4);
        for i in 0..(32 * 32) {
            if i % 5 == 0 {
                red_icon.extend_from_slice(&[215, 36, 48, 255]);
            } else {
                red_icon.extend_from_slice(&[18, 18, 22, 255]);
            }
        }
        let red_accent = extract_icon_accent(&RawPixels {
            bytes: red_icon,
            width: 32,
            height: 32,
            rgba: true,
        })
        .expect("red accent");
        assert!(red_accent.bg[0] > red_accent.bg[1] + 80);
        assert!(red_accent.bg[0] > red_accent.bg[2] + 80);
        assert!(
            !red_accent.dark_text,
            "deep crimson button should use light text"
        );

        // 3. White background + bright yellow/gold badge -> warm yellow accent, dark text
        let mut gold_icon = Vec::with_capacity(32 * 32 * 4);
        for i in 0..(32 * 32) {
            if i % 4 == 0 {
                gold_icon.extend_from_slice(&[250, 210, 35, 255]);
            } else {
                gold_icon.extend_from_slice(&[248, 248, 250, 255]);
            }
        }
        let gold_accent = extract_icon_accent(&RawPixels {
            bytes: gold_icon,
            width: 32,
            height: 32,
            rgba: true,
        })
        .expect("gold accent");
        assert!(gold_accent.bg[0] > 170 && gold_accent.bg[1] > 140 && gold_accent.bg[2] < 90);
        assert!(
            gold_accent.dark_text,
            "bright gold button should use dark text"
        );
    }

    #[test]
    fn premultiplied_logo_downscale_preserves_white_edges_and_blur_hero_downsamples() {
        // White logo bar on transparent background: downscaling 4x must not produce dark grey edge fringes.
        let mut src = image::RgbaImage::new(400, 120);
        for y in 36..84 {
            for x in 40..360 {
                src.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        let raw = RawPixels {
            bytes: src.into_raw(),
            width: 400,
            height: 120,
            rgba: true,
        };
        let scaled = scale_logo_raw(raw, 100, 40);
        assert_eq!(scaled.width, 100);
        assert_eq!(scaled.height, 30);
        for px in scaled.bytes.chunks_exact(4) {
            if px[3] > 20 {
                assert!(
                    px[0] >= 245 && px[1] >= 245 && px[2] >= 245,
                    "semi-transparent white logo pixel got dark fringe: {px:?}"
                );
            }
        }

        // Hero blur produces <= 320px wide smooth RGB image.
        let mut hero = vec![0u8; 1280 * 720 * 3];
        for y in 0..720 {
            for x in 0..1280 {
                let idx = (y * 1280 + x) * 3;
                let bright = if x < 640 { 220u8 } else { 30u8 };
                hero[idx] = bright;
                hero[idx + 1] = 100;
                hero[idx + 2] = 180;
            }
        }
        let blurred = blur_hero_rgb(&RawPixels {
            bytes: hero,
            width: 1280,
            height: 720,
            rgba: false,
        });
        assert_eq!(blurred.width, 320);
        assert_eq!(blurred.height, 180);
        assert!(!blurred.rgba);
        // Center seam at x=160 must be smoothly blended between 220 and 30, not a hard step.
        let mid = blurred.bytes[(90 * 320 + 160) * 3];
        assert!(mid > 70 && mid < 180, "expected blended seam, got {mid}");
    }

    #[test]
    fn viewport_hero_prefilter_preserves_cover_height_and_inlay_shot_antialiases() {
        // 1. 4K 16:9 hero (3840x2160) in a 1360x800 window scales down near ~1.15x cover ceiling
        // (~1635x920) so GPU bilinear never exceeds 2x, while 4K fullscreen keeps 3840x2160.
        let hero_4k = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            3840,
            2160,
            image::Rgb([80, 140, 220]),
        ));
        let windowed = prepare_stage_hero_rgb_for_viewport(hero_4k.clone(), 1360, 800);
        assert!(
            windowed.height >= 915 && windowed.height <= 925 && windowed.width < 1700,
            "unexpected 16:9 windowed hero size: {}x{}",
            windowed.width,
            windowed.height
        );
        let fullscreen_4k = prepare_stage_hero_rgb_for_viewport(hero_4k, 3840, 2160);
        assert_eq!((fullscreen_4k.width, fullscreen_4k.height), (3840, 2160));

        // 2. Panoramic 2x Steam hero (3840x1240) in 1360x800 keeps full cover height (~920px)
        // instead of shrinking width to 1564px (which would blur height to ~505px).
        let steam_2x = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            3840,
            1240,
            image::Rgb([200, 90, 40]),
        ));
        let pano_win = prepare_stage_hero_rgb_for_viewport(steam_2x, 1360, 800);
        assert!(
            pano_win.height >= 915 && pano_win.height <= 925 && pano_win.width >= 2800,
            "panoramic hero lost vertical cover resolution: {}x{}",
            pano_win.width,
            pano_win.height
        );

        // 3. Screenshot inlay anti-aliases 1px vertical stripes instead of nearest-neighbor aliasing.
        let (sw, sh) = (1920usize, 1080usize);
        let mut stripes = vec![0u8; sw * sh * 4];
        for y in 0..sh {
            for x in 0..sw {
                let v = if x % 2 == 0 { 255u8 } else { 0u8 };
                let idx = (y * sw + x) * 4;
                stripes[idx] = v;
                stripes[idx + 1] = v;
                stripes[idx + 2] = v;
                stripes[idx + 3] = 255;
            }
        }
        let (inlaid, iw, ih) =
            inlay_screenshot_rgba_scaled(&stripes, sw as u32, sh as u32, 408).expect("inlaid");
        assert_eq!(iw, 408);
        assert_eq!(ih, 230);
        // Near the top (y = 20, before variable blur kicks in), progressive box/cubic filtering
        // averages 0/255 stripes near mid-gray (~127), whereas nearest-neighbor produced 0 or 255 spikes.
        let sample = inlaid[(20 * (iw as usize) + 200) * 4];
        assert!(
            sample > 95 && sample < 160,
            "expected anti-aliased mid-gray on 1px stripes, got {sample}"
        );
    }
}
