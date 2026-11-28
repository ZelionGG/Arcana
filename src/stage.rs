use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use arcana::import::{save_library, save_settings};
use arcana::model::{format_last_played, format_session, format_total, shot_row, Game, GameKind};
use arcana::paths;
use arcana::wallpaper::{
    blur_hero_rgb, extract_icon_accent, load_cover_thumb_rgba_scaled, load_hero_rgb_for_viewport,
    load_inlaid_shot_rgba_scaled, load_trimmed_logo_rgba_scaled, IconAccent, RawPixels,
};

use crate::app_state::*;
use crate::preview::PreviewPlayer;
use crate::shelf::{card_from, publish};
use crate::MainWindow;

pub(crate) fn cover_edge_for_scale(scale: f32) -> u32 {
    ((140.0 * scale.clamp(1.0, 2.5)).round() as u32).clamp(140, 350)
}

pub(crate) fn logo_bounds_for_scale(scale: f32) -> (u32, u32) {
    let s = scale.clamp(1.0, 2.5);
    (
        ((484.0 * s).round() as u32).clamp(484, 1210),
        ((194.0 * s).round() as u32).clamp(194, 485),
    )
}

pub(crate) fn quantize_viewport(phys_w: u32, phys_h: u32, scale: f32) -> (u32, u32, u32) {
    let s = scale.clamp(1.0, 2.5);
    let pct = (s * 100.0).round() as u32;
    let raw_w = if phys_w >= 320 {
        phys_w
    } else {
        (1360.0 * s).round() as u32
    };
    let raw_h = if phys_h >= 240 {
        phys_h
    } else {
        (800.0 * s).round() as u32
    };
    let bw = raw_w.div_ceil(160).saturating_mul(160).clamp(1280, 3840);
    let bh = raw_h.div_ceil(160).saturating_mul(160).clamp(800, 2160);
    (bw, bh, pct.max(100))
}

pub(crate) fn window_viewport_bucket(ui: &MainWindow) -> (u32, u32, u32) {
    let sz = ui.window().size();
    quantize_viewport(sz.width, sz.height, ui.window().scale_factor())
}

pub(crate) fn spawn_wallpapers(ui: slint::Weak<MainWindow>, state: Arc<Mutex<AppState>>) {
    let (pending, lang, settings, scale) = {
        let app = state.lock().expect("library");
        let settings = app.settings.clone();
        let scale = app.loader.scale();
        let key_sig = settings.steamgriddb_api_key.trim().to_string();
        let jobs = arcana::wallpaper::jobs(&app.library)
            .into_iter()
            .filter_map(|mut job| {
                if app.attempted_auto.contains(&(
                    job.id.clone(),
                    key_sig.clone(),
                    settings.steamgriddb_nsfw,
                )) {
                    job.need_tile = false;
                    job.need_banner = false;
                    job.need_logo = false;
                }
                (job.need_tile
                    || job.need_banner
                    || job.need_logo
                    || job.need_meta
                    || job.need_shots
                    || job.need_trailers)
                    .then_some(job)
            })
            .collect::<Vec<_>>();
        (jobs, app.lang, settings, scale)
    };
    if pending.is_empty() {
        return;
    }
    let artwork = paths::artwork_dir();
    let steam_cache = paths::steam_library_cache_dir();
    let target_edge = cover_edge_for_scale(scale);
    std::thread::spawn(move || {
        let cache_opt = steam_cache.is_dir().then_some(steam_cache.as_path());
        let key_sig = settings.steamgriddb_api_key.trim().to_string();
        for job in pending {
            let id = job.id.clone();
            let had_art_req = job.need_tile || job.need_banner || job.need_logo;
            let fetched =
                arcana::wallpaper::fetch_metadata(&job, &artwork, cache_opt, lang, &settings);
            let decoded_tile = fetched
                .tile
                .as_ref()
                .and_then(|p| p.to_str())
                .and_then(|s| {
                    load_cover_thumb_rgba_scaled(s, target_edge).map(|px| {
                        let acc = extract_icon_accent(&px);
                        (s.to_string(), SendPixelBuf::from_raw(px), acc)
                    })
                });
            let (did_change, refresh_selected) = {
                let mut app = state.lock().expect("library");
                if had_art_req {
                    app.attempted_auto.insert((
                        id.clone(),
                        key_sig.clone(),
                        settings.steamgriddb_nsfw,
                    ));
                }
                let changed = arcana::wallpaper::remember_metadata(&mut app.library, &id, fetched);
                if changed {
                    let _ = save_library(&app.library_path, &app.library);
                }
                let is_sel = selected_id(&app).as_deref() == Some(id.as_str());
                (changed, changed && is_sel)
            };
            if !did_change {
                continue;
            }
            let state = state.clone();
            let ui = ui.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(window) = ui.upgrade() else {
                    return;
                };
                DETAIL_LRU.with(|lru| {
                    lru.borrow_mut().retain(|item| item.fp.id != id);
                });
                let previewing = matches!(window.get_mode(), MODE_ADD | MODE_VISUALS);
                if let Some((tile_path, send_buf, acc)) = decoded_tile {
                    COVER_CACHE.with(|cache| {
                        cache
                            .borrow_mut()
                            .insert(tile_path, (send_buf.into_image(), true, acc));
                    });
                    if !previewing {
                        let scale = window.window().scale_factor();
                        let row_target = {
                            let app = state.lock().expect("library");
                            app.visible_ids
                                .iter()
                                .position(|vid| vid == &id)
                                .and_then(|row| {
                                    let running = app.live.contains_key(&id);
                                    app.library
                                        .games
                                        .iter()
                                        .find(|g| g.id == id)
                                        .cloned()
                                        .map(|fresh| (row, row == app.selected, fresh, running))
                                })
                        };
                        if let Some((row, row_is_sel, fresh_game, running)) = row_target {
                            let cards_model = window.get_cards();
                            if row < cards_model.row_count() {
                                cards_model
                                    .set_row_data(row, card_from(&fresh_game, running, scale));
                                if row_is_sel {
                                    window.invoke_sync_shown_card();
                                }
                            }
                        }
                    }
                }
                if refresh_selected && !previewing {
                    invalidate_game_caches(&id, &[]);
                    sync_selection(&window, &state, false);
                }
            });
        }
    });
}

fn load_image(path: &str) -> (slint::Image, bool) {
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

pub(crate) type CachedCoverEntry = (slint::Image, bool, Option<IconAccent>);

fn cached_entry_from_raw(raw: RawPixels) -> CachedCoverEntry {
    let accent = extract_icon_accent(&raw);
    (raw_to_slint_image(raw), true, accent)
}

pub(crate) fn apply_play_accent(ui: &MainWindow, accent: Option<IconAccent>) {
    if let Some(acc) = accent {
        ui.set_play_bg(slint::Color::from_rgb_u8(acc.bg[0], acc.bg[1], acc.bg[2]));
        ui.set_play_hover_bg(slint::Color::from_rgb_u8(
            acc.hover_bg[0],
            acc.hover_bg[1],
            acc.hover_bg[2],
        ));
        if acc.dark_text {
            ui.set_play_fg(slint::Color::from_rgb_u8(0x19, 0x19, 0x1b));
        } else {
            ui.set_play_fg(slint::Color::from_rgb_u8(0xef, 0xe9, 0xde));
        }
    } else {
        ui.set_play_bg(slint::Color::from_rgb_u8(0xef, 0xe9, 0xde));
        ui.set_play_hover_bg(slint::Color::from_rgb_u8(0xf7, 0xf4, 0xee));
        ui.set_play_fg(slint::Color::from_rgb_u8(0x19, 0x19, 0x1b));
    }
}

thread_local! {
    static COVER_CACHE: RefCell<HashMap<String, CachedCoverEntry>> = RefCell::new(HashMap::new());
    static DETAIL_LRU: RefCell<VecDeque<CachedDetail>> = RefCell::new(VecDeque::new());
    static SHOWN_HERO_KEY: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub(crate) fn invalidate_game_caches(game_id: &str, cover_paths: &[&str]) {
    COVER_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        for p in cover_paths {
            if !p.is_empty() {
                map.remove(*p);
            }
        }
    });
    DETAIL_LRU.with(|lru| {
        lru.borrow_mut().retain(|item| item.fp.id != game_id);
    });
    SHOWN_HERO_KEY.with(|slot| {
        *slot.borrow_mut() = None;
    });
}

pub(crate) fn preload_covers(games: &[Game], scale: f32) {
    let mut missing: Vec<String> = Vec::new();
    COVER_CACHE.with(|cache| {
        let map = cache.borrow();
        for game in games {
            if !game.cover.is_empty()
                && !map.contains_key(&game.cover)
                && !missing.contains(&game.cover)
            {
                missing.push(game.cover.clone());
            }
        }
    });
    if missing.is_empty() {
        return;
    }
    let target_edge = cover_edge_for_scale(scale);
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
    COVER_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        for (path, loaded) in decoded {
            let entry = if let Some((buf, acc)) = loaded {
                (buf.into_image(), true, acc)
            } else {
                let (img, ok) = load_image(&path);
                (img, ok, None)
            };
            map.insert(path, entry);
        }
    });
}

fn cached_cover_with_accent(path: &str, scale: f32) -> CachedCoverEntry {
    if path.is_empty() {
        return (slint::Image::default(), false, None);
    }
    if let Some(entry) = COVER_CACHE.with(|cache| cache.borrow().get(path).cloned()) {
        return entry;
    }
    let target_edge = cover_edge_for_scale(scale);
    let entry = load_cover_thumb_rgba_scaled(path, target_edge)
        .map(cached_entry_from_raw)
        .unwrap_or_else(|| {
            let (img, ok) = load_image(path);
            (img, ok, None)
        });
    COVER_CACHE.with(|cache| {
        cache.borrow_mut().insert(path.to_string(), entry.clone());
    });
    entry
}

pub(crate) fn cached_cover(path: &str, scale: f32) -> (slint::Image, bool) {
    let (img, ok, _) = cached_cover_with_accent(path, scale);
    (img, ok)
}

fn detail_lru_get(fp: &AssetFingerprint, bucket: (u32, u32)) -> Option<CachedDetail> {
    DETAIL_LRU.with(|lru| {
        let mut list = lru.borrow_mut();
        let pos = list
            .iter()
            .position(|item| &item.fp == fp && item.bucket == bucket)?;
        let item = list.remove(pos)?;
        list.push_back(item.clone());
        Some(item)
    })
}

fn detail_lru_contains(fp: &AssetFingerprint, bucket: (u32, u32)) -> bool {
    DETAIL_LRU.with(|lru| {
        lru.borrow()
            .iter()
            .any(|item| &item.fp == fp && item.bucket == bucket)
    })
}

fn detail_lru_put(entry: CachedDetail) {
    DETAIL_LRU.with(|lru| {
        let mut list = lru.borrow_mut();
        if let Some(pos) = list.iter().position(|item| item.fp.id == entry.fp.id) {
            list.remove(pos);
        }
        if list.len() >= DETAIL_CACHE_LIMIT {
            list.pop_front();
        }
        list.push_back(entry);
    });
}

fn fingerprint_of(game: &Game) -> AssetFingerprint {
    AssetFingerprint {
        id: game.id.clone(),
        banner: game.banner.clone(),
        logo: game.logo.clone(),
        shots: shot_row(game),
    }
}

pub(crate) fn set_hero_smooth(
    ui: &MainWindow,
    key: &str,
    hero: slint::Image,
    blurred_hero: slint::Image,
    has_hero: bool,
) {
    let effective_key = if has_hero { key } else { "" };
    let first_time = SHOWN_HERO_KEY.with(|slot| {
        let mut prev = slot.borrow_mut();
        match prev.as_deref() {
            None => {
                *prev = Some(effective_key.to_string());
                Some(true)
            }
            Some(old) if old == effective_key => None,
            Some(_) => {
                *prev = Some(effective_key.to_string());
                Some(false)
            }
        }
    });
    match first_time {
        Some(true) => {
            ui.set_current_hero(hero);
            ui.set_current_blurred_hero(blurred_hero);
            ui.set_current_has_hero(has_hero);
        }
        Some(false) => {
            ui.invoke_transition_hero(hero, blurred_hero, has_hero);
        }
        None => {
            if has_hero {
                ui.set_current_hero(hero);
                ui.set_current_blurred_hero(blurred_hero);
            }
        }
    }
}

fn apply_cached_detail(ui: &MainWindow, detail: &CachedDetail) {
    ui.set_current_logo_pending(false);
    ui.set_current_logo(detail.logo.clone());
    ui.set_current_has_logo(detail.has_logo);
    publish_shots(ui, detail.shots.clone(), detail.shot_videos.clone());
    set_hero_smooth(
        ui,
        &detail.fp.banner,
        detail.hero.clone(),
        detail.blurred_hero.clone(),
        detail.has_hero,
    );
}

fn sync_tick(ui: &MainWindow, state: &mut AppState) {
    let clock = local_clock();
    if ui.get_current_clock().as_str() != clock {
        ui.set_current_clock(clock.into());
    }
    if let Some((_, armed_at)) = &state.confirm_stop_for {
        if armed_at.elapsed() >= STOP_CONFIRM_WINDOW {
            state.confirm_stop_for = None;
            ui.set_confirm_stop(false);
        }
    }
    let Some(id) = state.visible_ids.get(state.selected) else {
        return;
    };
    let Some(session) = state.live.get(id) else {
        return;
    };
    let Some(game) = state.library.games.iter().find(|game| &game.id == id) else {
        return;
    };
    let live_secs = session.started.elapsed().as_secs();
    ui.set_current_session(format_session(live_secs, true).into());
    ui.set_current_total(format_total(game.playtime_seconds + live_secs).into());
}

pub(crate) fn sync_detail_meta(ui: &MainWindow, state: &AppState) -> Option<Game> {
    let Some(id) = state.visible_ids.get(state.selected) else {
        ui.set_current_title(SharedString::new());
        ui.set_current_locked(false);
        ui.set_current_steam(false);
        ui.set_current_native(false);
        ui.set_current_running(false);
        ui.set_current_favorite(false);
        ui.set_confirm_stop(false);
        apply_play_accent(ui, None);
        ui.set_current_session("—".into());
        ui.set_current_total("0 s".into());
        ui.set_current_last_played("—".into());
        ui.set_current_release_year(SharedString::new());
        ui.set_current_genres(string_model(&[]));
        return None;
    };
    let game = state
        .library
        .games
        .iter()
        .find(|game| &game.id == id)?
        .clone();
    let live = state
        .live
        .get(&game.id)
        .map(|session| session.started.elapsed().as_secs());
    let confirming = state
        .confirm_stop_for
        .as_ref()
        .map(|(cid, at)| cid == &game.id && at.elapsed() < STOP_CONFIRM_WINDOW)
        .unwrap_or(false);
    let session_seconds = live.unwrap_or(game.last_session_seconds);
    let total = game.playtime_seconds + live.unwrap_or(0);
    let genres = if !game.genres.is_empty() {
        &game.genres
    } else {
        &game.categories
    };
    let scale = ui.window().scale_factor();
    let (_, _, accent) = cached_cover_with_accent(&game.cover, scale);
    ui.set_current_title(game.title.clone().into());
    ui.set_current_locked(game.is_locked());
    ui.set_current_steam(game.kind == GameKind::Steam);
    ui.set_current_native(game.kind == GameKind::Native);
    ui.set_current_running(live.is_some());
    ui.set_current_favorite(game.favorite);
    ui.set_confirm_stop(live.is_some() && confirming);
    apply_play_accent(ui, accent);
    ui.set_current_session(format_session(session_seconds, live.is_some()).into());
    ui.set_current_total(format_total(total).into());
    ui.set_current_last_played(
        format_last_played(&game.last_played, now_unix(), state.lang).into(),
    );
    ui.set_current_release_year(game.release_year.clone().into());
    ui.set_current_genres(string_model(genres));
    Some(game)
}

pub(crate) fn sync_selection(ui: &MainWindow, state: &Arc<Mutex<AppState>>, coalesce: bool) {
    let (selected_game, neighbors, loader) = {
        let app = state.lock().expect("library");
        let current = sync_detail_meta(ui, &app);
        let mut near = Vec::new();
        for idx in [app.selected.checked_add(1), app.selected.checked_sub(1)]
            .into_iter()
            .flatten()
        {
            if let Some(nid) = app.visible_ids.get(idx) {
                if let Some(ng) = app.library.games.iter().find(|g| &g.id == nid) {
                    let nfp = fingerprint_of(ng);
                    if !nfp.is_empty() && !near.contains(&nfp) {
                        near.push(nfp);
                    }
                }
            }
        }
        (current, near, app.loader.clone())
    };

    let Some(game) = selected_game else {
        loader.set_tasks(None, Vec::new());
        clear_shots(ui);
        ui.set_current_logo_pending(false);
        ui.set_current_has_logo(false);
        set_hero_smooth(
            ui,
            "",
            slint::Image::default(),
            slint::Image::default(),
            false,
        );
        return;
    };

    let fp = fingerprint_of(&game);
    let bucket = loader.bucket();
    let prefetch: Vec<AssetFingerprint> = neighbors
        .into_iter()
        .filter(|nfp| !detail_lru_contains(nfp, bucket))
        .collect();

    if fp.is_empty() {
        loader.set_tasks(None, prefetch);
        clear_shots(ui);
        ui.set_current_logo_pending(false);
        ui.set_current_has_logo(false);
        set_hero_smooth(
            ui,
            "",
            slint::Image::default(),
            slint::Image::default(),
            false,
        );
        return;
    }

    if let Some(cached) = detail_lru_get(&fp, bucket) {
        loader.set_tasks(None, prefetch);
        apply_cached_detail(ui, &cached);
        return;
    }

    let same_banner_on_stage = !fp.banner.is_empty()
        && SHOWN_HERO_KEY.with(|slot| slot.borrow().as_deref() == Some(fp.banner.as_str()));
    if !same_banner_on_stage {
        ui.set_current_logo_pending(!fp.logo.is_empty());
        ui.set_current_has_logo(false);
        if fp.shots.is_empty() {
            clear_shots(ui);
        }
    }
    loader.set_tasks(Some((fp, coalesce)), prefetch);
}

fn decode_detail_assets(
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
    let (logo_w, logo_h) = logo_bounds_for_scale(scale);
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

pub(crate) fn spawn_detail_loader(
    ui: slint::Weak<MainWindow>,
    state: Arc<Mutex<AppState>>,
    loader: Arc<DetailLoader>,
) {
    std::thread::spawn(move || loop {
        let task = {
            let mut q = loader.queue.lock().expect("detail queue");
            while q.primary.is_none() && q.prefetch.is_empty() {
                q = loader.cv.wait(q).expect("detail queue wait");
            }
            if let Some(primary) = q.primary.take() {
                Ok(primary)
            } else {
                Err(q.prefetch.remove(0))
            }
        };

        let viewport = loader.viewport();
        match task {
            Ok((gen_id, fp, coalesce)) => {
                if coalesce {
                    let q = loader.queue.lock().expect("detail queue");
                    let (q, _) = loader
                        .cv
                        .wait_timeout_while(q, Duration::from_millis(10), |q| {
                            q.primary.is_none()
                                && loader.generation.load(Ordering::SeqCst) == gen_id
                        })
                        .expect("coalesce wait");
                    if q.primary.is_some() || loader.generation.load(Ordering::SeqCst) != gen_id {
                        continue;
                    }
                }
                let Some(decoded) = decode_detail_assets(fp, viewport, || {
                    loader.generation.load(Ordering::SeqCst) != gen_id
                }) else {
                    continue;
                };
                if loader.generation.load(Ordering::SeqCst) != gen_id {
                    continue;
                }
                let ui_handle = ui.clone();
                let state_handle = state.clone();
                let loader_handle = loader.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let cached = build_cached_detail(decoded);
                    let id = cached.fp.id.clone();
                    detail_lru_put(cached.clone());
                    let Some(window) = ui_handle.upgrade() else {
                        return;
                    };
                    let still_selected = loader_handle.generation.load(Ordering::SeqCst) == gen_id
                        || selected_id(&state_handle.lock().expect("library")).as_deref()
                            == Some(id.as_str());
                    if still_selected {
                        apply_cached_detail(&window, &cached);
                    }
                });
            }
            Err(prefetch_fp) => {
                let Some(decoded) = decode_detail_assets(prefetch_fp, viewport, || {
                    loader.queue.lock().expect("detail queue").primary.is_some()
                }) else {
                    continue;
                };
                let ui_handle = ui.clone();
                let state_handle = state.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let cached = build_cached_detail(decoded);
                    let fp = cached.fp.clone();
                    detail_lru_put(cached.clone());
                    if let Some(window) = ui_handle.upgrade() {
                        let current_matches = {
                            let app = state_handle.lock().expect("library");
                            selected_id(&app)
                                .and_then(|id| app.library.games.iter().find(|g| g.id == id))
                                .map(|g| fingerprint_of(g) == fp)
                                .unwrap_or(false)
                        };
                        if current_matches {
                            apply_cached_detail(&window, &cached);
                        }
                    }
                });
            }
        }
    });
}

fn build_cached_detail(decoded: DecodedDetail) -> CachedDetail {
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

fn publish_shots(ui: &MainWindow, shots: Vec<slint::Image>, videos: Vec<bool>) {
    ui.set_current_shots(ModelRc::new(VecModel::from(shots)));
    ui.set_shot_is_video(ModelRc::new(VecModel::from(videos)));
}

fn clear_shots(ui: &MainWindow) {
    publish_shots(ui, Vec::new(), Vec::new());
}

pub(crate) fn clear_shown_hero() {
    SHOWN_HERO_KEY.with(|slot| *slot.borrow_mut() = None);
}

pub(crate) fn remember_cover(path: String, image: slint::Image, accent: Option<IconAccent>) {
    COVER_CACHE.with(|cache| {
        cache.borrow_mut().insert(path, (image, true, accent));
    });
}

pub(crate) fn start_clock(
    ui: slint::Weak<MainWindow>,
    state: Arc<Mutex<AppState>>,
) -> slint::Timer {
    let timer_state = state;
    let timer_ui = ui;
    let timer = slint::Timer::default();
    let mut steam_playtime = arcana::steam_library::PlaytimeWatch::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(1),
        move || {
            if let Some(ui) = timer_ui.upgrade() {
                let mut state = timer_state.lock().expect("library");
                if steam_playtime.sync(&mut state.library) {
                    let _ = save_library(&state.library_path, &state.library);
                    sync_detail_meta(&ui, &state);
                }
                sync_tick(&ui, &mut state);
            }
        },
    );
    timer
}

fn remember_preview_quality(state: &Arc<Mutex<AppState>>, quality: i32) {
    let mut app = state.lock().expect("library");
    if app.settings.preview_quality == quality {
        return;
    }
    app.settings.preview_quality = quality;
    let _ = save_settings(&app.settings_path, &app.settings);
}

fn clear_preview_quality(ui: &MainWindow) {
    ui.set_preview_quality_open(false);
    ui.set_preview_qualities(string_model(&[]));
    ui.set_preview_quality_label("".into());
}

fn remember_preview_sound(state: &Arc<Mutex<AppState>>, volume: f32, muted: bool) {
    let mut app = state.lock().expect("library");
    if (app.settings.preview_volume - volume).abs() < 0.001 && app.settings.preview_muted == muted {
        return;
    }
    app.settings.preview_volume = volume;
    app.settings.preview_muted = muted;
    let _ = save_settings(&app.settings_path, &app.settings);
}

fn preview_player() -> &'static PreviewPlayer {
    use std::sync::OnceLock;
    static PLAYER: OnceLock<PreviewPlayer> = OnceLock::new();
    PLAYER.get_or_init(PreviewPlayer::new)
}

pub(crate) fn attach(ui: &MainWindow, state: &Arc<Mutex<AppState>>, loader: Arc<DetailLoader>) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_open_shot(move |index| {
        let slot = {
            let app = ui_state.lock().expect("library");
            let Some(id) = selected_id(&app) else {
                return;
            };
            app.library
                .games
                .iter()
                .find(|game| game.id == id)
                .map(shot_row)
                .and_then(|row| row.get(index.max(0) as usize).cloned())
        };
        let Some((path, is_video)) = slot else {
            return;
        };
        let (vw, vh) = ui_weak
            .upgrade()
            .map(|ui| {
                let (bw, bh, _) = window_viewport_bucket(&ui);
                (bw, bh)
            })
            .unwrap_or((1920, 1080));
        let preview = load_hero_rgb_for_viewport(&path, vw, vh)
            .map(raw_to_slint_image)
            .or_else(|| {
                let (img, ok) = load_image(&path);
                ok.then_some(img)
            });
        let Some(image) = preview else {
            return;
        };
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        preview_player().stop();
        ui.set_preview_video(false);
        clear_preview_quality(&ui);
        ui.set_preview_shot(image.clone());
        ui.set_mode(MODE_SHOTS);
        if !is_video {
            return;
        }
        let Some(url) = ({
            let app = ui_state.lock().expect("library");
            selected_id(&app).and_then(|id| {
                app.library
                    .games
                    .iter()
                    .find(|game| game.id == id)
                    .and_then(|game| {
                        game.trailers
                            .iter()
                            .find(|trailer| trailer.poster == path)
                            .map(|trailer| trailer.url.clone())
                    })
            })
        }) else {
            return;
        };
        ui.set_preview_paused(false);
        ui.set_preview_ended(false);
        ui.set_preview_buffering(true);
        ui.set_preview_buffer_label("0%".into());
        ui.set_preview_has_duration(false);
        ui.set_preview_progress(0.0);
        ui.set_preview_time("0:00 / 0:00".into());
        ui.set_preview_video(true);
        if !preview_player().start(
            ui.as_weak(),
            &url,
            std::path::Path::new(&path),
            ui.get_preview_volume() as f64,
            ui.get_preview_muted(),
            ui.get_preview_quality_choice(),
        ) {
            ui.set_preview_video(false);
        } else if let Some((labels, current)) = preview_player().quality_menu() {
            ui.set_preview_qualities(string_model(&labels));
            ui.set_preview_quality_label(current.into());
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_stop_preview(move || {
        preview_player().stop();
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_preview_video(false);
            clear_preview_quality(&ui);
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_toggle_preview_pause(move || {
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        let ended = ui.get_preview_ended();
        if let Some(paused) = preview_player().toggle_pause() {
            ui.set_preview_paused(paused);
            if ended {
                ui.set_preview_ended(false);
                ui.set_preview_progress(0.0);
            }
        }
    });
    let ui_weak = ui.as_weak();
    let sound_state = state.clone();
    ui.on_toggle_preview_mute(move || {
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        let muted = !ui.get_preview_muted();
        if !muted && ui.get_preview_volume() <= 0.02 {
            ui.set_preview_volume(1.0);
            preview_player().set_volume(1.0);
        }
        ui.set_preview_muted(muted);
        preview_player().set_muted(muted);
        remember_preview_sound(&sound_state, ui.get_preview_volume(), muted);
    });
    let ui_weak = ui.as_weak();
    let sound_state = state.clone();
    ui.on_set_preview_volume(move |volume| {
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        let volume = volume.clamp(0.0, 1.0);
        let muted = volume <= 0.02;
        ui.set_preview_volume(if muted { 0.0 } else { volume });
        ui.set_preview_muted(muted);
        preview_player().set_volume(if muted { 0.0 } else { volume as f64 });
        preview_player().set_muted(muted);
        remember_preview_sound(
            &sound_state,
            ui.get_preview_volume(),
            ui.get_preview_muted(),
        );
    });
    let ui_weak = ui.as_weak();
    ui.on_seek_preview(move |fraction| {
        let fraction = fraction.clamp(0.0, 1.0);
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_preview_progress(fraction);
            ui.set_preview_ended(false);
        }
        preview_player().seek(fraction as f64);
    });
    ui.on_finish_preview_scrub(move || {
        preview_player().finish_scrub();
    });
    let ui_weak = ui.as_weak();
    let quality_state = state.clone();
    ui.on_set_preview_quality(move |label| {
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        let label = label.to_string();
        let Some(shown) = preview_player().select_quality(&label) else {
            return;
        };
        ui.set_preview_quality_label(shown.into());
        let choice = if label == "Auto" {
            0
        } else {
            label.parse().unwrap_or(-1)
        };
        ui.set_preview_quality_choice(choice);
        remember_preview_quality(&quality_state, choice);
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    let resize_loader = loader;
    ui.on_viewport_resized(move || {
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        let (bw, bh, pct) = window_viewport_bucket(&ui);
        let (bucket_changed, scale_changed) = resize_loader.set_viewport(bw, bh, pct);
        if !bucket_changed && !scale_changed {
            return;
        }
        DETAIL_LRU.with(|lru| {
            lru.borrow_mut().retain(|item| item.bucket == (bw, bh));
        });
        if scale_changed {
            COVER_CACHE.with(|cache| cache.borrow_mut().clear());
            if !matches!(ui.get_mode(), MODE_ADD | MODE_VISUALS) {
                publish(&ui, &ui_state);
                return;
            }
        }
        if !matches!(ui.get_mode(), MODE_ADD | MODE_VISUALS) {
            sync_selection(&ui, &ui_state, true);
        }
    });
}
