use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use arcana::import::{self, save_library};
use arcana::model::{game_monogram, ArtMode, Game, GameKind, LibraryFilter};
use arcana::paths;
use arcana::wallpaper::{
    blur_hero_rgb, candidate_from_local_file, discover_art_catalog, extract_icon_accent,
    load_candidate_thumb, load_cover_thumb_rgba_scaled, prepare_candidate_art, save_prepared_art,
    scale_hero_raw_for_viewport, scale_logo_raw, square_cover_thumb, ArtCandidate, ArtSlot,
    ArtSource, CurrentArtPaths, PreparedArt,
};

use crate::app_state::*;
use crate::shelf::{card_from, publish};
use crate::stage::{
    apply_play_accent, cover_edge_for_scale, invalidate_game_caches, logo_bounds_for_scale,
    raw_to_slint_image, set_hero_smooth, spawn_wallpapers,
};
use crate::{ArtItem, GameCard, MainWindow};

thread_local! {
    static VISUALS_THUMBS: RefCell<[Vec<LoadedCandUi>; 3]> =
        const { RefCell::new([Vec::new(), Vec::new(), Vec::new()]) };
}

fn slot_from_tab(tab: usize) -> ArtSlot {
    match tab {
        1 => ArtSlot::Banner,
        2 => ArtSlot::Logo,
        _ => ArtSlot::Tile,
    }
}

fn draft_initial(title: &str) -> (SharedString, i32) {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        ("+".into(), 1)
    } else {
        let mono = game_monogram(trimmed);
        let len = mono.chars().count() as i32;
        (mono.into(), len)
    }
}

fn purge_visuals_ram(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    {
        let mut app = state.lock().expect("library");
        app.vis_async.cancel_all();
        app.visuals = None;
    }
    VISUALS_THUMBS.with(|store| {
        *store.borrow_mut() = [Vec::new(), Vec::new(), Vec::new()];
    });
    ui.set_art_items(ModelRc::new(VecModel::from(Vec::<ArtItem>::new())));
    ui.set_art_loading(false);
    ui.set_art_picked_key(SharedString::new());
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
    });
}

fn close_active_panel(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let mode = ui.get_mode();
    let had_visuals = matches!(mode, 2 | 5);
    if had_visuals {
        purge_visuals_ram(ui, state);
    }
    ui.set_draft_stage(false);
    ui.set_notice(0);
    ui.set_mode(0);
    if had_visuals {
        crate::stage::clear_shown_hero();
        publish(ui, state);
    }
}

fn open_add_panel(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    purge_visuals_ram(ui, state);
    let (has_key, placeholder) = {
        let mut app = state.lock().expect("library");
        let has_key = !app.settings.steamgriddb_api_key.trim().is_empty();
        let placeholder = if app.lang == "fr" {
            "Nouveau jeu"
        } else {
            "New game"
        };
        app.visuals = Some(VisualsSession {
            is_add: true,
            target_game_id: None,
            app_id_hint: None,
            original_title: String::new(),
            current_paths: CurrentArtPaths::default(),
            tab: 0,
            source_filter: 0,
            decisions: [
                SlotDecision::Auto(Option::None),
                SlotDecision::Auto(Option::None),
                SlotDecision::Auto(Option::None),
            ],
            manual_locked: [false; 3],
            settled_hd: [Option::None, Option::None, Option::None],
        });
        (has_key, placeholder)
    };

    ui.set_new_title(SharedString::new());
    ui.set_new_path(SharedString::new());
    ui.set_art_query(SharedString::new());
    ui.set_art_tab(0);
    ui.set_art_source_filter(0);
    ui.set_art_choice_mode(0);
    ui.set_has_sgdb_key(has_key);
    ui.set_draft_card(GameCard {
        id: "__draft__".into(),
        title: placeholder.into(),
        initial: "+".into(),
        initial_len: 1,
        cover: slint::Image::default(),
        has_cover: false,
        locked: false,
        running: false,
        favorite: false,
    });
    ui.set_draft_stage(true);
    ui.set_current_title(placeholder.into());
    ui.set_current_logo_pending(false);
    ui.set_current_has_logo(false);
    apply_play_accent(ui, None);
    set_hero_smooth(
        ui,
        "__draft_empty__",
        slint::Image::default(),
        slint::Image::default(),
        false,
    );
    ui.set_notice(0);
    ui.set_mode(2);
}

fn open_visuals_panel(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    purge_visuals_ram(ui, state);
    let setup = {
        let mut app = state.lock().expect("library");
        let Some(id) = selected_id(&app) else {
            return;
        };
        let Some(game) = app.library.games.iter().find(|g| g.id == id).cloned() else {
            return;
        };
        let has_key = !app.settings.steamgriddb_api_key.trim().is_empty();
        let app_id_hint = if game.kind == GameKind::Steam
            && !game.path.is_empty()
            && game.path.chars().all(|c| c.is_ascii_digit())
        {
            Some(game.path.clone())
        } else {
            Option::None
        };
        let dec = |m: ArtMode| match m {
            ArtMode::None => SlotDecision::None,
            other => SlotDecision::KeepOriginal(other),
        };
        app.visuals = Some(VisualsSession {
            is_add: false,
            target_game_id: Some(game.id.clone()),
            app_id_hint,
            original_title: game.title.clone(),
            current_paths: CurrentArtPaths {
                tile: game.cover.clone(),
                banner: game.banner.clone(),
                logo: game.logo.clone(),
                local_icon: game.icon.clone(),
            },
            tab: 0,
            source_filter: 0,
            decisions: [
                dec(game.cover_mode),
                dec(game.banner_mode),
                dec(game.logo_mode),
            ],
            manual_locked: [
                game.cover_mode != ArtMode::Auto,
                game.banner_mode != ArtMode::Auto,
                game.logo_mode != ArtMode::Auto,
            ],
            settled_hd: [Option::None, Option::None, Option::None],
        });
        (has_key, game.title)
    };

    ui.set_draft_stage(false);
    ui.set_has_sgdb_key(setup.0);
    ui.set_art_query(setup.1.clone().into());
    ui.set_art_tab(0);
    ui.set_art_source_filter(0);
    ui.set_notice(0);
    ui.set_mode(5);
    sync_art_gallery_ui(ui, state);
    start_art_search(ui, state, setup.1);
}

fn handle_edit_new_title(ui: &MainWindow, state: &Arc<Mutex<AppState>>, text: &str) {
    let trimmed = text.trim();
    let fallback = {
        let app = state.lock().expect("library");
        if app.lang == "fr" {
            "Nouveau jeu"
        } else {
            "New game"
        }
    };
    let shown = if trimmed.is_empty() {
        fallback
    } else {
        trimmed
    };
    ui.set_current_title(shown.into());
    let mut card = ui.get_draft_card();
    card.title = shown.into();
    let (init, init_len) = draft_initial(trimmed);
    card.initial = init;
    card.initial_len = init_len;
    ui.set_draft_card(card);
}

fn choice_mode_code(dec: &SlotDecision) -> (i32, String) {
    match dec {
        SlotDecision::KeepOriginal(ArtMode::Auto) => (0, String::new()),
        SlotDecision::KeepOriginal(ArtMode::Custom) => (1, String::new()),
        SlotDecision::KeepOriginal(ArtMode::None) | SlotDecision::None => (2, String::new()),
        SlotDecision::Auto(cand) => (0, cand.as_ref().map(|c| c.key.clone()).unwrap_or_default()),
        SlotDecision::Custom(cand) => (1, cand.key.clone()),
    }
}

fn filtered_thumbs_for(tab: usize, source_filter: i32) -> Vec<LoadedCandUi> {
    VISUALS_THUMBS.with(|store| {
        let borrow = store.borrow();
        let Some(list) = borrow.get(tab) else {
            return Vec::new();
        };
        list.iter()
            .filter(|entry| source_filter == 0 || entry.cand.source.filter_code() == source_filter)
            .cloned()
            .collect()
    })
}

fn sync_art_gallery_ui(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let (tab, source_filter, mode_code, mut picked_key) = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        let (mc, pk) = choice_mode_code(&session.decisions[session.tab]);
        (session.tab, session.source_filter, mc, pk)
    };

    let filtered = filtered_thumbs_for(tab, source_filter);
    if picked_key.is_empty() && mode_code != 2 {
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

    ui.set_art_tab(tab as i32);
    ui.set_art_source_filter(source_filter);
    ui.set_art_choice_mode(mode_code);
    ui.set_art_picked_key(picked_key.into());
    ui.set_art_items(ModelRc::new(VecModel::from(items)));
}

fn handle_pick_art_tab(ui: &MainWindow, state: &Arc<Mutex<AppState>>, tab: i32) {
    let clamped = tab.clamp(0, 2) as usize;
    {
        let mut app = state.lock().expect("library");
        if let Some(ref mut session) = app.visuals {
            session.tab = clamped;
        }
    }
    sync_art_gallery_ui(ui, state);
}

fn handle_pick_art_source(ui: &MainWindow, state: &Arc<Mutex<AppState>>, src: i32) {
    let clamped = src.clamp(0, 3);
    {
        let mut app = state.lock().expect("library");
        if let Some(ref mut session) = app.visuals {
            session.source_filter = clamped;
        }
    }
    sync_art_gallery_ui(ui, state);
}

fn apply_stage_preview_image(
    ui: &MainWindow,
    state: &Arc<Mutex<AppState>>,
    slot: usize,
    key: &str,
    image: slint::Image,
) {
    let (is_add, target_id) = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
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
                let row_opt = {
                    let app = state.lock().expect("library");
                    app.visible_ids
                        .iter()
                        .position(|vid| vid == &gid)
                        .and_then(|row| {
                            let running = app.live.contains_key(&gid);
                            app.library
                                .games
                                .iter()
                                .find(|g| g.id == gid)
                                .cloned()
                                .map(|g| (row, row == app.selected, g, running))
                        })
                };
                if let Some((row, is_sel, game, running)) = row_opt {
                    let scale = ui.window().scale_factor();
                    let mut card = card_from(&game, running, scale);
                    card.cover = image;
                    card.has_cover = true;
                    let model = ui.get_cards();
                    if row < model.row_count() {
                        model.set_row_data(row, card);
                        if is_sel {
                            ui.invoke_sync_shown_card();
                        }
                    }
                }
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

fn apply_stage_preview_clear(ui: &MainWindow, state: &Arc<Mutex<AppState>>, slot: usize) {
    let (is_add, target_id) = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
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
                let row_opt = {
                    let app = state.lock().expect("library");
                    app.visible_ids
                        .iter()
                        .position(|vid| vid == &gid)
                        .and_then(|row| {
                            let running = app.live.contains_key(&gid);
                            app.library
                                .games
                                .iter()
                                .find(|g| g.id == gid)
                                .cloned()
                                .map(|g| (row, row == app.selected, g, running))
                        })
                };
                if let Some((row, is_sel, mut game, running)) = row_opt {
                    game.cover.clear();
                    let scale = ui.window().scale_factor();
                    let card = card_from(&game, running, scale);
                    let model = ui.get_cards();
                    if row < model.row_count() {
                        model.set_row_data(row, card);
                        if is_sel {
                            ui.invoke_sync_shown_card();
                        }
                    }
                }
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
    state: Arc<Mutex<AppState>>,
    slot: usize,
    cand: ArtCandidate,
) {
    let (vis_async, gen_id, viewport) = {
        let mut app = state.lock().expect("library");
        let vis_async = app.vis_async.clone();
        let viewport = app.loader.viewport();
        let gen_id = vis_async.preview_gen[slot].fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(ref mut session) = app.visuals {
            // Release previous HD buffer for this slot immediately before loading next
            session.settled_hd[slot] = Option::None;
        }
        (vis_async, gen_id, viewport)
    };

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
        {
            let mut app = state.lock().expect("library");
            if app.vis_async.preview_gen[slot].load(Ordering::SeqCst) != gen_id {
                return;
            }
            let Some(ref mut session) = app.visuals else {
                return;
            };
            session.settled_hd[slot] = Some((key.clone(), prepared));
        }
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_weak.upgrade() else {
                return;
            };
            let still_valid = {
                let app = state.lock().expect("library");
                app.visuals.is_some()
                    && app.vis_async.preview_gen[slot].load(Ordering::SeqCst) == gen_id
            };
            if still_valid {
                if slot == 0 {
                    apply_play_accent(&window, tile_accent);
                }
                apply_stage_preview_image(&window, &state, slot, &key, stage_buf.into_image());
                if let Some(bb) = blurred_opt {
                    window.set_current_blurred_hero(bb.into_image());
                }
            }
        });
    });
}

fn handle_pick_art_mode(ui: &MainWindow, state: &Arc<Mutex<AppState>>, mode_code: i32) {
    let tab = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        session.tab
    };

    if mode_code == 2 {
        {
            let mut app = state.lock().expect("library");
            app.vis_async.preview_gen[tab].fetch_add(1, Ordering::SeqCst);
            if let Some(ref mut session) = app.visuals {
                session.decisions[tab] = SlotDecision::None;
                session.manual_locked[tab] = true;
                session.settled_hd[tab] = Option::None;
            }
        }
        apply_stage_preview_clear(ui, state, tab);
        sync_art_gallery_ui(ui, state);
        return;
    }

    // Automatic mode (`0`): pick the first priority non-Current candidate
    let top_auto = VISUALS_THUMBS.with(|store| {
        store.borrow()[tab]
            .iter()
            .find(|e| e.cand.source != ArtSource::Current)
            .cloned()
    });
    {
        let mut app = state.lock().expect("library");
        app.vis_async.preview_gen[tab].fetch_add(1, Ordering::SeqCst);
        if let Some(ref mut session) = app.visuals {
            session.decisions[tab] = SlotDecision::Auto(top_auto.as_ref().map(|e| e.cand.clone()));
            session.manual_locked[tab] = false;
            session.settled_hd[tab] = Option::None;
        }
    }
    if let Some(entry) = top_auto {
        apply_stage_preview_image(ui, state, tab, &entry.cand.key, entry.thumb);
        trigger_hd_preview(ui.as_weak(), state.clone(), tab, entry.cand);
    } else {
        apply_stage_preview_clear(ui, state, tab);
    }
    sync_art_gallery_ui(ui, state);
}

fn handle_pick_art_item(ui: &MainWindow, state: &Arc<Mutex<AppState>>, index: i32) {
    if index < 0 {
        return;
    }
    let (tab, source_filter) = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        (session.tab, session.source_filter)
    };
    let filtered = filtered_thumbs_for(tab, source_filter);
    let Some(picked) = filtered.get(index as usize).cloned() else {
        return;
    };
    {
        let mut app = state.lock().expect("library");
        if let Some(ref mut session) = app.visuals {
            session.decisions[tab] = SlotDecision::Custom(picked.cand.clone());
            session.manual_locked[tab] = true;
        }
    }
    apply_stage_preview_image(ui, state, tab, &picked.cand.key, picked.thumb);
    trigger_hd_preview(ui.as_weak(), state.clone(), tab, picked.cand);
    sync_art_gallery_ui(ui, state);
}

fn handle_pick_local_art(ui_weak: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let tab = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        session.tab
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
    VISUALS_THUMBS.with(|store| {
        let mut borrow = store.borrow_mut();
        borrow[tab].retain(|e| e.cand.full_url != cand.full_url);
        borrow[tab].insert(
            0,
            LoadedCandUi {
                cand: cand.clone(),
                thumb: thumb_img.clone(),
            },
        );
        if borrow[tab].len() > arcana::wallpaper::MAX_CANDIDATES_PER_SLOT {
            borrow[tab].pop();
        }
    });
    {
        let mut app = state.lock().expect("library");
        if let Some(ref mut session) = app.visuals {
            session.source_filter = 0;
            session.decisions[tab] = SlotDecision::Custom(cand.clone());
            session.manual_locked[tab] = true;
        }
    }
    apply_stage_preview_image(&ui, state, tab, &cand.key, thumb_img);
    trigger_hd_preview(ui.as_weak(), state.clone(), tab, cand);
    sync_art_gallery_ui(&ui, state);
}

fn start_art_search(ui: &MainWindow, state: &Arc<Mutex<AppState>>, query: String) {
    let setup = {
        let app = state.lock().expect("library");
        let Some(ref session) = app.visuals else {
            return;
        };
        let gen_id = app.vis_async.search_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let use_hint = if arcana::wallpaper::titles_match(&query, &session.original_title) {
            session.app_id_hint.clone()
        } else {
            Option::None
        };
        (
            gen_id,
            app.vis_async.clone(),
            use_hint,
            session.current_paths.clone(),
            app.lang,
            app.settings.clone(),
        )
    };

    ui.set_art_loading(true);
    let ui_weak = ui.as_weak();
    let state_clone = state.clone();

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

        let decode_list = |cands: Vec<ArtCandidate>| -> Vec<(ArtCandidate, SendPixelBuf)> {
            if cands.is_empty() {
                return Vec::new();
            }
            let workers = cands.len().min(4);
            let chunk = cands.len().div_ceil(workers);
            std::thread::scope(|scope| {
                let handles: Vec<_> = cands
                    .chunks(chunk)
                    .map(|slice| {
                        let va = &vis_async;
                        scope.spawn(move || {
                            let mut out = Vec::new();
                            for c in slice {
                                if va.search_gen.load(Ordering::SeqCst) != gen_id {
                                    break;
                                }
                                if let Some(px) = load_candidate_thumb(c) {
                                    out.push((c.clone(), SendPixelBuf::from_raw(px)));
                                }
                            }
                            out
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .flat_map(|h| h.join().unwrap_or_default())
                    .collect()
            })
        };

        let decoded_tiles = decode_list(catalog.tiles);
        if vis_async.search_gen.load(Ordering::SeqCst) != gen_id {
            return;
        }
        let decoded_banners = decode_list(catalog.banners);
        if vis_async.search_gen.load(Ordering::SeqCst) != gen_id {
            return;
        }
        let decoded_logos = decode_list(catalog.logos);
        if vis_async.search_gen.load(Ordering::SeqCst) != gen_id {
            return;
        }

        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_weak.upgrade() else {
                return;
            };
            let valid = {
                let app = state_clone.lock().expect("library");
                app.visuals.is_some() && app.vis_async.search_gen.load(Ordering::SeqCst) == gen_id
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
            {
                let mut app = state_clone.lock().expect("library");
                if let Some(ref mut session) = app.visuals {
                    for slot in 0..3 {
                        if session.manual_locked[slot] {
                            continue;
                        }
                        if matches!(session.decisions[slot], SlotDecision::Auto(_)) {
                            let top = ui_lists[slot]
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
            }

            VISUALS_THUMBS.with(|store| {
                *store.borrow_mut() = ui_lists;
            });
            window.set_art_loading(false);

            for (slot, entry) in auto_previews {
                apply_stage_preview_image(
                    &window,
                    &state_clone,
                    slot,
                    &entry.cand.key,
                    entry.thumb,
                );
                trigger_hd_preview(window.as_weak(), state_clone.clone(), slot, entry.cand);
            }
            sync_art_gallery_ui(&window, &state_clone);
        });
    });
}

fn commit_slot_decisions(
    game: &mut Game,
    decisions: [SlotDecision; 3],
    settled_hd: [Option<(String, PreparedArt)>; 3],
    artwork_dir: &std::path::Path,
) -> Vec<(ArtSlot, ArtMode, ArtCandidate)> {
    let mut deferred = Vec::new();
    for slot in 0..3 {
        let target_slot = slot_from_tab(slot);
        match (&decisions[slot], &settled_hd[slot]) {
            (SlotDecision::KeepOriginal(_), _) => {}
            (SlotDecision::None, _) => match target_slot {
                ArtSlot::Tile => {
                    game.cover.clear();
                    game.cover_mode = ArtMode::None;
                }
                ArtSlot::Banner => {
                    game.banner.clear();
                    game.banner_mode = ArtMode::None;
                }
                ArtSlot::Logo => {
                    game.logo.clear();
                    game.logo_mode = ArtMode::None;
                }
            },
            (SlotDecision::Auto(cand_opt), hd_opt) => {
                match target_slot {
                    ArtSlot::Tile => game.cover_mode = ArtMode::Auto,
                    ArtSlot::Banner => game.banner_mode = ArtMode::Auto,
                    ArtSlot::Logo => game.logo_mode = ArtMode::Auto,
                }
                if let Some(cand) = cand_opt {
                    let saved = hd_opt
                        .as_ref()
                        .filter(|(k, _)| k == &cand.key)
                        .and_then(|(_, prep)| save_prepared_art(&game.id, prep, artwork_dir));
                    if let Some(path) = saved {
                        apply_saved_path(game, target_slot, path);
                    } else {
                        deferred.push((target_slot, ArtMode::Auto, cand.clone()));
                    }
                }
            }
            (SlotDecision::Custom(cand), hd_opt) => {
                match target_slot {
                    ArtSlot::Tile => game.cover_mode = ArtMode::Custom,
                    ArtSlot::Banner => game.banner_mode = ArtMode::Custom,
                    ArtSlot::Logo => game.logo_mode = ArtMode::Custom,
                }
                let saved = hd_opt
                    .as_ref()
                    .filter(|(k, _)| k == &cand.key)
                    .and_then(|(_, prep)| save_prepared_art(&game.id, prep, artwork_dir));
                if let Some(path) = saved {
                    apply_saved_path(game, target_slot, path);
                } else {
                    deferred.push((target_slot, ArtMode::Custom, cand.clone()));
                }
            }
        }
    }
    deferred
}

fn apply_saved_path(game: &mut Game, slot: ArtSlot, path: PathBuf) {
    let path_str = path.to_string_lossy().into_owned();
    match slot {
        ArtSlot::Tile => {
            game.cover = path_str.clone();
            if !arcana::wallpaper::tile_art_is_ready(&game.icon) {
                game.icon = path_str;
            }
        }
        ArtSlot::Banner => game.banner = path_str,
        ArtSlot::Logo => game.logo = path_str,
    }
}

fn spawn_deferred_saves(
    ui: slint::Weak<MainWindow>,
    state: Arc<Mutex<AppState>>,
    game_id: String,
    deferred: Vec<(ArtSlot, ArtMode, ArtCandidate)>,
) {
    if deferred.is_empty() {
        return;
    }
    let scale = state.lock().expect("library").loader.scale();
    let target_edge = cover_edge_for_scale(scale);
    let artwork = paths::artwork_dir();
    std::thread::spawn(move || {
        for (slot, mode, cand) in deferred {
            let Some(prepared) = prepare_candidate_art(&cand) else {
                continue;
            };
            let Some(saved) = save_prepared_art(&game_id, &prepared, &artwork) else {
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
            let updated = {
                let mut app = state.lock().expect("library");
                let Some(game) = app.library.games.iter_mut().find(|g| g.id == game_id) else {
                    continue;
                };
                match slot {
                    ArtSlot::Tile => game.cover_mode = mode,
                    ArtSlot::Banner => game.banner_mode = mode,
                    ArtSlot::Logo => game.logo_mode = mode,
                }
                apply_saved_path(game, slot, saved);
                let _ = save_library(&app.library_path, &app.library);
                true
            };
            if !updated {
                continue;
            }
            let ui_clone = ui.clone();
            let state_clone = state.clone();
            let gid = game_id.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(window) = ui_clone.upgrade() else {
                    return;
                };
                invalidate_game_caches(&gid, &[]);
                if let Some((tpath, buf, acc)) = tile_px {
                    crate::stage::remember_cover(tpath, buf.into_image(), acc);
                }
                if !matches!(window.get_mode(), 2 | 5) {
                    publish(&window, &state_clone);
                }
            });
        }
    });
}

fn save_visuals(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let extracted = {
        let mut app = state.lock().expect("library");
        let Some(session) = app.visuals.take() else {
            return;
        };
        let Some(gid) = session.target_game_id else {
            return;
        };
        Some((gid, session.decisions, session.settled_hd))
    };
    let Some((gid, decisions, settled_hd)) = extracted else {
        return;
    };
    let artwork = paths::artwork_dir();
    let (old_cover, new_cover, deferred) = {
        let mut app = state.lock().expect("library");
        let Some(game) = app.library.games.iter_mut().find(|g| g.id == gid) else {
            return;
        };
        let old_cover = game.cover.clone();
        let deferred = commit_slot_decisions(game, decisions, settled_hd, &artwork);
        let new_cover = game.cover.clone();
        let _ = save_library(&app.library_path, &app.library);
        (old_cover, new_cover, deferred)
    };
    invalidate_game_caches(&gid, &[&old_cover, &new_cover]);
    purge_visuals_ram(&window, state);
    window.set_draft_stage(false);
    window.set_mode(0);
    publish(&window, state);
    spawn_deferred_saves(ui.clone(), state.clone(), gid, deferred);
    spawn_wallpapers(ui.clone(), state.clone());
}

fn confirm_add(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let path = window.get_new_path().to_string();
    if path.is_empty() {
        window.set_notice(NOTICE_NEED_FILE);
        return;
    }
    let title = window.get_new_title().to_string();
    let mut game = {
        let app = state.lock().expect("library");
        import::new_game(
            &title,
            std::path::Path::new(&path),
            &paths::new_prefix_root(),
            &app.library.ids(),
        )
    };
    if let Err(error) = std::fs::create_dir_all(&game.prefix) {
        eprintln!("{error}");
        window.set_notice(NOTICE_PREFIX);
        return;
    }

    let session_opt = state.lock().expect("library").visuals.take();
    let artwork = paths::artwork_dir();
    let deferred = if let Some(session) = session_opt {
        commit_slot_decisions(&mut game, session.decisions, session.settled_hd, &artwork)
    } else {
        Vec::new()
    };
    let new_id = game.id.clone();

    {
        let mut app = state.lock().expect("library");
        app.library.games.push(game);
        app.filter = LibraryFilter::All;
        app.selected = app.library.games.len().saturating_sub(1);
        let _ = save_library(&app.library_path, &app.library);
    }
    invalidate_game_caches(&new_id, &[]);
    purge_visuals_ram(&window, state);
    window.set_draft_stage(false);
    window.set_filter_index(0);
    window.set_mode(0);
    window.set_notice(0);
    publish(&window, state);
    spawn_deferred_saves(ui.clone(), state.clone(), new_id, deferred);
    spawn_wallpapers(ui.clone(), state.clone());
}

pub(crate) fn attach(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_add(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_add_panel(&ui, &ui_state);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_visuals(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_visuals_panel(&ui, &ui_state);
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
    ui.on_save_visuals(move || save_visuals(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_confirm_add(move || confirm_add(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_edit_new_title(move |text| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_edit_new_title(&ui, &ui_state, text.as_str());
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_search_art(move || {
        if let Some(ui) = ui_weak.upgrade() {
            start_art_search(&ui, &ui_state, ui.get_art_query().to_string());
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_art_tab(move |tab| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_tab(&ui, &ui_state, tab);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_art_source(move |src| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_source(&ui, &ui_state, src);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_art_mode(move |mode_code| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_mode(&ui, &ui_state, mode_code);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_art_item(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_pick_art_item(&ui, &ui_state, index);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_local_art(move || {
        handle_pick_local_art(&ui_weak, &ui_state);
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_exe(move || {
        let file = rfd::FileDialog::new()
            .add_filter("Windows", &["exe"])
            .add_filter("Tous les fichiers", &["*"])
            .pick_file();
        let Some(ui) = ui_weak.upgrade() else {
            return;
        };
        let Some(file) = file else {
            return;
        };
        let stem = file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("")
            .to_string();
        ui.set_new_path(file.to_string_lossy().to_string().into());
        if ui.get_new_title().is_empty() && !stem.is_empty() {
            ui.set_new_title(stem.clone().into());
            handle_edit_new_title(&ui, &ui_state, &stem);
        }
        let query = if ui.get_art_query().trim().is_empty() {
            let q = if !ui.get_new_title().is_empty() {
                ui.get_new_title().to_string()
            } else {
                stem
            };
            ui.set_art_query(q.clone().into());
            q
        } else {
            ui.get_art_query().to_string()
        };
        if !query.trim().is_empty() {
            start_art_search(&ui, &ui_state, query);
        }
    });
}
