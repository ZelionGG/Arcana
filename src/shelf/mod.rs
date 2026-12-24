use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use arcana::hidden_pin;
use arcana::model::{
    category_names, game_monogram, Game, GameKind, GameSort, HiddenRelock, LibraryFilter,
};

use crate::app_state::*;
use crate::stage::{
    cached_cover, hidden_prefetch_fingerprints, missing_hidden_covers, preload_covers,
    sync_selection, warm_covers, window_viewport_bucket,
};
use crate::stage_cache::detail_lru_contains;
use crate::{AppMode, GameCard, HiddenPinBridge, MainWindow, ShelfTile, StoreBadge};

mod categories;

const SORT_ORDER: [GameSort; 5] = [
    GameSort::Library,
    GameSort::Title,
    GameSort::LastPlayed,
    GameSort::Playtime,
    GameSort::Year,
];

pub(crate) fn sync_filter_bar(ui: &MainWindow, visibility: &arcana::model::FilterVisibility) {
    ui.global::<crate::SettingsBridge>()
        .set_hidden_enabled(visibility.hidden_enabled);
    let indices: Vec<_> = (0..arcana::model::FIXED_FILTER_COUNT)
        .filter(|&i| visibility.shows(&filter_from_index(i, &[])))
        .collect();
    ui.global::<crate::SettingsBridge>()
        .set_visible_filters(ModelRc::new(VecModel::from(indices)));
}

pub(crate) fn shift_filter(ui: &MainWindow, delta: i32) {
    if ui.get_library_empty()
        || ui.get_mode() != AppMode::Shelf
        || ui.global::<HiddenPinBridge>().get_open()
    {
        return;
    }
    let bridge = ui.global::<crate::Categories>();
    let mut shortcuts: Vec<_> = ui
        .global::<crate::SettingsBridge>()
        .get_visible_filters()
        .iter()
        .collect();
    shortcuts.extend(bridge.get_indices().iter());
    let pos = shortcuts
        .iter()
        .position(|&i| i == ui.get_filter_index())
        .unwrap_or(shortcuts.len());
    let next = (pos as i32 + delta).rem_euclid(shortcuts.len() as i32 + 1);
    if let Some(&index) = shortcuts.get(next as usize) {
        ui.invoke_pick_filter(index);
    } else {
        bridge.invoke_act(crate::CategoryAction::Open, 0, SharedString::new());
    }
}

fn filter_from_index(index: i32, categories: &[String]) -> LibraryFilter {
    arcana::model::filter_from_chip_index(index, categories)
}

fn apply_search(ui: &MainWindow, state: &AppState, text: &str) {
    state.ui_mut().search = text.to_string();
    publish_gap(ui, state, SelectGap::First);
}

pub(crate) fn request_filter(ui: &MainWindow, state: &AppState, index: i32) {
    if ui.global::<HiddenPinBridge>().get_open() {
        return;
    }
    let target = filter_from_index(index, &state.ui().categories);
    let (locked, leaving_hidden) = {
        let ui_st = state.ui();
        let shared = state.shared();
        if matches!(target, LibraryFilter::Hidden)
            && !shared.settings.filter_visibility.hidden_enabled
        {
            return;
        }
        let locked = matches!(target, LibraryFilter::Hidden)
            && hidden_pin::view_locked(
                &shared.settings.hidden_pin,
                shared.settings.hidden_relock,
                ui_st.hidden_unlocked,
                ui_st.hidden_unlocked_at,
                Instant::now(),
            );
        let leaving_hidden = matches!(ui_st.filter, LibraryFilter::Hidden)
            && !matches!(target, LibraryFilter::Hidden);
        (locked, leaving_hidden)
    };
    if locked {
        state.ui_mut().hidden_pin_pending = HiddenPinPending::EnterFilter(index);
        crate::hidden_lock::open_modal(ui, state);
        return;
    }
    apply_filter(ui, state, index);
    if leaving_hidden && state.shared().settings.hidden_relock == HiddenRelock::LeaveHidden {
        let mut ui_st = state.ui_mut();
        ui_st.hidden_unlocked = false;
        ui_st.hidden_unlocked_at = None;
    }
}

pub(crate) fn relock_hidden(ui: &MainWindow, state: &AppState) {
    if state.shared().settings.hidden_pin.is_empty() {
        return;
    }
    let on_hidden = {
        let mut ui_st = state.ui_mut();
        ui_st.hidden_unlocked = false;
        ui_st.hidden_unlocked_at = None;
        matches!(ui_st.filter, LibraryFilter::Hidden)
    };
    if on_hidden {
        apply_filter(ui, state, 0);
    }
}

pub(crate) fn apply_filter(ui: &MainWindow, state: &AppState, index: i32) {
    {
        let mut ui_st = state.ui_mut();
        let next = filter_from_index(index, &ui_st.categories);
        ui_st.filter = next;
        ui_st.search.clear();
        ui_st.confirm_stop_for = None;
    }
    ui.set_confirm_stop(false);
    ui.set_search_open(false);
    ui.set_search_text(SharedString::new());
    ui.set_search_active(false);
    ui.set_filter_index(index);
    publish_gap(ui, state, SelectGap::First);
}

fn close_search(ui: &MainWindow, state: &AppState) {
    ui.set_search_open(false);
    ui.set_search_text(SharedString::new());
    apply_search(ui, state, "");
}

#[derive(Clone, Copy)]
pub(crate) enum SelectGap {
    /// The selected game is gone because the query or the chip changed.
    First,
    /// The selected game itself left the row. Keep the index so the next game
    /// takes the hole, or the previous one when it was last.
    Neighbor,
}

pub(crate) fn remember_selected_id(ui: &MainWindow, app: &mut SharedState, id: &str) {
    if id.is_empty() || app.settings.last_selected_id == id {
        return;
    }
    app.settings.last_selected_id = id.to_string();
    save_settings_noticing(ui, &app.settings_path, &app.settings);
}

pub(crate) fn publish(ui: &MainWindow, state: &AppState) {
    publish_gap(ui, state, SelectGap::Neighbor);
}

fn shelf_rel(index: i32, selected: i32, rail_shift: f32, stride: f32) -> f32 {
    let slot = if index < selected { index } else { index - 1 };
    slot as f32 * stride + rail_shift
}

fn was_on_shelf(index: i32, selected: i32, scroll: f32) -> bool {
    index != selected && (index > selected || scroll > 0.5)
}

fn cards_by_id(model: &ModelRc<GameCard>) -> HashMap<String, GameCard> {
    let mut map = HashMap::new();
    for row in 0..model.row_count() {
        if let Some(card) = model.row_data(row) {
            map.insert(card.id.to_string(), card);
        }
    }
    map
}

fn shelf_tile(
    card: GameCard,
    logical: i32,
    origin_x: f32,
    fresh: bool,
    was_shown: bool,
) -> ShelfTile {
    ShelfTile {
        card,
        leaving: false,
        logical,
        origin_x,
        fresh,
        was_shown,
    }
}

#[allow(clippy::too_many_arguments)]
fn install_shelf(
    ui: &MainWindow,
    old_ids: &[String],
    old_selected: i32,
    old_faces: &HashMap<String, GameCard>,
    new_cards: &[GameCard],
    new_selected: i32,
    shift: f32,
    stride: f32,
) {
    let scroll = shift + old_selected as f32 * stride;
    let new_shift = -new_selected as f32 * stride;
    let new_pos: HashMap<String, usize> = new_cards
        .iter()
        .enumerate()
        .map(|(index, card)| (card.id.to_string(), index))
        .collect();
    let mut seen = HashSet::new();
    let mut tiles = Vec::new();
    for (old_i, id) in old_ids.iter().enumerate() {
        let old_i = old_i as i32;
        if let Some(&ni) = new_pos.get(id) {
            seen.insert(id.clone());
            let was_hero = old_i == old_selected;
            let origin = if was_hero {
                shelf_rel(ni as i32, new_selected, new_shift, stride)
            } else {
                shelf_rel(old_i, old_selected, shift, stride)
            };
            tiles.push(shelf_tile(
                new_cards[ni].clone(),
                ni as i32,
                origin,
                was_hero && ni as i32 != new_selected,
                was_on_shelf(old_i, old_selected, scroll),
            ));
        } else if old_i != old_selected {
            let Some(card) = old_faces.get(id).cloned() else {
                continue;
            };
            let mut tile = shelf_tile(
                card,
                -1,
                shelf_rel(old_i, old_selected, shift, stride),
                false,
                was_on_shelf(old_i, old_selected, scroll),
            );
            tile.leaving = true;
            tiles.push(tile);
        }
    }
    for (ni, card) in new_cards.iter().enumerate() {
        let id = card.id.to_string();
        if seen.contains(&id) {
            continue;
        }
        tiles.push(shelf_tile(
            card.clone(),
            ni as i32,
            shelf_rel(ni as i32, new_selected, new_shift, stride),
            true,
            false,
        ));
    }
    let model = Rc::new(VecModel::from(tiles));
    with_ui_caches(|c| c.shelf_model = Some(model.clone()));
    ui.set_shelf(ModelRc::new(model));
}

fn retarget_shelf(new_cards: &[GameCard], new_selected: i32, stride: f32) {
    let Some(model) = with_ui_caches(|c| c.shelf_model.clone()) else {
        return;
    };
    let new_shift = -new_selected as f32 * stride;
    let new_pos: HashMap<String, usize> = new_cards
        .iter()
        .enumerate()
        .map(|(index, card)| (card.id.to_string(), index))
        .collect();
    let mut seen = HashSet::new();
    for row in 0..model.row_count() {
        let Some(mut tile) = model.row_data(row) else {
            continue;
        };
        let id = tile.card.id.to_string();
        if let Some(&ni) = new_pos.get(&id) {
            seen.insert(id);
            tile.card = new_cards[ni].clone();
            tile.leaving = false;
            tile.logical = ni as i32;
            tile.fresh = false;
            model.set_row_data(row, tile);
        } else if !tile.leaving {
            tile.leaving = true;
            tile.logical = -1;
            model.set_row_data(row, tile);
        }
    }
    for (ni, card) in new_cards.iter().enumerate() {
        let id = card.id.to_string();
        if seen.contains(&id) {
            continue;
        }
        model.push(shelf_tile(
            card.clone(),
            ni as i32,
            shelf_rel(ni as i32, new_selected, new_shift, stride),
            true,
            false,
        ));
    }
}

fn refresh_shelf_faces(cards: &[GameCard]) {
    let Some(model) = with_ui_caches(|c| c.shelf_model.clone()) else {
        return;
    };
    let faces: HashMap<String, GameCard> = cards
        .iter()
        .map(|card| (card.id.to_string(), card.clone()))
        .collect();
    for row in 0..model.row_count() {
        let Some(mut tile) = model.row_data(row) else {
            continue;
        };
        if let Some(card) = faces.get(tile.card.id.as_str()) {
            tile.card = card.clone();
            model.set_row_data(row, tile);
        }
    }
}

fn clear_shelf_fresh() {
    let Some(model) = with_ui_caches(|c| c.shelf_model.clone()) else {
        return;
    };
    for row in 0..model.row_count() {
        let Some(mut tile) = model.row_data(row) else {
            continue;
        };
        if tile.fresh {
            tile.fresh = false;
            model.set_row_data(row, tile);
        }
    }
}

fn queue_row_arm(ui: &MainWindow, entering: bool) {
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::ZERO, move || {
        let Some(window) = weak.upgrade() else {
            return;
        };
        if !window.get_row_slide() {
            return;
        }
        clear_shelf_fresh();
        if entering {
            window.set_cull_armed(true);
            window.set_slide_armed(true);
        }
    });
}

fn schedule_row_rest(ui: &MainWindow) {
    let generation = with_ui_caches(|c| {
        c.shelf_gen = c.shelf_gen.wrapping_add(1);
        c.shelf_gen
    });
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::from_millis(240), move || {
        if with_ui_caches(|c| c.shelf_gen) != generation {
            return;
        }
        let Some(window) = weak.upgrade() else {
            return;
        };
        if !window.get_row_slide() {
            return;
        }
        window.set_slide_armed(false);
        window.set_cull_armed(false);
        window.set_row_slide(false);
        let empty = Rc::new(VecModel::from(Vec::<ShelfTile>::new()));
        with_ui_caches(|c| c.shelf_model = Some(empty.clone()));
        window.set_shelf(ModelRc::new(empty));
    });
}

fn place_selection(
    selected: usize,
    visible: &[Game],
    previous_id: Option<&str>,
    gap: SelectGap,
) -> usize {
    let Some(id) = previous_id else {
        if visible.is_empty() {
            return 0;
        }
        return selected.min(visible.len() - 1);
    };
    if let Some(pos) = visible.iter().position(|game| game.id == id) {
        return pos;
    }
    if visible.is_empty() || matches!(gap, SelectGap::First) {
        return 0;
    }
    selected.min(visible.len() - 1)
}

// Keep the active tile plus a screen of headroom on either side of the rail.
fn cover_rows(ui: &MainWindow, selected: usize, scroll: f32, len: usize) -> HashSet<usize> {
    let stride = ui.get_stride().max(1.0);
    let width = ui.window().size().width as f32 / ui.window().scale_factor();
    let page = (width / stride).ceil() as usize + 1;
    let first = (selected as f32 - scroll / stride).floor() as usize;
    (first.saturating_sub(page)..(first + 2 * page).min(len))
        .chain((selected < len).then_some(selected))
        .collect()
}

fn refresh_rail_covers(ui: &MainWindow) {
    let cards = ui.get_cards();
    let selected = ui.get_selected().max(0) as usize;
    let near = cover_rows(ui, selected, ui.get_clamped_scroll(), cards.row_count());
    let changes = with_ui_caches(|c| {
        if c.cover_paths.len() != cards.row_count() || near == c.cover_rows {
            return Vec::new();
        }
        let changes = near
            .symmetric_difference(&c.cover_rows)
            .map(|&i| (i, near.contains(&i).then(|| c.cover_paths[i].clone())))
            .collect::<Vec<_>>();
        let keep: HashSet<_> = near.iter().map(|&i| c.cover_paths[i].as_str()).collect();
        c.cover_cache.retain(|path, _| keep.contains(path.as_str()));
        c.cover_rows = near;
        changes
    });
    for (row, path) in changes {
        if let Some(mut card) = cards.row_data(row) {
            (card.cover, card.has_cover) = cached_cover(
                path.as_deref().unwrap_or_default(),
                ui.window().scale_factor(),
            );
            cards.set_row_data(row, card);
            if selected == row {
                ui.invoke_sync_shown_card();
            }
        }
    }
}

fn publish_gap(ui: &MainWindow, state: &AppState, gap: SelectGap) {
    let scale = ui.window().scale_factor();
    let (bw, bh, pct) = window_viewport_bucket(ui);
    let (
        mut visible,
        selected,
        search_active,
        library_empty,
        filters,
        live_ids,
        loading_ids,
        old_ids,
        new_ids,
    ) = {
        let mut ui_st = state.ui_mut();
        let shared = state.shared();
        shared.loader.set_viewport(bw, bh, pct);
        ui_st.categories = arcana::model::category_names_with_empty(
            &shared.library.games,
            &shared.settings.empty_categories,
        );
        if matches!(ui_st.filter, LibraryFilter::Category(_)) {
            let index = arcana::model::filter_chip_index(&ui_st.filter, &ui_st.categories);
            if index == 0 {
                ui_st.filter = LibraryFilter::All;
            }
            ui.set_filter_index(index);
        }
        let old_ids = ui_st.visible_ids.clone();
        let previous_id = ui_st.visible_ids.get(ui_st.selected).cloned();
        let sort_index = SORT_ORDER
            .iter()
            .position(|&mode| mode == shared.settings.game_sort)
            .expect("every game sort has a menu entry");
        ui.set_sort_index(sort_index as i32);
        let visible: Vec<Game> = shared
            .settings
            .library_row(
                &shared.library.games,
                &ui_st.filter,
                &ui_st.search,
                now_unix(),
            )
            .into_iter()
            .cloned()
            .collect();
        ui_st.selected = place_selection(ui_st.selected, &visible, previous_id.as_deref(), gap);
        let new_ids: Vec<String> = visible.iter().map(|game| game.id.clone()).collect();
        ui_st.visible_ids = new_ids.clone();
        let live_ids: HashSet<String> = shared.live.keys().cloned().collect();
        let loading_ids = shared.loading_art.clone();
        let bridge = ui.global::<crate::Categories>();
        let pins = &shared.settings.pinned_categories;
        let indices: Vec<_> = ui_st
            .categories
            .iter()
            .enumerate()
            .filter(|(_, name)| pins.contains(name))
            .map(|(i, _)| i as i32 + arcana::model::FIXED_FILTER_COUNT)
            .collect();
        bridge.set_indices(ModelRc::new(VecModel::from(indices)));
        bridge.set_current(match &ui_st.filter {
            LibraryFilter::Category(name) if !pins.contains(name) => name.as_str().into(),
            _ => SharedString::new(),
        });
        let filters: Vec<SharedString> = ui_st
            .categories
            .iter()
            .filter(|name| pins.contains(name))
            .map(|name| name.as_str().into())
            .collect();
        (
            visible,
            ui_st.selected as i32,
            !ui_st.search.trim().is_empty(),
            shared.library.games.is_empty(),
            filters,
            live_ids,
            loading_ids,
            old_ids,
            new_ids,
        )
    };
    let old_faces = cards_by_id(&ui.get_cards());
    let shift = ui.get_rail_shift();
    let stride = ui.get_stride().max(1.0);
    let old_selected = ui.get_selected();
    let scroll = if old_ids == new_ids && old_selected == selected {
        ui.get_clamped_scroll()
    } else {
        0.0
    };
    let near = cover_rows(ui, selected as usize, scroll, visible.len());
    with_ui_caches(|c| {
        c.cover_paths = visible.iter().map(|game| game.cover.clone()).collect();
        c.cover_rows = near;
        // Only the temporary row copies lose their paths. Library records stay intact.
        for (i, game) in visible.iter_mut().enumerate() {
            if !c.cover_rows.contains(&i) {
                game.cover.clear();
            }
        }
        let keep: HashSet<_> = visible.iter().map(|game| game.cover.as_str()).collect();
        c.cover_cache.retain(|path, _| keep.contains(path.as_str()));
    });
    preload_covers(&visible, scale);
    let cards: Vec<GameCard> = visible
        .iter()
        .map(|game| {
            card_from(
                game,
                live_ids.contains(&game.id),
                loading_ids.contains(&game.id),
                scale,
            )
        })
        .collect();
    let filters = ModelRc::new(VecModel::from(filters));
    let row_changed = old_ids != new_ids;
    if row_changed {
        ui.set_scroll_target(0.0);
    }
    let animate = !ui.get_reduced_motion() && ui.get_row_seen() && row_changed;
    if animate {
        let sliding = ui.get_row_slide() && with_ui_caches(|c| c.shelf_model.is_some());
        if sliding {
            retarget_shelf(&cards, selected, stride);
            queue_row_arm(ui, false);
        } else {
            install_shelf(
                ui,
                &old_ids,
                old_selected,
                &old_faces,
                &cards,
                selected,
                shift,
                stride,
            );
            ui.set_slide_armed(false);
            ui.set_cull_armed(false);
            ui.set_row_slide(true);
            queue_row_arm(ui, true);
        }
        ui.set_selected(selected);
        ui.set_library_empty(library_empty);
        ui.set_search_active(search_active);
        ui.set_cards(ModelRc::new(VecModel::from(cards)));
        ui.set_extra_filters(filters);
        schedule_row_rest(ui);
    } else if ui.get_row_slide() {
        ui.set_selected(selected);
        ui.set_library_empty(library_empty);
        ui.set_search_active(search_active);
        ui.set_cards(ModelRc::new(VecModel::from(cards.clone())));
        ui.set_extra_filters(filters);
        refresh_shelf_faces(&cards);
    } else {
        ui.set_rail_fade_on(false);
        ui.set_selected(selected);
        ui.set_library_empty(library_empty);
        ui.set_search_active(search_active);
        ui.set_cards(ModelRc::new(VecModel::from(cards)));
        ui.set_extra_filters(filters);
        let ui_weak = ui.as_weak();
        slint::Timer::single_shot(Duration::ZERO, move || {
            if let Some(window) = ui_weak.upgrade() {
                window.set_rail_fade_on(true);
            }
        });
    }
    if ui.get_mode() == AppMode::GameMenu {
        let target = ui.get_menu_game().id;
        if !new_ids.iter().any(|id| id == target.as_str()) {
            ui.set_mode(AppMode::Shelf);
        }
    }
    ui.set_row_seen(true);
    sync_selection(ui, state, false);
    warm_hidden_row_once(ui, state);
}

fn warm_hidden_row_once(ui: &MainWindow, state: &AppState) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let scale = ui.window().scale_factor();
    let games = state.shared().library.games.clone();
    let cached = with_ui_caches(|c| c.cover_cache.keys().cloned().collect());
    warm_covers(missing_hidden_covers(&games, &cached), scale);
    warm_hidden_detail(state);
}

pub(crate) fn warm_hidden_detail(state: &AppState) {
    let (games, bucket) = {
        let shared = state.shared();
        (shared.library.games.clone(), shared.loader.bucket())
    };
    let pending: Vec<_> = hidden_prefetch_fingerprints(&games)
        .into_iter()
        .filter(|fp| !detail_lru_contains(fp, bucket))
        .collect();
    state.shared().loader.enqueue_prefetch(pending);
}

pub(crate) fn store_badge_for_game(game: &Game) -> StoreBadge {
    match game.kind {
        GameKind::Steam => StoreBadge::Steam,
        GameKind::Epic if !arcana::epic::is_launcher(&game.path) => StoreBadge::Epic,
        GameKind::Epic | GameKind::Umu | GameKind::Native => StoreBadge::None,
    }
}

pub(crate) fn card_from(game: &Game, running: bool, loading: bool, scale: f32) -> GameCard {
    let (cover, has_cover) = cached_cover(&game.cover, scale);
    let initial = game_monogram(&game.title);
    let initial_len = initial.chars().count() as i32;
    GameCard {
        id: game.id.clone().into(),
        title: game.title.clone().into(),
        initial: initial.into(),
        initial_len,
        cover,
        has_cover,
        locked: game.is_locked(),
        running,
        favorite: game.favorite,
        loading,
        store_badge: store_badge_for_game(game),
    }
}

pub(crate) fn toggle_favorite(ui: &MainWindow, state: &AppState) {
    if ui.get_mode() != AppMode::Shelf || ui.get_draft_stage() {
        return;
    }
    let Some(id) = selected_id(&state.ui()) else {
        return;
    };
    favorite_by_id(ui, state, id);
}

pub(crate) fn favorite_by_id(ui: &MainWindow, state: &AppState, id: String) {
    let leave = {
        let still_favorite = {
            let mut shared = state.shared();
            let Some(game) = shared.library.games.iter_mut().find(|game| game.id == id) else {
                return;
            };
            game.favorite = !game.favorite;
            let fav = game.favorite;
            if !save_library_noticing(ui, &mut shared) {
                return;
            }
            fav
        };
        let mut ui_st = state.ui_mut();
        let leave = matches!(ui_st.filter, LibraryFilter::Favorites) && !still_favorite;
        if leave {
            ui_st.confirm_stop_for = None;
        }
        leave
    };
    publish(ui, state);
    if !leave && selected_id(&state.ui()).as_ref() == Some(&id) {
        ui.invoke_play_heart();
    }
}

pub(crate) fn update_card_row(
    ui: &MainWindow,
    state: &AppState,
    game_id: &str,
    mutate: impl FnOnce(&mut GameCard),
) {
    let (row, selected) = {
        let ui_st = state.ui();
        let Some(row) = ui_st.visible_ids.iter().position(|vid| vid == game_id) else {
            return;
        };
        (row, ui_st.selected)
    };
    let card_opt = {
        let shared = state.shared();
        shared
            .library
            .games
            .iter()
            .find(|g| g.id == game_id)
            .map(|game| {
                let running = shared.live.contains_key(game_id);
                let loading = shared.loading_art.contains(game_id);
                (game.clone(), running, loading)
            })
    };
    let Some((mut game, running, loading)) = card_opt else {
        return;
    };
    let scale = ui.window().scale_factor();
    with_ui_caches(|c| {
        if let Some(path) = c.cover_paths.get_mut(row) {
            *path = game.cover.clone();
            if !c.cover_rows.contains(&row) {
                c.cover_cache.remove(&game.cover);
                game.cover.clear();
            }
        }
    });
    let mut card = card_from(&game, running, loading, scale);
    mutate(&mut card);
    let cards_model = ui.get_cards();
    if row < cards_model.row_count() {
        cards_model.set_row_data(row, card);
        if row == selected {
            ui.invoke_sync_shown_card();
        }
    }
}

pub(crate) fn refresh_card_running(ui: &MainWindow, state: &AppState, game_id: &str) {
    update_card_row(ui, state, game_id, |_| {});
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    categories::attach(ui, state);
    crate::keyboard::attach(ui, state);
    crate::game_menu::attach(ui, state);
    let weak = ui.as_weak();
    ui.on_order_sort_labels(|labels| {
        let ordered = SORT_ORDER.map(|mode| match mode {
            GameSort::Library => labels.library.clone(),
            GameSort::Title => labels.title.clone(),
            GameSort::LastPlayed => labels.last_played.clone(),
            GameSort::Playtime => labels.playtime.clone(),
            GameSort::Year => labels.year.clone(),
        });
        ModelRc::from(ordered.as_slice())
    });
    let sort_state = state.clone();
    ui.on_choose_sort(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let Some(&sort) = SORT_ORDER.get(index as usize) else {
            return;
        };
        ui.set_mode(AppMode::Shelf);
        {
            let mut app = sort_state.shared();
            if app.settings.game_sort == sort {
                return;
            }
            app.settings.game_sort = sort;
            save_settings_noticing(&ui, &app.settings_path, &app.settings);
        }
        publish(&ui, &sort_state);
    });

    let weak = ui.as_weak();
    ui.on_pad_active(crate::gamepad::pad_active);
    ui.on_step_focus(move |dx, dy| {
        weak.upgrade()
            .is_some_and(|ui| crate::navigation::keyboard_step(&ui, dx, dy))
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_select(move |index| {
        let (next, id) = {
            let mut ui_st = ui_state.ui_mut();
            let len = ui_st.visible_ids.len() as i32;
            if len == 0 {
                return;
            }
            let next = index.clamp(0, len - 1) as usize;
            if next == ui_st.selected {
                drop(ui_st);
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_scroll_target(0.0);
                }
                return;
            }
            with_ui_caches(|c| c.browsing_backwards = next < ui_st.selected);
            ui_st.selected = next;
            ui_st.confirm_stop_for = None;
            (next, ui_st.visible_ids.get(next).cloned())
        };
        if let Some(ui) = ui_weak.upgrade() {
            if let Some(id) = id {
                let mut shared = ui_state.shared();
                remember_selected_id(&ui, &mut shared, &id);
            }
            ui.set_confirm_stop(false);
            ui.set_selected(next as i32);
            refresh_rail_covers(&ui);
            sync_selection(&ui, &ui_state, true);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_filter(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            request_filter(&ui, &ui_state, index);
        }
    });

    let ui_weak = ui.as_weak();
    let rail_state = state.clone();
    ui.on_shelf_bumped(move || {
        if let Some(ui) = ui_weak.upgrade() {
            refresh_rail_covers(&ui);
            crate::stage::warm_visible_banners(&ui, &rail_state);
            if ui.get_row_slide() {
                schedule_row_rest(&ui);
            }
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_search_edited(move |text| {
        if let Some(ui) = ui_weak.upgrade() {
            apply_search(&ui, &ui_state, &text);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_close_search(move || {
        if let Some(ui) = ui_weak.upgrade() {
            close_search(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    ui.on_step_filter(move |delta| {
        if let Some(ui) = ui_weak.upgrade() {
            shift_filter(&ui, delta);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_toggle_favorite(move || {
        if let Some(ui) = ui_weak.upgrade() {
            toggle_favorite(&ui, &ui_state);
        }
    });
}

#[cfg(test)]
mod tests;
