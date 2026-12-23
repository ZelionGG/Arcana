use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use arcana::model::{format_last_played, format_session, format_total, shot_row, Game};
use arcana::paths;
use arcana::wallpaper::{
    extract_icon_accent, load_cover_thumb_rgba_scaled, load_hero_rgb_for_viewport, IconAccent,
};

use crate::app_state::*;
use crate::preview::PreviewPlayer;
use crate::shelf::{publish, refresh_card_running};
use crate::stage_cache::{
    build_cached_detail, cached_cover_with_accent, clear_covers, decode_detail_progressively,
    detail_lru_contains, detail_lru_get, detail_lru_put, fingerprint_of, forget_details_for,
    keep_detail_bucket, load_image,
};
use crate::{AppMode, LaunchBridge, MainWindow, NoticeKind};

pub(crate) use crate::stage_cache::{
    cached_cover, hidden_prefetch_fingerprints, invalidate_game_caches, missing_hidden_covers,
    preload_covers, raw_to_slint_image, remember_cover, warm_covers,
};

pub(crate) fn clear_shown_hero() {
    with_ui_caches(|c| c.shown_hero_key = None);
}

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
    let (bw, bh, pct) = quantize_viewport(sz.width, sz.height, ui.window().scale_factor());
    if ui.get_compact_art() {
        (GAME_VIEWPORT.0, GAME_VIEWPORT.1, pct)
    } else {
        (bw, bh, pct)
    }
}

pub(crate) fn spawn_wallpapers(ui: slint::Weak<MainWindow>, state: AppState) {
    let (pending, lang, settings, scale) = {
        let app = state.shared();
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
    let shared = state.shared.clone();
    let artwork = paths::artwork_dir();
    let steam_cache = paths::steam_library_cache_dir();
    let target_edge = cover_edge_for_scale(scale);
    let Ok(access) = arcana::backup::artwork_job() else {
        return;
    };
    std::thread::spawn(move || {
        let access = std::sync::Arc::new(access);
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
            let (did_change, was_loading, saved_ok) = {
                let mut app = shared.lock().expect("shared state");
                if had_art_req {
                    app.attempted_auto.insert((
                        id.clone(),
                        key_sig.clone(),
                        settings.steamgriddb_nsfw,
                    ));
                }
                let was_loading = app.loading_art.remove(&id);
                let changed = arcana::wallpaper::remember_metadata(&mut app.library, &id, fetched);
                let saved_ok = if changed {
                    app.save_library().is_ok()
                } else {
                    true
                };
                (changed, was_loading, saved_ok)
            };
            if !did_change && !was_loading {
                continue;
            }
            let shared_cb = shared.clone();
            let ui = ui.clone();
            let callback_access = access.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let _access = callback_access;
                let Some(window) = ui.upgrade() else {
                    return;
                };
                if !saved_ok {
                    set_notice(&window, NoticeKind::Save, None);
                    return;
                }
                if did_change {
                    forget_details_for(&id);
                }
                let previewing = matches!(window.get_mode(), AppMode::Add | AppMode::Visuals);
                if let Some((tile_path, send_buf, acc)) = decoded_tile {
                    remember_cover(tile_path, send_buf.into_image(), acc);
                }
                with_app_state(&shared_cb, |state| {
                    if !previewing && (did_change || was_loading) {
                        refresh_card_running(&window, state, &id);
                    }
                    let is_sel = stage_id(&window, &state.ui()).as_deref() == Some(id.as_str());
                    if did_change && is_sel && !previewing {
                        invalidate_game_caches(&id, &[]);
                        sync_selection(&window, state, false);
                    }
                });
            });
        }
    });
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

pub(crate) fn set_hero_smooth(
    ui: &MainWindow,
    key: &str,
    hero: slint::Image,
    blurred_hero: slint::Image,
    has_hero: bool,
) {
    let effective_key = if has_hero { key } else { "" };
    let first_time = with_ui_caches(|c| match c.shown_hero_key.as_deref() {
        None => {
            c.shown_hero_key = Some(effective_key.to_string());
            Some(true)
        }
        Some(old) if old == effective_key => None,
        Some(_) => {
            c.shown_hero_key = Some(effective_key.to_string());
            Some(false)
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
    publish_shots(ui, detail.shots.clone(), detail.shot_videos.clone());
    apply_art(ui, detail);
}

fn apply_art(ui: &MainWindow, detail: &CachedDetail) {
    ui.set_current_logo_pending(false);
    ui.set_current_logo(detail.logo.clone());
    ui.set_current_has_logo(detail.has_logo);
    set_hero_smooth(
        ui,
        &detail.fp.banner,
        detail.hero.clone(),
        detail.blurred_hero.clone(),
        detail.has_hero,
    );
}

fn stage_id(ui: &MainWindow, state: &UiState) -> Option<String> {
    if ui.get_mode() == AppMode::Launching {
        let launch = ui.global::<LaunchBridge>();
        let id = launch.get_launching_id();
        if launch.get_launch_art_ready() && !id.is_empty() {
            return Some(id.to_string());
        }
    }
    selected_id(state)
}

fn sync_tick(ui: &MainWindow, state: &AppState) {
    let clock = local_clock();
    if ui.get_current_clock().as_str() != clock {
        ui.set_current_clock(clock.into());
    }
    let id = {
        let mut ui_st = state.ui_mut();
        if let Some((_, armed_at)) = &ui_st.confirm_stop_for {
            if armed_at.elapsed() >= STOP_CONFIRM_WINDOW {
                ui_st.confirm_stop_for = None;
                ui.set_confirm_stop(false);
            }
        }
        let Some(id) = stage_id(ui, &ui_st) else {
            return;
        };
        id
    };
    let shared = state.shared();
    let Some(session) = shared.live.get(&id) else {
        return;
    };
    let Some(game) = shared.library.games.iter().find(|game| game.id == id) else {
        return;
    };
    let live_secs = session.started.elapsed().as_secs();
    ui.set_current_session(format_session(live_secs, true).into());
    ui.set_current_total(format_total(game.playtime_seconds + live_secs).into());
}

struct HeroMeta {
    locked: bool,
    running: bool,
    favorite: bool,
    confirming: bool,
    session_seconds: u64,
    total: u64,
}

fn hero_meta(game: &Game, live_elapsed: Option<u64>, confirming: bool) -> HeroMeta {
    HeroMeta {
        locked: game.is_locked(),
        running: live_elapsed.is_some(),
        favorite: game.favorite,
        confirming: live_elapsed.is_some() && confirming,
        session_seconds: live_elapsed.unwrap_or(game.last_session_seconds),
        total: game.playtime_seconds + live_elapsed.unwrap_or(0),
    }
}

pub(crate) fn sync_detail_meta(ui: &MainWindow, state: &AppState) -> Option<Game> {
    let (id, confirming_for) = {
        let ui_st = state.ui();
        let Some(id) = stage_id(ui, &ui_st) else {
            ui.set_current_title(SharedString::new());
            ui.set_current_locked(false);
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
        (id, ui_st.confirm_stop_for.clone())
    };
    let (game, live, lang) = {
        let shared = state.shared();
        let game = shared
            .library
            .games
            .iter()
            .find(|game| game.id == id)?
            .clone();
        let live = shared
            .live
            .get(&game.id)
            .map(|session| session.started.elapsed().as_secs());
        (game, live, shared.lang)
    };
    let confirming = confirming_for
        .as_ref()
        .map(|(cid, at)| cid == &game.id && at.elapsed() < STOP_CONFIRM_WINDOW)
        .unwrap_or(false);
    let meta = hero_meta(&game, live, confirming);
    let genres = if !game.genres.is_empty() {
        &game.genres
    } else {
        &game.categories
    };
    let scale = ui.window().scale_factor();
    let (_, _, accent) = cached_cover_with_accent(&game.cover, scale);
    ui.set_current_title(game.title.clone().into());
    ui.set_current_locked(meta.locked);
    ui.set_current_running(meta.running);
    ui.set_current_favorite(meta.favorite);
    ui.set_confirm_stop(meta.confirming);
    apply_play_accent(ui, accent);
    ui.set_current_session(format_session(meta.session_seconds, meta.running).into());
    ui.set_current_total(format_total(meta.total).into());
    ui.set_current_last_played(format_last_played(&game.last_played, now_unix(), lang).into());
    ui.set_current_release_year(game.release_year.clone().into());
    ui.set_current_genres(string_model(genres));
    Some(game)
}

pub(crate) fn prefetch_launch_art(loader: &DetailLoader, game: &Game) -> bool {
    let fp = fingerprint_of(game);
    if fp.is_empty() || detail_lru_contains(&fp, loader.bucket()) {
        return false;
    }
    loader.prioritize_prefetch(fp);
    true
}

pub(crate) fn sync_session_art(ui: &MainWindow, state: &AppState) {
    let (running, loader) = {
        let app = state.shared();
        (!app.live.is_empty(), app.loader.clone())
    };
    let compact = with_ui_caches(|c| {
        if running {
            c.art_budget.game_started();
        }
        running || c.art_budget.compact
    });
    if compact == ui.get_compact_art() {
        return;
    }
    ui.set_compact_art(compact);
    let (bw, bh, pct) = window_viewport_bucket(ui);
    loader.set_viewport(bw, bh, pct);
    loader.set_tasks(None, Vec::new());
    keep_detail_bucket((bw, bh));
    ui.invoke_release_previous_art(Default::default());
    if !matches!(ui.get_mode(), AppMode::Add | AppMode::Visuals) {
        sync_selection(ui, state, false);
    }
}

fn banner_order(
    selected: usize,
    first: usize,
    count: usize,
    len: usize,
    backwards: bool,
) -> Vec<usize> {
    let mut rows: Vec<_> = (first..first.saturating_add(count).min(len))
        .filter(|&i| i != selected)
        .collect();
    if backwards && first < selected {
        rows.reverse();
    }
    let next = if backwards {
        selected.checked_sub(1)
    } else {
        selected.checked_add(1)
    };
    if let Some(next) = next.filter(|&i| i < len && first.abs_diff(selected) <= 1) {
        rows.retain(|&i| i != next);
        rows.insert(0, next);
    }
    rows
}

pub(crate) fn warm_visible_banners(ui: &MainWindow, state: &AppState) {
    let row = state.ui();
    let shared = state.shared();
    let mut paths = Vec::new();
    if !ui.get_compact_art() && !row.visible_ids.is_empty() {
        let stride = ui.get_stride().max(1.0);
        let width = ui.window().size().width as f32 / ui.window().scale_factor();
        let scroll = ui.get_clamped_scroll();
        let first = (row.selected as f32 - scroll / stride).floor() as usize;
        let backwards = with_ui_caches(|c| c.browsing_backwards);
        let count = ((width / stride).ceil() as usize + 1).min(24);
        for i in banner_order(row.selected, first, count, row.visible_ids.len(), backwards) {
            if let Some(game) = shared
                .library
                .games
                .iter()
                .find(|g| g.id == row.visible_ids[i])
            {
                if !game.banner.is_empty() && !paths.contains(&game.banner) {
                    paths.push(game.banner.clone());
                }
            }
        }
    }
    let loader = &shared.loader;
    paths.truncate(crate::banner_cache::warm_limit(loader.bucket()));
    loader.queue.lock().expect("detail queue").banners = paths;
    loader.cv.notify_all();
}

pub(crate) fn sync_selection(ui: &MainWindow, state: &AppState, coalesce: bool) {
    warm_visible_banners(ui, state);
    let launch = ui.global::<LaunchBridge>();
    if ui.get_mode() == AppMode::Launching && launch.get_waiting_for_art() {
        let id = launch.get_launching_id();
        let shared = state.shared();
        if let Some(game) = shared.library.games.iter().find(|g| g.id == id.as_str()) {
            if prefetch_launch_art(&shared.loader, game) {
                ui.set_current_has_logo(false);
                return;
            }
        }
        launch.set_launch_art_ready(true);
    }
    let current = sync_detail_meta(ui, state);
    let (neighbors, loader) = {
        let ui_st = state.ui();
        let shared = state.shared();
        let mut near = Vec::new();
        let mut adjacent = [ui_st.selected.checked_add(1), ui_st.selected.checked_sub(1)];
        if with_ui_caches(|c| c.browsing_backwards) {
            adjacent.reverse();
        }
        for idx in adjacent.into_iter().flatten() {
            if let Some(nid) = ui_st.visible_ids.get(idx) {
                if let Some(ng) = shared.library.games.iter().find(|g| &g.id == nid) {
                    let nfp = fingerprint_of(ng);
                    if !nfp.is_empty() && !near.contains(&nfp) {
                        near.push(nfp);
                    }
                }
            }
        }
        (near, shared.loader.clone())
    };

    let Some(game) = current else {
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
        .filter(|nfp| !ui.get_compact_art() && !detail_lru_contains(nfp, bucket))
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
        && with_ui_caches(|c| c.shown_hero_key.as_deref() == Some(fp.banner.as_str()));
    if !same_banner_on_stage {
        ui.set_current_logo_pending(!fp.logo.is_empty());
        ui.set_current_has_logo(false);
    }
    // Hide stale thumbnails without moving the controls ahead of the artwork.
    ui.invoke_hold_controls_for_art();
    ui.set_current_shots(ModelRc::default());
    ui.set_shot_is_video(ModelRc::default());
    loader.set_tasks(Some((fp, coalesce)), prefetch);
}

fn post_art(
    ui: &slint::Weak<MainWindow>,
    loader: &Arc<DetailLoader>,
    gen_id: u64,
    art: DecodedDetail,
) {
    let loader = loader.clone();
    let _ = ui.upgrade_in_event_loop(move |window| {
        if loader.generation.load(Ordering::SeqCst) == gen_id
            && !window.global::<LaunchBridge>().get_waiting_for_art()
        {
            window.set_shots_pending(true);
            apply_art(&window, &build_cached_detail(art));
        }
    });
}

pub(crate) fn spawn_detail_loader(
    ui: slint::Weak<MainWindow>,
    shared: Arc<Mutex<SharedState>>,
    loader: Arc<DetailLoader>,
) {
    // Warm only the disk cache here. A slow screenshot row must not delay the
    // other visible banners or occupy more slots in the decoded detail LRU.
    let warm = loader.clone();
    std::thread::spawn(move || loop {
        let (path, (width, height)) = {
            let mut queue = warm.queue.lock().expect("detail queue");
            while queue.banners.is_empty() {
                queue = warm.cv.wait(queue).expect("banner queue wait");
            }
            (queue.banners.remove(0), warm.bucket())
        };
        if (width, height) != GAME_VIEWPORT {
            crate::banner_cache::warm(&path, width, height);
        }
    });
    std::thread::spawn(move || loop {
        let task = {
            let mut q = loader.queue.lock().expect("detail queue");
            while q.primary.is_none() && q.prefetch.is_empty() {
                q = loader.cv.wait(q).expect("detail queue wait");
            }
            if let Some(primary) = q.primary.take() {
                Ok(primary)
            } else {
                Err((
                    loader.generation.load(Ordering::SeqCst),
                    q.prefetch.remove(0),
                ))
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
                let Some(decoded) = decode_detail_progressively(
                    fp,
                    viewport,
                    || loader.generation.load(Ordering::SeqCst) != gen_id,
                    |art| {
                        post_art(&ui, &loader, gen_id, art.clone());
                    },
                ) else {
                    continue;
                };
                if loader.generation.load(Ordering::SeqCst) != gen_id {
                    continue;
                }
                let ui_handle = ui.clone();
                let loader_handle = loader.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if loader_handle.generation.load(Ordering::SeqCst) != gen_id {
                        return;
                    }
                    let cached = build_cached_detail(decoded);
                    detail_lru_put(cached.clone());
                    if let Some(window) = ui_handle.upgrade() {
                        let launch = window.global::<LaunchBridge>();
                        if launch.get_waiting_for_art() {
                            launch.invoke_sync_launch_art();
                        } else {
                            apply_cached_detail(&window, &cached);
                        }
                    }
                });
            }
            Err((initial, prefetch_fp)) => {
                let promoted = std::cell::Cell::new(None);
                let ready = std::cell::RefCell::new(None);
                let stale = || {
                    if loader.generation.load(Ordering::SeqCst) == initial {
                        return false;
                    }
                    if promoted.get().is_none() {
                        promoted.set(loader.promote(&prefetch_fp, viewport, initial));
                    }
                    let Some(id) = promoted.get() else {
                        return true;
                    };
                    if loader.generation.load(Ordering::SeqCst) != id {
                        return true;
                    }
                    if let Some(art) = ready.take() {
                        post_art(&ui, &loader, id, art);
                    }
                    false
                };
                let Some(decoded) =
                    decode_detail_progressively(prefetch_fp.clone(), viewport, stale, |art| {
                        ready.replace(Some(art.clone()));
                    })
                else {
                    continue;
                };
                if stale() {
                    continue;
                }
                let gen_id = promoted.get().unwrap_or(initial);
                {
                    // Play can request the same image while the menu prefetch is decoding.
                    let mut q = loader.queue.lock().expect("detail queue");
                    if loader.generation.load(Ordering::SeqCst) != gen_id {
                        continue;
                    }
                    q.prefetch.retain(|fp| fp != &decoded.fp);
                }
                let ui_handle = ui.clone();
                let shared_handle = shared.clone();
                let loader_handle = loader.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if loader_handle.generation.load(Ordering::SeqCst) != gen_id {
                        return;
                    }
                    let cached = build_cached_detail(decoded);
                    let fp = cached.fp.clone();
                    detail_lru_put(cached.clone());
                    if let Some(window) = ui_handle.upgrade() {
                        let launch = window.global::<LaunchBridge>();
                        if launch.get_waiting_for_art() {
                            if launch.get_launching_id().as_str() == fp.id {
                                launch.invoke_sync_launch_art();
                            }
                            return;
                        }
                        with_app_state(&shared_handle, |state| {
                            let current_matches = stage_id(&window, &state.ui())
                                .and_then(|id| {
                                    state
                                        .shared()
                                        .library
                                        .games
                                        .iter()
                                        .find(|g| g.id == id)
                                        .map(fingerprint_of)
                                })
                                .map(|cur| cur == fp)
                                .unwrap_or(false);
                            if current_matches {
                                apply_cached_detail(&window, &cached);
                            }
                        });
                    }
                });
            }
        }
    });
}

fn publish_shots(ui: &MainWindow, shots: Vec<slint::Image>, videos: Vec<bool>) {
    ui.set_shots_pending(false);
    ui.set_current_shots(ModelRc::new(VecModel::from(shots)));
    ui.set_shot_is_video(ModelRc::new(VecModel::from(videos)));
}

fn clear_shots(ui: &MainWindow) {
    publish_shots(ui, Vec::new(), Vec::new());
}

pub(crate) fn start_clock(
    ui: slint::Weak<MainWindow>,
    state: AppState,
    instance: std::fs::File,
) -> slint::Timer {
    let timer_state = state;
    let timer_ui = ui;
    let timer = slint::Timer::default();
    let mut last_generation = None;
    let mut steam_playtime = arcana::steam_library::PlaytimeWatch::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(1),
        move || {
            if let Some(ui) = timer_ui.upgrade() {
                if instance.metadata().is_ok_and(|m| m.len() != 0) && instance.set_len(0).is_ok() {
                    use slint::winit_030::WinitWindowAccessor;
                    crate::play::reveal_window(&ui, &timer_state);
                    ui.window().with_winit_window(|window| {
                        window.set_minimized(false);
                        window.focus_window();
                    });
                }
                // Steam sync can write library.json. Keep the clock and PIN timeout live.
                let synced = !crate::archive_panel::busy(&ui) && {
                    let mut shared = timer_state.shared();
                    let changed = steam_playtime.sync(&mut shared.library);
                    if changed {
                        save_library_noticing(&ui, &mut shared);
                    }
                    changed
                };
                if synced {
                    sync_detail_meta(&ui, &timer_state);
                }
                sync_tick(&ui, &timer_state);
                let generation = timer_state
                    .shared()
                    .loader
                    .generation
                    .load(Ordering::SeqCst);
                let browsing =
                    ui.get_mode() == AppMode::Shelf && last_generation != Some(generation);
                if timer_state.shared().live.is_empty()
                    && with_ui_caches(|c| c.art_budget.tick(browsing))
                {
                    sync_session_art(&ui, &timer_state);
                }
                if last_generation.replace(generation) == Some(generation)
                    && ui.get_mode() == AppMode::Shelf
                    && ui.get_hero_fade() >= 1.0
                {
                    ui.invoke_release_previous_art(Default::default());
                    // Normal browsing is bounded by the byte budget. During play
                    // release everything except the selected game's details.
                    if ui.get_compact_art() {
                        let id = selected_id(&timer_state.ui());
                        with_ui_caches(|c| {
                            c.detail_lru.retain(|item| Some(&item.fp.id) == id.as_ref())
                        });
                    }
                }
                crate::hidden_lock::tick_relock(&ui, &timer_state);
            }
        },
    );
    timer
}

fn remember_preview_quality(ui: &MainWindow, state: &AppState, quality: i32) {
    let mut app = state.shared();
    if app.settings.preview_quality == quality {
        return;
    }
    app.settings.preview_quality = quality;
    save_settings_noticing(ui, &app.settings_path, &app.settings);
}

fn clear_preview_quality(ui: &MainWindow) {
    ui.set_preview_quality_open(false);
    ui.set_preview_qualities(string_model(&[]));
    ui.set_preview_quality_label("".into());
}

fn remember_preview_sound(ui: &MainWindow, state: &AppState, volume: f32, muted: bool) {
    let mut app = state.shared();
    if (app.settings.preview_volume - volume).abs() < 0.001 && app.settings.preview_muted == muted {
        return;
    }
    app.settings.preview_volume = volume;
    app.settings.preview_muted = muted;
    save_settings_noticing(ui, &app.settings_path, &app.settings);
}

fn preview_player() -> &'static PreviewPlayer {
    use std::sync::OnceLock;
    static PLAYER: OnceLock<PreviewPlayer> = OnceLock::new();
    PLAYER.get_or_init(PreviewPlayer::new)
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState, loader: Arc<DetailLoader>) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_open_shot(move |index| {
        let Some(id) = selected_id(&ui_state.ui()) else {
            return;
        };
        let slot = {
            let app = ui_state.shared();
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
        ui.set_mode(AppMode::Shots);
        if !is_video {
            return;
        }
        let Some(url) = ({
            let id = selected_id(&ui_state.ui());
            let app = ui_state.shared();
            id.and_then(|id| {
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
        remember_preview_sound(&ui, &sound_state, ui.get_preview_volume(), muted);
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
            &ui,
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
        remember_preview_quality(&ui, &quality_state, choice);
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
        keep_detail_bucket((bw, bh));
        if scale_changed {
            clear_covers();
            if !matches!(ui.get_mode(), AppMode::Add | AppMode::Visuals) {
                publish(&ui, &ui_state);
                return;
            }
        }
        if !matches!(ui.get_mode(), AppMode::Add | AppMode::Visuals) {
            sync_selection(&ui, &ui_state, true);
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn warm_nearest_in_direction_and_respect_scrolled_range() {
        assert_eq!(super::banner_order(3, 3, 4, 8, true), vec![2, 4, 5, 6]);
        assert_eq!(super::banner_order(3, 3, 4, 6, false), vec![4, 5]);
        assert_eq!(super::banner_order(0, 4, 3, 9, false), vec![4, 5, 6]);
    }

    use super::hero_meta;
    use arcana::model::GameKind;

    fn game(kind: GameKind) -> arcana::model::Game {
        let mut game = arcana::import::new_linux_game(
            "Amber",
            std::path::Path::new("/bin/true"),
            "disable-runtime",
            "",
            &std::collections::HashSet::new(),
        );
        game.kind = kind;
        game.favorite = true;
        game.playtime_seconds = 100;
        game.last_session_seconds = 4;
        game
    }

    #[test]
    fn hero_meta_uses_the_live_clock_without_a_window() {
        let native = game(GameKind::Native);
        let idle = hero_meta(&native, None, true);
        assert!(!idle.running);
        assert!(!idle.confirming);
        assert!(idle.favorite);
        assert_eq!(idle.session_seconds, 4);
        assert_eq!(idle.total, 100);

        let live = hero_meta(&native, Some(9), true);
        assert!(live.running && live.confirming);
        assert_eq!(live.session_seconds, 9);
        assert_eq!(live.total, 109);

        let steam = game(GameKind::Steam);
        let steam_meta = hero_meta(&steam, Some(3), false);
        assert!(!steam_meta.confirming);
        assert_eq!(steam_meta.total, 103);
    }
}
