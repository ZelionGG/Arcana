use std::sync::atomic::Ordering;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use arcana::model::ArtMode;
use arcana::paths;
use arcana::wallpaper::{
    blur_hero_rgb, candidate_from_local_file, discover_art_catalog, extract_icon_accent,
    load_candidate_thumb, load_cover_thumb_rgba_scaled, prepare_candidate_art,
    scale_hero_raw_for_viewport, scale_logo_raw, square_cover_thumb, ArtCandidate, ArtSlot,
    ArtSource, PreparedArt,
};

use crate::app_state::*;
pub(crate) use crate::art_session::commit_slot_decisions;
use crate::art_session::{
    apply_saved_path, art_tab_from_index, art_tab_index, choice_mode_code, filtered_thumbs_for,
    slot_from_tab, visuals_session_for_game,
};
use crate::shelf::{publish, update_card_row};
use crate::stage::{
    apply_play_accent, cover_edge_for_scale, invalidate_game_caches, logo_bounds_for_scale,
    raw_to_slint_image, set_hero_smooth, spawn_wallpapers,
};
use crate::{
    AppMode, ArtBridge, ArtChoiceMode, ArtItem, ArtTab, GameCard, MainWindow, NoticeKind,
    StoreBadge,
};

pub(crate) fn purge_visuals_ram(ui: &MainWindow, state: &AppState) {
    state.shared().vis_async.cancel_all();
    state.ui_mut().visuals = None;
    with_ui_caches(|c| {
        c.visuals_thumbs = [Vec::new(), Vec::new(), Vec::new()];
    });
    let art = ui.global::<ArtBridge>();
    art.set_items(ModelRc::new(VecModel::from(Vec::<ArtItem>::new())));
    art.set_customized(false);
    art.set_loading(false);
    art.set_picked_key(SharedString::new());
    ui.set_draft_card(GameCard {
        id: SharedString::new(),
        title: SharedString::new(),
        initial: SharedString::new(),
        initial_len: 1,
        cover: slint::Image::default(),
        has_cover: false,
        locked: false,
        running: false,
        favorite: false,
        loading: false,
        store_badge: StoreBadge::None,
    });
}

fn back_to_options(ui: &MainWindow, state: &AppState) {
    if ui.get_mode() != AppMode::Visuals {
        return;
    }
    purge_visuals_ram(ui, state);
    set_notice(ui, NoticeKind::None, None);
    crate::stage::clear_shown_hero();
    publish(ui, state);
    ui.set_mode(AppMode::Options);
}

pub(crate) fn close_active_panel(ui: &MainWindow, state: &AppState) {
    if ui.get_mode() == AppMode::Settings {
        let sb = ui.global::<crate::SettingsBridge>();
        if sb.get_archive_phase() != crate::ArchivePhase::Idle {
            sb.invoke_cancel_restore();
            return;
        }
        crate::settings::apply_saved_language(ui, state);
    }
    let mode = ui.get_mode();
    let had_visuals = matches!(mode, AppMode::Add | AppMode::Visuals);
    if had_visuals {
        purge_visuals_ram(ui, state);
    }
    ui.set_draft_stage(false);
    set_notice(ui, NoticeKind::None, None);
    ui.set_mode(AppMode::Shelf);
    crate::add_game::cancel_add(state);
    if had_visuals {
        crate::stage::clear_shown_hero();
        publish(ui, state);
    }
}

fn open_visuals_panel(ui: &MainWindow, state: &AppState) {
    purge_visuals_ram(ui, state);
    let Some(id) = crate::panels::action_id(ui, state) else {
        return;
    };
    let (has_key, game) = {
        let app = state.shared();
        let Some(game) = app.library.games.iter().find(|g| g.id == id).cloned() else {
            return;
        };
        let has_key = !app.settings.steamgriddb_api_key.trim().is_empty();
        (has_key, game)
    };
    state.ui_mut().visuals = Some(visuals_session_for_game(&game));

    ui.set_draft_stage(false);
    let art = ui.global::<ArtBridge>();
    art.set_has_sgdb_key(has_key);
    art.set_query(game.title.clone().into());
    art.set_tab(ArtTab::Tile);
    art.set_source_filter(0);
    set_notice(ui, NoticeKind::None, None);
    ui.set_mode(AppMode::Visuals);
    sync_art_gallery_ui(ui, state);
    start_art_search(ui, state, game.title);
}

fn sync_art_gallery_ui(ui: &MainWindow, state: &AppState) {
    let (tab, source_filter, mode_code, mut picked_key, customized) = {
        let ui_st = state.ui();
        let Some(ref session) = ui_st.visuals else {
            return;
        };
        let (mc, pk) = choice_mode_code(&session.decisions[session.tab]);
        (
            session.tab,
            session.source_filter,
            mc,
            pk,
            session.manual_locked.contains(&true),
        )
    };

    let filtered = filtered_thumbs_for(tab, source_filter);
    if picked_key.is_empty() && mode_code != ArtChoiceMode::None {
        if let Some(current) = filtered
            .iter()
            .find(|e| e.cand.source == ArtSource::Current)
        {
            picked_key = current.cand.key.clone();
        }
    }

    let items: Vec<ArtItem> = filtered
        .into_iter()
        .map(|entry| ArtItem {
            key: entry.cand.key.into(),
            badge: entry.cand.badge.into(),
            detail: entry.cand.detail.into(),
            source_code: entry.cand.source.filter_code(),
            thumb: entry.thumb,
            has_thumb: true,
        })
        .collect();

    let art = ui.global::<ArtBridge>();
    art.set_tab(art_tab_from_index(tab));
    art.set_source_filter(source_filter);
    art.set_customized(customized);
    art.set_choice_mode(mode_code);
    art.set_picked_key(picked_key.into());
    art.set_items(ModelRc::new(VecModel::from(items)));
}

fn handle_pick_art_tab(ui: &MainWindow, state: &AppState, tab: ArtTab) {
    let clamped = art_tab_index(tab);
    if let Some(ref mut session) = state.ui_mut().visuals {
        session.tab = clamped;
    }
    sync_art_gallery_ui(ui, state);
}

fn handle_pick_art_source(ui: &MainWindow, state: &AppState, src: i32) {
    let clamped = src.clamp(0, 3);
    if let Some(ref mut session) = state.ui_mut().visuals {
        session.source_filter = clamped;
    }
    sync_art_gallery_ui(ui, state);
}

fn apply_stage_preview_image(
    ui: &MainWindow,
    state: &AppState,
    slot: usize,
    key: &str,
    image: slint::Image,
) {
    let (is_add, target_id) = {
        let ui_st = state.ui();
        let Some(ref session) = ui_st.visuals else {
            return;
        };
        (session.is_add, session.target_game_id.clone())
    };

    match slot {
        0 => {
            if is_add {
                let mut card = ui.get_draft_card();
                card.cover = image;
                card.has_cover = true;
                ui.set_draft_card(card);
            } else if let Some(gid) = target_id {
                update_card_row(ui, state, &gid, |card| {
                    card.cover = image;
                    card.has_cover = true;
                    card.loading = false;
                });
            }
        }
        1 => {
            set_hero_smooth(ui, key, image.clone(), image, true);
        }
        2 => {
            ui.set_current_logo_pending(false);
            ui.set_current_logo(image);
            ui.set_current_has_logo(true);
        }
        _ => {}
    }
}

fn apply_stage_preview_clear(ui: &MainWindow, state: &AppState, slot: usize) {
    let (is_add, target_id) = {
        let ui_st = state.ui();
        let Some(ref session) = ui_st.visuals else {
            return;
        };
        (session.is_add, session.target_game_id.clone())
    };

    match slot {
        0 => {
            apply_play_accent(ui, None);
            if is_add {
                let mut card = ui.get_draft_card();
                card.cover = slint::Image::default();
                card.has_cover = false;
                ui.set_draft_card(card);
            } else if let Some(gid) = target_id {
                update_card_row(ui, state, &gid, |card| {
                    card.cover = slint::Image::default();
                    card.has_cover = false;
                    card.loading = false;
                });
            }
        }
        1 => {
            set_hero_smooth(
                ui,
                "",
                slint::Image::default(),
                slint::Image::default(),
                false,
            );
        }
        2 => {
            ui.set_current_logo_pending(false);
            ui.set_current_has_logo(false);
        }
        _ => {}
    }
}

fn trigger_hd_preview(
    ui_weak: slint::Weak<MainWindow>,
    state: AppState,
    slot: usize,
    cand: ArtCandidate,
) {
    let (vis_async, gen_id, viewport) = {
        let app = state.shared();
        let vis_async = app.vis_async.clone();
        let viewport = app.loader.viewport();
        let gen_id = vis_async.preview_gen[slot].fetch_add(1, Ordering::SeqCst) + 1;
        (vis_async, gen_id, viewport)
    };
    if let Some(ref mut session) = state.ui_mut().visuals {
        // Release previous HD buffer for this slot immediately before loading next
        session.settled_hd[slot] = Option::None;
    }
    let shared = state.shared.clone();

    std::thread::spawn(move || {
        if vis_async.preview_gen[slot].load(Ordering::SeqCst) != gen_id {
            return;
        }
        let Some(prepared) = prepare_candidate_art(&cand) else {
            return;
        };
        if vis_async.preview_gen[slot].load(Ordering::SeqCst) != gen_id {
            return;
        }
        let (bw, bh, scale) = viewport;
        let (stage_raw, blurred_opt) = match &prepared {
            PreparedArt::Tile { source_rgba, .. } => {
                let target_edge = cover_edge_for_scale(scale);
                let scaled = image::RgbaImage::from_raw(
                    source_rgba.width,
                    source_rgba.height,
                    source_rgba.bytes.clone(),
                )
                .map(|rgba| square_cover_thumb(image::DynamicImage::ImageRgba8(rgba), target_edge))
                .unwrap_or_else(|| source_rgba.clone());
                (scaled, Option::None)
            }
            PreparedArt::Banner { stage_rgb, .. } => {
                let scaled_hero = scale_hero_raw_for_viewport(stage_rgb, bw, bh);
                let blurred = blur_hero_rgb(&scaled_hero);
                let b_buf = (blurred.width > 0 && blurred.height > 0)
                    .then(|| SendPixelBuf::from_raw(blurred));
                (scaled_hero, b_buf)
            }
            PreparedArt::Logo(raw) => {
                let (lw, lh) = logo_bounds_for_scale(scale);
                (scale_logo_raw(raw.clone(), lw, lh), Option::None)
            }
        };
        let tile_accent = (slot == 0)
            .then(|| extract_icon_accent(&stage_raw))
            .flatten();
        let stage_buf = SendPixelBuf::from_raw(stage_raw);
        let key = cand.key.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_weak.upgrade() else {
                return;
            };
            with_app_state(&shared, |state| {
                let still_valid = {
                    let vis_gen = state.shared().vis_async.preview_gen[slot].load(Ordering::SeqCst);
                    vis_gen == gen_id && state.ui().visuals.is_some()
                };
                if still_valid {
                    if let Some(ref mut session) = state.ui_mut().visuals {
                        session.settled_hd[slot] = Some((key.clone(), prepared));
                    }
                    if slot == 0 {
                        apply_play_accent(&window, tile_accent);
                    }
                    apply_stage_preview_image(&window, state, slot, &key, stage_buf.into_image());
                    if let Some(bb) = blurred_opt {
                        window.set_current_blurred_hero(bb.into_image());
                    }
                }
            });
        });
    });
}

fn handle_pick_art_mode(ui: &MainWindow, state: &AppState, mode: ArtChoiceMode) {
    let Some(tab) = state.ui().visuals.as_ref().map(|s| s.tab) else {
        return;
    };

    if mode == ArtChoiceMode::None {
        state.shared().vis_async.preview_gen[tab].fetch_add(1, Ordering::SeqCst);
        if let Some(ref mut session) = state.ui_mut().visuals {
            session.decisions[tab] = SlotDecision::None;
            session.manual_locked[tab] = true;
            session.settled_hd[tab] = Option::None;
        }
        apply_stage_preview_clear(ui, state, tab);
        sync_art_gallery_ui(ui, state);
        return;
    }

    // Automatic mode (`0`): pick the first priority non-Current candidate
    let top_auto = with_ui_caches(|c| {
        c.visuals_thumbs[tab]
            .iter()
            .find(|e| e.cand.source != ArtSource::Current)
            .cloned()
    });
    state.shared().vis_async.preview_gen[tab].fetch_add(1, Ordering::SeqCst);
    if let Some(ref mut session) = state.ui_mut().visuals {
        session.decisions[tab] = SlotDecision::Auto(top_auto.as_ref().map(|e| e.cand.clone()));
        session.manual_locked[tab] = false;
        session.settled_hd[tab] = Option::None;
    }
    if let Some(entry) = top_auto {
        apply_stage_preview_image(ui, state, tab, &entry.cand.key, entry.thumb);
        trigger_hd_preview(ui.as_weak(), state.clone(), tab, entry.cand);
    } else {
        apply_stage_preview_clear(ui, state, tab);
    }
    sync_art_gallery_ui(ui, state);
}

fn handle_pick_art_item(ui: &MainWindow, state: &AppState, index: i32) {
    if index < 0 {
        return;
    }
    let (tab, source_filter) = {
        let ui_st = state.ui();
        let Some(ref session) = ui_st.visuals else {
            return;
        };
        (session.tab, session.source_filter)
    };
    let filtered = filtered_thumbs_for(tab, source_filter);
    let Some(picked) = filtered.get(index as usize).cloned() else {
        return;
    };
    if let Some(ref mut session) = state.ui_mut().visuals {
        session.decisions[tab] = SlotDecision::Custom(picked.cand.clone());
        session.manual_locked[tab] = true;
    }
    apply_stage_preview_image(ui, state, tab, &picked.cand.key, picked.thumb);
    trigger_hd_preview(ui.as_weak(), state.clone(), tab, picked.cand);
    sync_art_gallery_ui(ui, state);
}

fn handle_pick_local_art(ui_weak: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(tab) = state.ui().visuals.as_ref().map(|s| s.tab) else {
        return;
    };
    let file = rfd::FileDialog::new()
        .add_filter("Images", &["png", "jpg", "jpeg", "webp", "ico"])
        .pick_file();
    let Some(file) = file else {
        return;
    };
    let slot = slot_from_tab(tab);
    let Some(cand) = candidate_from_local_file(slot, &file, ArtSource::Local) else {
        return;
    };
    let Some(raw_thumb) = load_candidate_thumb(&cand) else {
        return;
    };
    let Some(ui) = ui_weak.upgrade() else {
        return;
    };
    let thumb_img = raw_to_slint_image(raw_thumb);
    with_ui_caches(|c| {
        c.visuals_thumbs[tab].retain(|e| e.cand.full_url != cand.full_url);
        c.visuals_thumbs[tab].insert(
            0,
            LoadedCandUi {
                cand: cand.clone(),
                thumb: thumb_img.clone(),
            },
        );
        if c.visuals_thumbs[tab].len() > arcana::wallpaper::MAX_CANDIDATES_PER_SLOT {
            c.visuals_thumbs[tab].pop();
        }
    });
    if let Some(ref mut session) = state.ui_mut().visuals {
        session.source_filter = 0;
        session.decisions[tab] = SlotDecision::Custom(cand.clone());
        session.manual_locked[tab] = true;
    }
    apply_stage_preview_image(&ui, state, tab, &cand.key, thumb_img);
    trigger_hd_preview(ui.as_weak(), state.clone(), tab, cand);
    sync_art_gallery_ui(&ui, state);
}

pub(crate) fn start_art_search(ui: &MainWindow, state: &AppState, query: String) {
    let (use_hint, current_paths) = {
        let mut ui_st = state.ui_mut();
        let Some(session) = ui_st.visuals.as_mut() else {
            return;
        };
        session.art_query_searched = query.trim().to_string();
        let use_hint = if arcana::wallpaper::titles_match(&query, &session.original_title) {
            session.app_id_hint.clone()
        } else {
            Option::None
        };
        (use_hint, session.current_paths.clone())
    };
    let setup = {
        let app = state.shared();
        let gen_id = app.vis_async.search_gen.fetch_add(1, Ordering::SeqCst) + 1;
        (
            gen_id,
            app.vis_async.clone(),
            use_hint,
            current_paths,
            app.lang,
            app.settings.clone(),
        )
    };

    ui.global::<ArtBridge>().set_loading(true);
    let ui_weak = ui.as_weak();
    let shared = state.shared.clone();

    std::thread::spawn(move || {
        let (gen_id, vis_async, app_id_hint, current_paths, lang, settings) = setup;
        if vis_async.search_gen.load(Ordering::SeqCst) != gen_id {
            return;
        }
        let steam_cache = paths::steam_library_cache_dir();
        let cache_opt = steam_cache.is_dir().then_some(steam_cache.as_path());
        let catalog = discover_art_catalog(
            &query,
            app_id_hint.as_deref(),
            &current_paths,
            cache_opt,
            lang,
            &settings,
        );
        if vis_async.search_gen.load(Ordering::SeqCst) != gen_id {
            return;
        }

        let all_jobs: Vec<(usize, ArtCandidate)> = catalog
            .tiles
            .into_iter()
            .map(|c| (0usize, c))
            .chain(catalog.banners.into_iter().map(|c| (1usize, c)))
            .chain(catalog.logos.into_iter().map(|c| (2usize, c)))
            .collect();

        let mut decoded_slots: [Vec<(ArtCandidate, SendPixelBuf)>; 3] =
            [Vec::new(), Vec::new(), Vec::new()];
        if !all_jobs.is_empty() {
            let workers = all_jobs.len().min(6);
            let chunk = all_jobs.len().div_ceil(workers);
            std::thread::scope(|scope| {
                let handles: Vec<_> = all_jobs
                    .chunks(chunk)
                    .map(|slice| {
                        let va = &vis_async;
                        scope.spawn(move || {
                            let mut out = Vec::new();
                            for (slot, c) in slice {
                                if va.search_gen.load(Ordering::SeqCst) != gen_id {
                                    break;
                                }
                                if let Some(px) = load_candidate_thumb(c) {
                                    out.push((*slot, c.clone(), SendPixelBuf::from_raw(px)));
                                }
                            }
                            out
                        })
                    })
                    .collect();
                for handle in handles {
                    for (slot, cand, buf) in handle.join().unwrap_or_default() {
                        decoded_slots[slot].push((cand, buf));
                    }
                }
            });
        }
        if vis_async.search_gen.load(Ordering::SeqCst) != gen_id {
            return;
        }
        let [decoded_tiles, decoded_banners, decoded_logos] = decoded_slots;

        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_weak.upgrade() else {
                return;
            };
            with_app_state(&shared, |state| {
                let valid = {
                    let vis_gen = state.shared().vis_async.search_gen.load(Ordering::SeqCst);
                    vis_gen == gen_id && state.ui().visuals.is_some()
                };
                if !valid {
                    return;
                }

                let to_ui = |vec: Vec<(ArtCandidate, SendPixelBuf)>| -> Vec<LoadedCandUi> {
                    vec.into_iter()
                        .map(|(cand, buf)| LoadedCandUi {
                            cand,
                            thumb: buf.into_image(),
                        })
                        .collect()
                };
                let ui_lists = [
                    to_ui(decoded_tiles),
                    to_ui(decoded_banners),
                    to_ui(decoded_logos),
                ];

                let mut auto_previews: Vec<(usize, LoadedCandUi)> = Vec::new();
                if let Some(ref mut session) = state.ui_mut().visuals {
                    for (slot, list) in ui_lists.iter().enumerate() {
                        if session.manual_locked[slot] {
                            continue;
                        }
                        if matches!(session.decisions[slot], SlotDecision::Auto(_)) {
                            let top = list
                                .iter()
                                .find(|e| e.cand.source != ArtSource::Current)
                                .cloned();
                            session.decisions[slot] =
                                SlotDecision::Auto(top.as_ref().map(|e| e.cand.clone()));
                            if let Some(entry) = top {
                                auto_previews.push((slot, entry));
                            } else if session.is_add {
                                // Clear empty auto slot in draft mode
                                session.settled_hd[slot] = Option::None;
                            }
                        }
                    }
                }

                with_ui_caches(|c| {
                    c.visuals_thumbs = ui_lists;
                });
                window.global::<ArtBridge>().set_loading(false);

                for (slot, entry) in auto_previews {
                    apply_stage_preview_image(&window, state, slot, &entry.cand.key, entry.thumb);
                    trigger_hd_preview(window.as_weak(), state.clone(), slot, entry.cand);
                }
                sync_art_gallery_ui(&window, state);
            });
        });
    });
}

pub(crate) fn spawn_deferred_saves(
    ui: slint::Weak<MainWindow>,
    state: AppState,
    game_id: String,
    deferred: Vec<(ArtSlot, ArtMode, ArtCandidate)>,
) {
    if deferred.is_empty() {
        return;
    }
    let scale = state.shared().loader.scale();
    let target_edge = cover_edge_for_scale(scale);
    let shared = state.shared.clone();
    let Ok(access) = arcana::backup::artwork_job() else {
        return;
    };
    std::thread::spawn(move || {
        let access = std::sync::Arc::new(access);
        for (slot, mode, cand) in deferred {
            let Some(prepared) = prepare_candidate_art(&cand) else {
                continue;
            };
            let mut writes = crate::art_session::ArtWrites::default();
            let Some(saved) = writes.save(&game_id, &prepared) else {
                let weak = ui.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(window) = weak.upgrade() {
                        set_notice(&window, NoticeKind::Save, None);
                    }
                });
                continue;
            };
            let tile_px = if slot == ArtSlot::Tile {
                saved.to_str().and_then(|s| {
                    load_cover_thumb_rgba_scaled(s, target_edge).map(|px| {
                        let acc = extract_icon_accent(&px);
                        (s.to_string(), SendPixelBuf::from_raw(px), acc)
                    })
                })
            } else {
                Option::None
            };
            let saved_ok = {
                let mut app = shared.lock().expect("library");
                let Some(game) = app.library.games.iter_mut().find(|g| g.id == game_id) else {
                    continue;
                };
                match slot {
                    ArtSlot::Tile => game.cover_mode = mode,
                    ArtSlot::Banner => game.banner_mode = mode,
                    ArtSlot::Logo => game.logo_mode = mode,
                }
                apply_saved_path(game, slot, saved);
                app.save_library().is_ok()
            };
            if saved_ok {
                writes.commit();
            }
            let ui_clone = ui.clone();
            let shared_clone = shared.clone();
            let gid = game_id.clone();
            let callback_access = access.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let _access = callback_access;
                let Some(window) = ui_clone.upgrade() else {
                    return;
                };
                if !saved_ok {
                    set_notice(&window, NoticeKind::Save, None);
                    return;
                }
                invalidate_game_caches(&gid, &[]);
                if let Some((tpath, buf, acc)) = tile_px {
                    crate::stage::remember_cover(tpath, buf.into_image(), acc);
                }
                if !matches!(window.get_mode(), AppMode::Add | AppMode::Visuals) {
                    with_app_state(&shared_clone, |state| {
                        publish(&window, state);
                    });
                }
            });
        }
    });
}

fn save_visuals(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Ok(_access) = arcana::backup::artwork_job() else {
        set_notice(&window, NoticeKind::Save, None);
        return;
    };
    let (gid, decisions, settled_hd) = {
        let ui = state.ui();
        let Some(session) = &ui.visuals else {
            return;
        };
        let Some(gid) = session.target_game_id.clone() else {
            return;
        };
        (gid, session.decisions.clone(), session.settled_hd.clone())
    };
    let (old_cover, new_cover, deferred) = {
        let mut app = state.shared();
        let Some(game) = app.library.games.iter_mut().find(|g| g.id == gid) else {
            return;
        };
        let old_cover = game.cover.clone();
        let mut writes = crate::art_session::ArtWrites::default();
        let Some(deferred) = commit_slot_decisions(game, decisions, settled_hd, &mut writes) else {
            app.library = app.saved_library.clone();
            set_notice(&window, NoticeKind::Save, None);
            return;
        };
        let new_cover = game.cover.clone();
        if !save_library_noticing(&window, &mut app) {
            return;
        }
        writes.commit();
        (old_cover, new_cover, deferred)
    };
    state.ui_mut().visuals = None;
    invalidate_game_caches(&gid, &[&old_cover, &new_cover]);
    purge_visuals_ram(&window, state);
    window.set_draft_stage(false);
    window.set_mode(AppMode::Shelf);
    publish(&window, state);
    spawn_deferred_saves(ui.clone(), state.clone(), gid, deferred);
    spawn_wallpapers(ui.clone(), state.clone());
}

pub(crate) fn set_art_hint(state: &AppState, app_id: Option<String>, title: &str) {
    if let Some(session) = state.ui_mut().visuals.as_mut() {
        session.app_id_hint = app_id;
        session.original_title = title.to_string();
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_visuals(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_visuals_panel(&ui, &ui_state);
        }
    });
    let art = ui.global::<ArtBridge>();
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    art.on_back_to_options(move || {
        if let Some(ui) = ui_weak.upgrade() {
            back_to_options(&ui, &ui_state);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_close_panel(move || {
        if let Some(ui) = ui_weak.upgrade() {
            close_active_panel(&ui, &ui_state);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    art.on_save(move || save_visuals(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    art.on_search(move || {
        if let Some(ui) = ui_weak.upgrade() {
            let q = ui.global::<ArtBridge>().get_query().to_string();
            start_art_search(&ui, &ui_state, q);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    art.on_pick_tab(move |tab| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_tab(&ui, &ui_state, tab);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    art.on_pick_source(move |src| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_source(&ui, &ui_state, src);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    art.on_pick_mode(move |mode_code| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_mode(&ui, &ui_state, mode_code);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    art.on_pick_item(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_item(&ui, &ui_state, index);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    art.on_pick_local(move || {
        handle_pick_local_art(&ui_weak, &ui_state);
    });
}
