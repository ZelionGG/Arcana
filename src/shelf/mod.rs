use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use arcana::hidden_pin;
use arcana::import::{save_library, save_settings};
use arcana::model::{category_names, game_monogram, row_games, Game, HiddenRelock, LibraryFilter};

use crate::app_state::*;
use crate::stage::{cached_cover, preload_covers, sync_selection, window_viewport_bucket};
use crate::{GameCard, MainWindow, ShelfTile};

pub(crate) fn shift_filter(ui: &MainWindow, state: &Arc<Mutex<AppState>>, delta: i32) {
    if ui.get_mode() != MODE_SHELF || ui.get_hidden_pin_open() {
        return;
    }
    let count = 5 + state.lock().expect("library").categories.len() as i32;
    if count == 0 {
        return;
    }
    let mut index = ui.get_filter_index() + delta;
    if index < 0 {
        index = count - 1;
    }
    if index >= count {
        index = 0;
    }
    ui.invoke_pick_filter(index);
}

fn filter_from_index(index: i32, categories: &[String]) -> LibraryFilter {
    match index {
        1 => LibraryFilter::Favorites,
        2 => LibraryFilter::RecentlyPlayed,
        3 => LibraryFilter::Hidden,
        4 => LibraryFilter::Uncategorized,
        n if n >= 5 => categories
            .get((n - 5) as usize)
            .cloned()
            .map(LibraryFilter::Category)
            .unwrap_or(LibraryFilter::All),
        _ => LibraryFilter::All,
    }
}

fn apply_search(ui: &MainWindow, state: &Arc<Mutex<AppState>>, text: &str) {
    state.lock().expect("library").search = text.to_string();
    publish_gap(ui, state, SelectGap::First);
}

pub(crate) fn request_filter(ui: &MainWindow, state: &Arc<Mutex<AppState>>, index: i32) {
    if ui.get_hidden_pin_open() {
        return;
    }
    let categories = state.lock().expect("library").categories.clone();
    let target = filter_from_index(index, &categories);
    let (locked, leaving_hidden) = {
        let app = state.lock().expect("library");
        let locked = matches!(target, LibraryFilter::Hidden)
            && hidden_pin::view_locked(
                &app.settings.hidden_pin,
                app.settings.hidden_relock,
                app.hidden_unlocked,
                app.hidden_unlocked_at,
                Instant::now(),
            );
        let leaving_hidden =
            matches!(app.filter, LibraryFilter::Hidden) && !matches!(target, LibraryFilter::Hidden);
        (locked, leaving_hidden)
    };
    if locked {
        state.lock().expect("library").hidden_pin_pending = HiddenPinPending::EnterFilter(index);
        crate::hidden_lock::open_modal(ui, state);
        return;
    }
    apply_filter(ui, state, index);
    if leaving_hidden {
        let mut app = state.lock().expect("library");
        if app.settings.hidden_relock == HiddenRelock::LeaveHidden {
            app.hidden_unlocked = false;
            app.hidden_unlocked_at = None;
        }
    }
}

pub(crate) fn relock_hidden(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let on_hidden = {
        let mut app = state.lock().expect("library");
        if app.settings.hidden_pin.is_empty() {
            return;
        }
        app.hidden_unlocked = false;
        app.hidden_unlocked_at = None;
        matches!(app.filter, LibraryFilter::Hidden)
    };
    if on_hidden {
        apply_filter(ui, state, 0);
    }
}

pub(crate) fn apply_filter(ui: &MainWindow, state: &Arc<Mutex<AppState>>, index: i32) {
    let categories = state.lock().expect("library").categories.clone();
    {
        let mut app = state.lock().expect("library");
        app.filter = filter_from_index(index, &categories);
        app.search.clear();
        app.confirm_stop_for = None;
    }
    ui.set_confirm_stop(false);
    ui.set_search_open(false);
    ui.set_search_text(SharedString::new());
    ui.set_search_active(false);
    ui.set_filter_index(index);
    publish_gap(ui, state, SelectGap::First);
}

fn close_search(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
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

pub(crate) fn remember_selected_id(app: &mut AppState, id: &str) {
    if id.is_empty() || app.settings.last_selected_id == id {
        return;
    }
    app.settings.last_selected_id = id.to_string();
    let _ = save_settings(&app.settings_path, &app.settings);
}

pub(crate) fn publish(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    publish_gap(ui, state, SelectGap::Neighbor);
}

thread_local! {
    static SHELF_MODEL: RefCell<Option<Rc<VecModel<ShelfTile>>>> = const { RefCell::new(None) };
    static SHELF_GEN: Cell<u32> = const { Cell::new(0) };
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
    SHELF_MODEL.with(|slot| *slot.borrow_mut() = Some(model.clone()));
    ui.set_shelf(ModelRc::new(model));
}

fn retarget_shelf(new_cards: &[GameCard], new_selected: i32, stride: f32) {
    let Some(model) = SHELF_MODEL.with(|slot| slot.borrow().clone()) else {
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
    let Some(model) = SHELF_MODEL.with(|slot| slot.borrow().clone()) else {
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
    let Some(model) = SHELF_MODEL.with(|slot| slot.borrow().clone()) else {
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
    let generation = SHELF_GEN.with(|gen| {
        let next = gen.get().wrapping_add(1);
        gen.set(next);
        next
    });
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::from_millis(240), move || {
        if SHELF_GEN.with(|gen| gen.get()) != generation {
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
        SHELF_MODEL.with(|slot| *slot.borrow_mut() = Some(empty.clone()));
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

fn publish_gap(ui: &MainWindow, state: &Arc<Mutex<AppState>>, gap: SelectGap) {
    let scale = ui.window().scale_factor();
    let (bw, bh, pct) = window_viewport_bucket(ui);
    let (
        visible,
        selected,
        search_active,
        library_empty,
        filters,
        live_ids,
        loading_ids,
        old_ids,
        new_ids,
    ) = {
        let mut app = state.lock().expect("library");
        app.loader.set_viewport(bw, bh, pct);
        app.categories = category_names(&app.library.games);
        let old_ids = app.visible_ids.clone();
        let previous_id = app.visible_ids.get(app.selected).cloned();
        let visible: Vec<Game> =
            row_games(&app.library.games, &app.filter, &app.search, now_unix())
                .into_iter()
                .cloned()
                .collect();
        app.selected = place_selection(app.selected, &visible, previous_id.as_deref(), gap);
        let new_ids: Vec<String> = visible.iter().map(|game| game.id.clone()).collect();
        app.visible_ids = new_ids.clone();
        let live_ids: HashSet<String> = app.live.keys().cloned().collect();
        let loading_ids = app.loading_art.clone();
        let filters: Vec<SharedString> = app
            .categories
            .iter()
            .map(|name| name.as_str().into())
            .collect();
        (
            visible,
            app.selected as i32,
            !app.search.trim().is_empty(),
            app.library.games.is_empty(),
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
    let animate = ui.get_row_seen() && old_ids != new_ids;
    if animate {
        let sliding = ui.get_row_slide() && SHELF_MODEL.with(|slot| slot.borrow().is_some());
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
    ui.set_row_seen(true);
    sync_selection(ui, state, false);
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
    }
}

pub(crate) fn toggle_favorite(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    if ui.get_mode() != MODE_SHELF || ui.get_draft_stage() {
        return;
    }
    let leave = {
        let mut app = state.lock().expect("library");
        let Some(id) = app.visible_ids.get(app.selected).cloned() else {
            return;
        };
        let still_favorite = {
            let Some(game) = app.library.games.iter_mut().find(|game| game.id == id) else {
                return;
            };
            game.favorite = !game.favorite;
            game.favorite
        };
        let leave = matches!(app.filter, LibraryFilter::Favorites) && !still_favorite;
        if leave {
            app.confirm_stop_for = None;
        }
        let _ = save_library(&app.library_path, &app.library);
        leave
    };
    publish(ui, state);
    if !leave {
        ui.invoke_play_heart();
    }
}

pub(crate) fn refresh_card_running(ui: &MainWindow, state: &AppState, game_id: &str) {
    let Some(row) = state.visible_ids.iter().position(|vid| vid == game_id) else {
        return;
    };
    let Some(game) = state.library.games.iter().find(|g| g.id == game_id) else {
        return;
    };
    let running = state.live.contains_key(game_id);
    let loading = state.loading_art.contains(game_id);
    let scale = ui.window().scale_factor();
    let cards_model = ui.get_cards();
    if row < cards_model.row_count() {
        cards_model.set_row_data(row, card_from(game, running, loading, scale));
        if row == state.selected {
            ui.invoke_sync_shown_card();
        }
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_select(move |index| {
        let mut state = ui_state.lock().expect("library");
        let len = state.visible_ids.len() as i32;
        if len == 0 {
            return;
        }
        let next = index.clamp(0, len - 1) as usize;
        if next == state.selected {
            drop(state);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_scroll_target(0.0);
            }
            return;
        }
        state.selected = next;
        state.confirm_stop_for = None;
        if let Some(id) = state.visible_ids.get(next).cloned() {
            remember_selected_id(&mut state, &id);
        }
        let selected = state.selected as i32;
        drop(state);
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_confirm_stop(false);
            ui.set_selected(selected);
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
    ui.on_shelf_bumped(move || {
        if let Some(ui) = ui_weak.upgrade() {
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

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_step_filter(move |delta| {
        if let Some(ui) = ui_weak.upgrade() {
            shift_filter(&ui, &ui_state, delta);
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
