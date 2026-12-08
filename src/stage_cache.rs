use arcana::model::{shot_row, Game};
use arcana::wallpaper::{
    blur_hero_rgb, extract_icon_accent, load_cover_thumb_rgba_scaled, load_hero_rgb_for_viewport,
    load_inlaid_shot_rgba_scaled, load_trimmed_logo_rgba_scaled, IconAccent, RawPixels,
};

use crate::app_state::*;

pub(crate) fn forget_details_for(id: &str) {
    with_ui_caches(|c| {
        c.detail_lru.retain(|item| item.fp.id != id);
    });
}

pub(crate) fn keep_detail_bucket(bucket: (u32, u32)) {
    with_ui_caches(|c| {
        c.detail_lru.retain(|item| item.bucket == bucket);
    });
}

pub(crate) fn clear_covers() {
    with_ui_caches(|c| c.cover_cache.clear());
}

pub(crate) fn load_image(path: &str) -> (slint::Image, bool) {
    if path.is_empty() {
        return (slint::Image::default(), false);
    }
    match slint::Image::load_from_path(std::path::Path::new(path)) {
        Ok(image) => (image, true),
        Err(_) => (slint::Image::default(), false),
    }
}

pub(crate) fn raw_to_slint_image(raw: RawPixels) -> slint::Image {
    SendPixelBuf::from_raw(raw).into_image()
}

fn cached_entry_from_raw(raw: RawPixels) -> CachedCoverEntry {
    let accent = extract_icon_accent(&raw);
    (raw_to_slint_image(raw), true, accent)
}

pub(crate) fn invalidate_game_caches(game_id: &str, cover_paths: &[&str]) {
    with_ui_caches(|c| {
        for p in cover_paths {
            if !p.is_empty() {
                c.cover_cache.remove(*p);
            }
        }
        c.detail_lru.retain(|item| item.fp.id != game_id);
        c.shown_hero_key = None;
    });
}

pub(crate) fn preload_covers(games: &[Game], scale: f32) {
    let mut missing: Vec<String> = Vec::new();
    with_ui_caches(|c| {
        for game in games {
            if !game.cover.is_empty()
                && !c.cover_cache.contains_key(&game.cover)
                && !missing.contains(&game.cover)
            {
                missing.push(game.cover.clone());
            }
        }
    });
    if missing.is_empty() {
        return;
    }
    let target_edge = crate::stage::cover_edge_for_scale(scale);
    let workers = missing.len().min(4);
    let chunk_size = missing.len().div_ceil(workers);
    let decoded: Vec<(String, Option<(SendPixelBuf, Option<IconAccent>)>)> =
        std::thread::scope(|scope| {
            let handles: Vec<_> = missing
                .chunks(chunk_size)
                .map(|slice| {
                    scope.spawn(move || {
                        slice
                            .iter()
                            .map(|path| {
                                let loaded =
                                    load_cover_thumb_rgba_scaled(path, target_edge).map(|raw| {
                                        let acc = extract_icon_accent(&raw);
                                        (SendPixelBuf::from_raw(raw), acc)
                                    });
                                (path.clone(), loaded)
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().unwrap_or_default())
                .collect()
        });
    with_ui_caches(|c| {
        for (path, loaded) in decoded {
            let entry = if let Some((buf, acc)) = loaded {
                (buf.into_image(), true, acc)
            } else {
                let (img, ok) = load_image(&path);
                (img, ok, None)
            };
            c.cover_cache.insert(path, entry);
        }
    });
}

pub(crate) fn cached_cover_with_accent(path: &str, scale: f32) -> CachedCoverEntry {
    if path.is_empty() {
        return (slint::Image::default(), false, None);
    }
    if let Some(entry) = with_ui_caches(|c| c.cover_cache.get(path).cloned()) {
        return entry;
    }
    let target_edge = crate::stage::cover_edge_for_scale(scale);
    let entry = load_cover_thumb_rgba_scaled(path, target_edge)
        .map(cached_entry_from_raw)
        .unwrap_or_else(|| {
            let (img, ok) = load_image(path);
            (img, ok, None)
        });
    with_ui_caches(|c| {
        c.cover_cache.insert(path.to_string(), entry.clone());
    });
    entry
}

pub(crate) fn cached_cover(path: &str, scale: f32) -> (slint::Image, bool) {
    let (img, ok, _) = cached_cover_with_accent(path, scale);
    (img, ok)
}

pub(crate) fn detail_lru_get(fp: &AssetFingerprint, bucket: (u32, u32)) -> Option<CachedDetail> {
    with_ui_caches(|c| {
        let pos = c
            .detail_lru
            .iter()
            .position(|item| &item.fp == fp && item.bucket == bucket)?;
        let item = c.detail_lru.remove(pos)?;
        c.detail_lru.push_back(item.clone());
        Some(item)
    })
}

pub(crate) fn detail_lru_contains(fp: &AssetFingerprint, bucket: (u32, u32)) -> bool {
    with_ui_caches(|c| {
        c.detail_lru
            .iter()
            .any(|item| &item.fp == fp && item.bucket == bucket)
    })
}

pub(crate) fn detail_lru_put(entry: CachedDetail) {
    with_ui_caches(|c| {
        if let Some(pos) = c
            .detail_lru
            .iter()
            .position(|item| item.fp.id == entry.fp.id)
        {
            c.detail_lru.remove(pos);
        }
        if c.detail_lru.len() >= DETAIL_CACHE_LIMIT {
            c.detail_lru.pop_front();
        }
        c.detail_lru.push_back(entry);
    });
}

pub(crate) fn fingerprint_of(game: &Game) -> AssetFingerprint {
    AssetFingerprint {
        id: game.id.clone(),
        banner: game.banner.clone(),
        logo: game.logo.clone(),
        shots: shot_row(game),
    }
}

pub(crate) fn decode_detail_assets(
    fp: AssetFingerprint,
    viewport: (u32, u32, f32),
    abort: impl Fn() -> bool,
) -> Option<DecodedDetail> {
    if abort() {
        return None;
    }
    let (bw, bh, scale) = viewport;
    let hero_raw = load_hero_rgb_for_viewport(&fp.banner, bw, bh);
    if abort() {
        return None;
    }
    let blurred_hero = hero_raw
        .as_ref()
        .map(blur_hero_rgb)
        .filter(|px| px.width > 0 && px.height > 0)
        .map(SendPixelBuf::from_raw);
    let hero = hero_raw.map(SendPixelBuf::from_raw);
    if abort() {
        return None;
    }
    let (logo_w, logo_h) = crate::stage::logo_bounds_for_scale(scale);
    let logo = load_trimmed_logo_rgba_scaled(&fp.logo, logo_w, logo_h).map(SendPixelBuf::from_raw);
    if abort() {
        return None;
    }
    let shot_max_w = (((bw / 4) as f32 * 1.2).round() as u32).clamp(384, 960);
    let mut shots = Vec::with_capacity(fp.shots.len());
    let mut shot_videos = Vec::with_capacity(fp.shots.len());
    for (shot_path, is_video) in &fp.shots {
        if abort() {
            return None;
        }
        if let Some(px) = load_inlaid_shot_rgba_scaled(shot_path, shot_max_w) {
            shots.push(SendPixelBuf::from_raw(px));
            shot_videos.push(*is_video);
        }
    }
    Some(DecodedDetail {
        fp,
        bucket: (bw, bh),
        hero,
        blurred_hero,
        logo,
        shots,
        shot_videos,
    })
}

pub(crate) fn build_cached_detail(decoded: DecodedDetail) -> CachedDetail {
    let (hero, has_hero) = match decoded.hero {
        Some(buf) => (buf.into_image(), true),
        None => (slint::Image::default(), false),
    };
    let blurred_hero = decoded
        .blurred_hero
        .map(SendPixelBuf::into_image)
        .unwrap_or_else(|| hero.clone());
    let (logo, has_logo) = match decoded.logo {
        Some(buf) => (buf.into_image(), true),
        None => (slint::Image::default(), false),
    };
    let shots = decoded
        .shots
        .into_iter()
        .map(SendPixelBuf::into_image)
        .collect();
    CachedDetail {
        fp: decoded.fp,
        bucket: decoded.bucket,
        hero,
        blurred_hero,
        has_hero,
        logo,
        has_logo,
        shots,
        shot_videos: decoded.shot_videos,
    }
}

pub(crate) fn remember_cover(path: String, image: slint::Image, accent: Option<IconAccent>) {
    with_ui_caches(|c| {
        c.cover_cache.insert(path, (image, true, accent));
    });
}
