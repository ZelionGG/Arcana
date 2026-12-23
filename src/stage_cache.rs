use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use arcana::model::{shot_row, Game};
use arcana::wallpaper::{
    blur_hero_rgb, extract_icon_accent, load_cover_thumb_rgba_scaled, load_inlaid_shot_rgba_scaled,
    load_trimmed_logo_rgba_scaled, IconAccent, RawPixels,
};

use crate::app_state::*;

static COVER_WARM_BUSY: AtomicBool = AtomicBool::new(false);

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

pub(crate) fn missing_hidden_covers(games: &[Game], cached: &HashSet<String>) -> Vec<String> {
    let mut missing = Vec::new();
    for game in games {
        if !game.hidden || game.cover.is_empty() || cached.contains(&game.cover) {
            continue;
        }
        if !missing.iter().any(|path| path == &game.cover) {
            missing.push(game.cover.clone());
            if missing.len() == 12 {
                break;
            }
        }
    }
    missing
}

pub(crate) fn hidden_prefetch_fingerprints(games: &[Game]) -> Vec<AssetFingerprint> {
    games
        .iter()
        .filter(|game| game.hidden)
        .take(2)
        .filter_map(|game| {
            let fp = fingerprint_of(game);
            (!fp.is_empty()).then_some(fp)
        })
        .collect()
}

type DecodedCover = (String, Option<(SendPixelBuf, Option<IconAccent>)>);

fn decode_cover_batch(missing: &[String], target_edge: u32) -> Vec<DecodedCover> {
    let workers = missing.len().min(4);
    let chunk_size = missing.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let handles: Vec<_> = missing
            .chunks(chunk_size)
            .map(|slice| {
                let edge = target_edge;
                scope.spawn(move || {
                    slice
                        .iter()
                        .map(|path| {
                            let loaded = load_cover_thumb_rgba_scaled(path, edge).map(|raw| {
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
            .flat_map(|handle| handle.join().unwrap_or_default())
            .collect()
    })
}

fn store_decoded_covers(decoded: Vec<DecodedCover>) {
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

pub(crate) fn preload_covers(games: &[Game], scale: f32) {
    let mut missing: Vec<String> = Vec::new();
    with_ui_caches(|c| {
        for game in games {
            if !game.cover.is_empty()
                && !c.cover_cache.contains_key(&game.cover)
                && !missing.contains(&game.cover)
            {
                missing.push(game.cover.clone());
                if missing.len() == 12 {
                    break;
                }
            }
        }
    });
    if missing.is_empty() {
        return;
    }
    let decoded = decode_cover_batch(&missing, crate::stage::cover_edge_for_scale(scale));
    store_decoded_covers(decoded);
}

pub(crate) fn warm_covers(paths: Vec<String>, scale: f32) {
    if paths.is_empty() {
        return;
    }
    if COVER_WARM_BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(move || {
        let decoded = decode_cover_batch(&paths, crate::stage::cover_edge_for_scale(scale));
        let posted = slint::invoke_from_event_loop(move || {
            store_decoded_covers(decoded);
            COVER_WARM_BUSY.store(false, Ordering::Release);
        });
        if posted.is_err() {
            COVER_WARM_BUSY.store(false, Ordering::Release);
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

// Estimate decoded pixel storage, excluding driver caches and transient decode buffers.
fn detail_bytes(detail: &CachedDetail) -> u64 {
    let pixels = |image: &slint::Image| {
        let size = image.size();
        u64::from(size.width) * u64::from(size.height)
    };
    3 * (pixels(&detail.hero) + pixels(&detail.blurred_hero))
        + 4 * (pixels(&detail.logo) + detail.shots.iter().map(pixels).sum::<u64>())
}

fn insert_detail(
    cache: &mut std::collections::VecDeque<CachedDetail>,
    entry: CachedDetail,
    budget: u64,
) {
    cache.retain(|item| item.fp.id != entry.fp.id);
    cache.push_back(entry);
    let mut bytes = cache.iter().map(detail_bytes).sum::<u64>();
    // Keep at least the newest result, including artwork requested by the launch screen.
    while cache.len() > 1 && (bytes > budget || cache.len() > 12) {
        bytes -= detail_bytes(&cache.pop_front().unwrap());
    }
}

pub(crate) fn detail_lru_put(entry: CachedDetail) {
    with_ui_caches(|c| insert_detail(&mut c.detail_lru, entry, 96 * 1024 * 1024));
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
    decode_detail_progressively(fp, viewport, abort, |_| {})
}

pub(crate) fn decode_detail_progressively(
    fp: AssetFingerprint,
    viewport: (u32, u32, f32),
    abort: impl Fn() -> bool,
    on_art: impl FnOnce(&DecodedDetail),
) -> Option<DecodedDetail> {
    if abort() {
        return None;
    }
    let (bw, bh, scale) = viewport;
    let hero_raw = if (bw, bh) == GAME_VIEWPORT {
        arcana::wallpaper::load_capped_hero_rgb(&fp.banner, bw, bh)
    } else {
        arcana::wallpaper::load_hero_rgb_for_viewport(&fp.banner, bw, bh)
    };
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
    let mut detail = DecodedDetail {
        fp,
        bucket: (bw, bh),
        hero,
        blurred_hero,
        logo,
        shots: Vec::new(),
        shot_videos: Vec::new(),
    };
    if !detail.fp.shots.is_empty() {
        on_art(&detail);
    }
    for (shot_path, is_video) in &detail.fp.shots {
        if abort() {
            return None;
        }
        if let Some(px) = load_inlaid_shot_rgba_scaled(shot_path, shot_max_w) {
            detail.shots.push(SendPixelBuf::from_raw(px));
            detail.shot_videos.push(*is_video);
        }
    }
    Some(detail)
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

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use arcana::model::{ArtMode, Game, GameKind};

    use super::missing_hidden_covers;

    #[test]
    fn selection_publishes_art_before_reading_shots_and_can_be_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let banner = dir.path().join("banner.png");
        let shot = dir.path().join("shot.png");
        image::RgbImage::new(64, 36).save(&banner).unwrap();
        let mut fp = super::fingerprint_of(&game("selected", false, ""));
        fp.banner = banner.to_string_lossy().into_owned();
        fp.shots.push((shot.to_string_lossy().into_owned(), true));
        let viewport = (1280, 800, 1.0);
        let complete = super::decode_detail_progressively(
            fp.clone(),
            viewport,
            || false,
            |art| {
                assert!(art.hero.is_some() && art.blurred_hero.is_some());
                assert!(art.shots.is_empty());
                std::fs::copy(&banner, &shot).unwrap();
            },
        )
        .unwrap();
        assert_eq!(complete.shots.len(), 1);
        assert_eq!(complete.shot_videos, [true]);

        let cancelled = std::cell::Cell::new(false);
        assert!(super::decode_detail_progressively(
            fp,
            viewport,
            || cancelled.get(),
            |_| cancelled.set(true)
        )
        .is_none());
    }

    #[test]
    fn detail_budget_evicts_oldest_by_pixel_size_and_replaces_the_same_game() {
        let detail = |id: &str, width| {
            let mut item = super::build_cached_detail(
                super::decode_detail_assets(
                    super::fingerprint_of(&game(id, false, "")),
                    (1280, 800, 1.0),
                    || false,
                )
                .unwrap(),
            );
            item.hero = slint::Image::from_rgb8(slint::SharedPixelBuffer::new(width, 10));
            item
        };
        let mut cache = std::collections::VecDeque::new();
        super::insert_detail(&mut cache, detail("first", 10), 600);
        super::insert_detail(&mut cache, detail("second", 10), 600);
        assert_eq!(cache.len(), 2);
        super::insert_detail(&mut cache, detail("second", 15), 600);
        assert_eq!(cache.len(), 1);
        assert_eq!(cache[0].fp.id, "second");
        assert_eq!(super::detail_bytes(&cache[0]), 450);
    }

    #[test]
    fn compact_decode_preserves_aspect_ratio_and_the_separate_loader_blur() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wide.png");
        image::RgbImage::new(1920, 960).save(&path).unwrap();
        let mut fp = super::fingerprint_of(&game("wide", false, ""));
        fp.banner = path.display().to_string();
        let (w, h) = super::GAME_VIEWPORT;
        let item = super::build_cached_detail(
            super::decode_detail_assets(fp, (w, h, 1.0), || false).unwrap(),
        );
        assert_eq!(
            (item.hero.size().width, item.hero.size().height),
            (1280, 640)
        );
        assert_eq!(item.blurred_hero.size().width, 320);
    }

    fn game(id: &str, hidden: bool, cover: &str) -> Game {
        Game {
            id: id.into(),
            title: id.into(),
            kind: GameKind::Native,
            path: String::new(),
            prefix: String::new(),
            proton: String::new(),
            umu_game_id: String::new(),
            launch_arguments: String::new(),
            game_arguments: String::new(),
            pre_launch: String::new(),
            gamemode: false,
            mangohud: false,
            gamescope: false,
            hidden,
            favorite: false,
            categories: Vec::new(),
            cover: cover.into(),
            banner: String::new(),
            icon: String::new(),
            logo: String::new(),
            cover_mode: ArtMode::Auto,
            banner_mode: ArtMode::Auto,
            logo_mode: ArtMode::Auto,
            genres: Vec::new(),
            release_year: String::new(),
            screenshots: Vec::new(),
            trailers: Vec::new(),
            trailers_checked: false,
            playtime_seconds: 0,
            last_session_seconds: 0,
            last_played: String::new(),
            runtime: String::new(),
        }
    }

    #[test]
    fn missing_hidden_covers_skips_cached_and_visible_rows() {
        let games = vec![
            game("shelf", false, "/covers/shelf.png"),
            game("blank", true, ""),
            game("ready", true, "/covers/ready.png"),
            game("secret", true, "/covers/secret.png"),
            game("again", true, "/covers/secret.png"),
        ];
        let cached = HashSet::from(["/covers/ready.png".into()]);
        assert_eq!(
            missing_hidden_covers(&games, &cached),
            vec!["/covers/secret.png".to_string()]
        );
    }
}
