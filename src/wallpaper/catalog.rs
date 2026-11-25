use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::model::AppSettings;

use super::fetch::write_banner_bytes;
use super::pixels::{
    decode_best_icon_bytes, prepare_stage_hero_rgb, resize_dynamic_smooth, scale_logo_raw,
    square_cover_thumb, tile_dimensions, trim_logo_rgba,
};
use super::shape::{
    art_is_usable, is_square_aspect, is_square_tile, png_has_alpha, raster_file_extension,
    titles_match,
};
use super::sources::{
    collect_xbox, collect_xbox_tiles, extract_steamcmd_asset_rels, extract_steamcmd_clienticon,
    extract_steamcmd_group_rels, extract_steamcmd_logo_rels, fetch_steam_appdetails,
    fetch_steamcmd_info, fetch_steamgriddb_candidates, fetch_xbox_product, get_bytes_capped,
    json_id, read_cached_steam_file, storesearch_items, xbox_product_id,
};
use super::{
    ArtCandidate, ArtCatalog, ArtSlot, ArtSource, CurrentArtPaths, PreparedArt, RawPixels,
    CRISP_HERO_HEIGHT, HERO_MAX_H, HERO_MAX_W, MAX_CANDIDATES_PER_SLOT, MIN_TILE_EDGE,
    TILE_SAVE_EDGE,
};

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
    let items = storesearch_items(trimmed)?;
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

    let sources = CatalogSources {
        app_id,
        steam_data,
        steamcmd_info,
        xbox_doc,
        sgdb_icons,
        sgdb_grids,
        sgdb_heroes,
        sgdb_logos,
        steam_cache_dir,
        lang,
        current,
    };
    collect_tiles(&mut catalog.tiles, &sources);
    collect_banners(&mut catalog.banners, &sources);
    collect_logos(&mut catalog.logos, &sources);
    catalog
}

struct CatalogSources<'a> {
    app_id: Option<String>,
    steam_data: Option<Value>,
    steamcmd_info: Option<Value>,
    xbox_doc: Option<Value>,
    sgdb_icons: Vec<(String, String, u32, u32)>,
    sgdb_grids: Vec<(String, String, u32, u32)>,
    sgdb_heroes: Vec<(String, String, u32, u32)>,
    sgdb_logos: Vec<(String, String, u32, u32)>,
    steam_cache_dir: Option<&'a Path>,
    lang: &'a str,
    current: &'a CurrentArtPaths,
}

fn collect_tiles(out: &mut Vec<ArtCandidate>, sources: &CatalogSources<'_>) {
    // --- TILES (Steam clienticon -> Local icon -> Xbox BoxArt -> SGDB icons -> SGDB 1:1 grids) ---
    if let (Some(ref aid), Some(ref info)) = (&sources.app_id, &sources.steamcmd_info) {
        if let Some(hash) = extract_steamcmd_clienticon(info, aid) {
            let url = format!("https://shared.akamai.steamstatic.com/community_assets/images/apps/{aid}/{hash}.ico");
            push_unique_candidate(
                out,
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
    if !sources.current.local_icon.is_empty() && sources.current.local_icon != sources.current.tile
    {
        if let Ok(bytes) = fs::read(&sources.current.local_icon) {
            if tile_dimensions(&bytes).is_some_and(|(w, h)| is_square_tile(w, h)) {
                if let Some(c) = candidate_from_local_file(
                    ArtSlot::Tile,
                    Path::new(&sources.current.local_icon),
                    ArtSource::Local,
                ) {
                    push_unique_candidate(out, c);
                }
            }
        }
    }
    if let Some(ref doc) = sources.xbox_doc {
        let mut xtiles = Vec::new();
        collect_xbox_tiles(doc, &mut xtiles);
        xtiles.sort_by_key(|c| c.rank);
        for (idx, xt) in xtiles.into_iter().take(4).enumerate() {
            let sep = if xt.url.contains('?') { '&' } else { '?' };
            push_unique_candidate(
                out,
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
    for (idx, (thumb, full, w, h)) in sources.sgdb_icons.iter().cloned().enumerate() {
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
            out,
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
    for (idx, (thumb, full, w, h)) in sources.sgdb_grids.iter().cloned().enumerate() {
        if w > 0 && h > 0 && !is_square_tile(w, h) {
            continue;
        }
        let detail = if w > 0 && h > 0 {
            format!("{w}×{h}")
        } else {
            "1:1".into()
        };
        push_unique_candidate(
            out,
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
}
fn collect_banners(out: &mut Vec<ArtCandidate>, sources: &CatalogSources<'_>) {
    // --- BANNERS (Xbox SuperHeroArt 16:9 4K -> Steam library_hero_2x -> Steam background_raw -> SGDB heroes -> 16:9 captures) ---
    let mut xbox_shots_deferred = Vec::new();
    if let Some(ref doc) = sources.xbox_doc {
        let mut heroes = Vec::new();
        let mut shots = Vec::new();
        collect_xbox(doc, &mut heroes, &mut shots);
        heroes.sort_by_key(|c| c.rank);
        for (idx, h) in heroes.into_iter().take(4).enumerate() {
            let sep = if h.url.contains('?') { '&' } else { '?' };
            push_unique_candidate(
                out,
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

    if let Some(ref aid) = sources.app_id {
        let mut local_hero_cand = None;
        let mut local_hero_is_crisp = false;
        if let Some(cache_root) = sources.steam_cache_dir {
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
                push_unique_candidate(out, c);
            }
        } else {
            let mut pushed_cmd_hero = false;
            if let Some(ref info) = sources.steamcmd_info {
                let rels_2x =
                    extract_steamcmd_group_rels(info, aid, "library_hero", sources.lang, "image2x");
                let rels_all = extract_steamcmd_asset_rels(info, aid, "library_hero", sources.lang);
                if let Some(full_rel) = rels_2x.first().or_else(|| rels_all.first()) {
                    let thumb_rel = rels_all.last().unwrap_or(full_rel);
                    let detail = if !rels_2x.is_empty() {
                        "Hero 2×"
                    } else {
                        "Hero"
                    };
                    push_unique_candidate(
                        out,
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
                    out,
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
                push_unique_candidate(out, c);
            }
        }
    }

    if let Some(ref data) = sources.steam_data {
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
                out,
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

    for (idx, (thumb, full, w, h)) in sources.sgdb_heroes.iter().cloned().enumerate() {
        let detail = if w > 0 && h > 0 {
            format!("{w}×{h}")
        } else {
            "Hero".into()
        };
        push_unique_candidate(
            out,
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

    if let Some(ref data) = sources.steam_data {
        if let Some(shots) = data.get("screenshots").and_then(Value::as_array) {
            for (idx, shot) in shots.iter().take(4).enumerate() {
                let full = shot.get("path_full").and_then(Value::as_str).unwrap_or("");
                let thumb = shot
                    .get("path_thumbnail")
                    .and_then(Value::as_str)
                    .unwrap_or(full);
                if !full.is_empty() {
                    push_unique_candidate(
                        out,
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
            out,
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
}
fn collect_logos(out: &mut Vec<ArtCandidate>, sources: &CatalogSources<'_>) {
    // --- LOGOS (Steam official -> SteamGridDB logos) ---
    if let Some(ref aid) = sources.app_id {
        let mut added_local_logo = false;
        if let Some(cache_root) = sources.steam_cache_dir {
            if let Some(cached_logo) =
                read_cached_steam_file(&cache_root.join(aid), &["logo_2x.png", "logo.png"])
            {
                if let Ok(bytes) = fs::read(&cached_logo) {
                    if png_has_alpha(&bytes) {
                        if let Some(mut c) =
                            candidate_from_local_file(ArtSlot::Logo, &cached_logo, ArtSource::Steam)
                        {
                            c.detail = "Logo".into();
                            push_unique_candidate(out, c);
                            added_local_logo = true;
                        }
                    }
                }
            }
        }
        if !added_local_logo {
            let mut pushed_cmd_logo = false;
            if let Some(ref info) = sources.steamcmd_info {
                let rels = extract_steamcmd_logo_rels(info, aid, sources.lang);
                if let Some(full_rel) = rels.first() {
                    let thumb_rel = rels.last().unwrap_or(full_rel);
                    push_unique_candidate(
                        out,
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
                    out,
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
    for (idx, (thumb, full, w, h)) in sources.sgdb_logos.iter().cloned().enumerate() {
        let detail = if w > 0 && h > 0 {
            format!("{w}×{h}")
        } else {
            "Logo".into()
        };
        push_unique_candidate(
            out,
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
