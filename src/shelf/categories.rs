use super::*;
use crate::{Categories, CategoryAction, CategoryGame, CategoryRow, CategoryView, SettingsBridge};
use arcana::model::{fold_search, StartupCategory, FIXED_FILTER_COUNT};
use std::cell::RefCell;

struct Category {
    original: Option<String>,
    name: String,
    pinned: bool,
    members: HashSet<String>,
}

#[derive(Default)]
struct Draft {
    rows: Vec<Category>,
    view: CategoryView,
    favorite_changes: HashSet<String>,
    hidden_changes: HashSet<String>,
    selected: Option<usize>,
    query: String,
    game_query: String,
    removed: HashSet<String>,
}

impl Draft {
    fn open(state: &AppState) -> Self {
        let shelf = state.ui();
        let app = state.shared();
        let mut rows: Vec<_> = shelf
            .categories
            .iter()
            .map(|name| Category {
                original: Some(name.clone()),
                name: name.clone(),
                pinned: app.settings.pinned_categories.contains(name),
                members: HashSet::new(),
            })
            .collect();
        for game in app
            .library
            .games
            .iter()
            .filter(|g| !app.settings.filter_visibility.hidden_enabled || !g.hidden)
        {
            for name in &game.categories {
                if let Ok(i) = shelf.categories.binary_search(name) {
                    rows[i].members.insert(game.id.clone());
                }
            }
        }
        let selected = match &shelf.filter {
            LibraryFilter::Category(name) => shelf.categories.binary_search(name).ok(),
            _ => None,
        };
        Self {
            rows,
            selected,
            ..Self::default()
        }
    }

    fn leave_hidden(&mut self, ui: &MainWindow, state: &AppState) {
        if self.view == CategoryView::Hidden {
            self.game_query.clear();
            let relock = state.shared().settings.hidden_relock == HiddenRelock::LeaveHidden;
            if relock && state.ui().filter != LibraryFilter::Hidden {
                relock_hidden(ui, state);
            }
        }
    }

    fn show(&self, ui: &MainWindow, state: &AppState, refresh_games: bool) {
        let bridge = ui.global::<Categories>();
        let mut rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| fold_search(&r.name).contains(&self.query))
            .map(|(i, r)| CategoryRow {
                name: r.name.as_str().into(),
                index: i as i32,
                pinned: r.pinned,
                count: r.members.difference(&self.hidden_changes).count() as i32,
            })
            .collect();
        rows.sort_by_cached_key(|r| (!r.pinned, fold_search(&r.name)));
        bridge.set_rows(ModelRc::new(VecModel::from(rows)));
        bridge.set_view(self.view);
        bridge.set_selected(self.selected.map_or(-1, |i| i as i32));
        let current = self.selected.map(|i| &self.rows[i]);
        bridge.set_name(current.map_or("", |r| r.name.as_str()).into());
        bridge.set_pinned(current.is_some_and(|r| r.pinned));
        let mut games = Vec::new();
        if ui.get_mode() == AppMode::CategoryManager {
            let locked = hidden_locked(state);
            bridge.set_locked(locked);
            let app = state.shared();
            let assigned: HashSet<_> = self.rows.iter().flat_map(|r| &r.members).collect();
            let (mut favorites, mut hidden, mut uncategorized) = (0, 0, 0);
            for game in &app.library.games {
                let was_hidden = app.settings.filter_visibility.hidden_enabled && game.hidden;
                let hide = was_hidden ^ self.hidden_changes.contains(&game.id);
                let favorite = game.favorite ^ self.favorite_changes.contains(&game.id);
                // A pending unhide must not expose a protected title outside Hidden.
                let visible = !was_hidden && !hide;
                let unassigned = visible && !assigned.contains(&game.id);
                favorites += i32::from(visible && favorite);
                hidden += i32::from(!locked && hide);
                uncategorized += i32::from(unassigned);
                if !refresh_games {
                    continue;
                }
                let checked = match self.view {
                    CategoryView::Hidden if !locked => hide,
                    CategoryView::Favorites if visible => favorite,
                    CategoryView::Uncategorized if unassigned => false,
                    CategoryView::Custom if visible => {
                        current.is_some_and(|r| r.members.contains(&game.id))
                    }
                    _ => continue,
                };
                if !self.game_query.is_empty()
                    && !fold_search(&game.title).contains(&self.game_query)
                {
                    continue;
                }
                games.push(CategoryGame {
                    id: game.id.as_str().into(),
                    title: game.title.as_str().into(),
                    checked,
                    cover_path: game.cover.as_str().into(),
                    initial: game_monogram(&game.title).into(),
                });
            }
            bridge.set_favorites(favorites);
            bridge.set_hidden(hidden);
            bridge.set_uncategorized(uncategorized);
            games.sort_by_cached_key(|game| fold_search(&game.title));
        }
        if refresh_games {
            bridge.set_games(ModelRc::new(VecModel::from(games)));
        }
    }

    fn renamed(&self, old: &str) -> Option<String> {
        self.rows
            .iter()
            .find(|r| r.original.as_deref() == Some(old))
            .map(|r| r.name.clone())
    }

    fn updated_startup(&self, selected: StartupCategory) -> StartupCategory {
        match selected {
            StartupCategory::Category(old) => self
                .renamed(&old)
                .map_or(StartupCategory::All, StartupCategory::Category),
            other => other,
        }
    }

    fn save(&self, ui: &MainWindow, state: &AppState) -> bool {
        let mut app = state.shared();
        let hidden_enabled = app.settings.filter_visibility.hidden_enabled;
        let mut edited = app.library.clone();
        for game in &mut edited.games {
            game.categories.retain(|name| !self.removed.contains(name));
            for name in &mut game.categories {
                if let Some(row) = self.rows.iter().find(|r| r.original.as_ref() == Some(name)) {
                    *name = row.name.clone();
                }
            }
            if !hidden_enabled || !game.hidden {
                game.categories.retain(|name| {
                    self.rows
                        .iter()
                        .any(|r| &r.name == name && r.members.contains(&game.id))
                });
                for row in &self.rows {
                    if row.members.contains(&game.id) && !game.categories.contains(&row.name) {
                        game.categories.push(row.name.clone());
                    }
                }
            }
            if self.favorite_changes.contains(&game.id) {
                game.favorite = !game.favorite;
            }
            if hidden_enabled && self.hidden_changes.contains(&game.id) {
                game.hidden = !game.hidden;
            }
        }
        let result = arcana::import::commit_categories(
            app.library_path.parent().unwrap(),
            &app.saved_library,
            &edited,
            |library| {
                let names = category_names(&library.games);
                let mut settings = app.settings.clone();
                settings.empty_categories = self
                    .rows
                    .iter()
                    .filter(|r| !names.contains(&r.name))
                    .map(|r| r.name.clone())
                    .collect();
                settings.pinned_categories = self
                    .rows
                    .iter()
                    .filter(|r| r.pinned)
                    .map(|r| r.name.clone())
                    .collect();
                settings.startup_category = self.updated_startup(settings.startup_category);
                settings
            },
        );
        let (library, settings) = match result {
            Ok(saved) => saved,
            Err(error) => {
                eprintln!("{error}");
                set_notice(ui, crate::NoticeKind::Save, None);
                return false;
            }
        };
        app.saved_library = library.clone();
        app.library = library;
        app.settings = settings;
        drop(app);
        let mut shelf = state.ui_mut();
        if let LibraryFilter::Category(old) = &shelf.filter {
            shelf.filter = self
                .renamed(old)
                .map_or(LibraryFilter::All, LibraryFilter::Category);
            if shelf.filter == LibraryFilter::All {
                ui.set_filter_index(0);
            }
        }
        true
    }
}

fn hidden_locked(state: &AppState) -> bool {
    let shelf = state.ui();
    let app = state.shared();
    hidden_pin::view_locked(
        &app.settings.hidden_pin,
        app.settings.hidden_relock,
        shelf.hidden_unlocked,
        shelf.hidden_unlocked_at,
        Instant::now(),
    )
}

fn thumbnail(path: SharedString, edge: i32) -> slint::Image {
    let edge = edge.max(1) as u32;
    let (cover, found) = cached_cover(&path, edge as f32 / 44.0);
    if !found {
        return slint::Image::default();
    }
    // Filter the shelf tile at physical display size before Slint samples it.
    let Some(pixels) = cover.to_rgba8_premultiplied() else {
        return cover;
    };
    let Some(source) = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
        pixels.width(),
        pixels.height(),
        pixels.as_bytes(),
    ) else {
        return cover;
    };
    let small =
        image::imageops::resize(&source, edge, edge, image::imageops::FilterType::CatmullRom);
    slint::Image::from_rgba8_premultiplied(slint::SharedPixelBuffer::clone_from_slice(
        small.as_raw(),
        edge,
        edge,
    ))
}

pub(super) fn attach(ui: &MainWindow, state: &AppState) {
    ui.global::<Categories>().on_thumbnail(thumbnail);
    let draft = RefCell::new(Draft::default());
    let state = state.clone();
    let weak = ui.as_weak();
    ui.global::<Categories>()
        .on_act(move |action, index, value| {
            let Some(ui) = weak.upgrade() else { return };
            let bridge = ui.global::<Categories>();
            let mut draft = draft.borrow_mut();
            use CategoryAction::*;
            if ui.global::<HiddenPinBridge>().get_open() {
                return;
            }
            if draft.view == CategoryView::Hidden && hidden_locked(&state) {
                draft.view = CategoryView::Favorites;
                draft.game_query.clear();
                draft.show(&ui, &state, true);
                return;
            }
            match action {
                Open => {
                    *draft = Draft::open(&state);
                    bridge.set_invalid(false);
                    ui.set_mode(AppMode::Categories);
                }
                Pick => {
                    ui.set_mode(AppMode::Shelf);
                    request_filter(&ui, &state, FIXED_FILTER_COUNT + index);
                    return;
                }
                Manage => {
                    bridge.set_from_settings(ui.get_mode() == AppMode::Settings);
                    if ui.get_mode() != AppMode::Categories {
                        *draft = Draft::open(&state);
                        bridge.set_invalid(false);
                    }
                    if ui.get_mode() == AppMode::GameMenu {
                        if !draft
                            .selected
                            .is_some_and(|i| draft.rows[i].members.contains(value.as_str()))
                        {
                            draft.selected = draft
                                .rows
                                .iter()
                                .position(|row| row.members.contains(value.as_str()));
                        }
                    }
                    draft.query.clear();
                    if draft.selected.is_none() {
                        if draft.rows.is_empty() {
                            draft.view = CategoryView::Favorites;
                        } else {
                            draft.selected = Some(0);
                        }
                    }
                    ui.set_mode(AppMode::CategoryManager);
                }
                Search => draft.query = fold_search(value.trim()),
                SearchGames => draft.game_query = fold_search(value.trim()),
                Favorites | Hidden | Uncategorized => {
                    if action == Hidden && !state.shared().settings.filter_visibility.hidden_enabled
                    {
                        return;
                    }
                    if action == Hidden && hidden_locked(&state) {
                        state.ui_mut().hidden_pin_pending = HiddenPinPending::ManageHidden;
                        crate::hidden_lock::open_modal(&ui, &state);
                        return;
                    }
                    if action != Hidden {
                        draft.leave_hidden(&ui, &state);
                    }
                    draft.selected = None;
                    draft.view = match action {
                        Favorites => CategoryView::Favorites,
                        Hidden => CategoryView::Hidden,
                        _ => CategoryView::Uncategorized,
                    };
                }
                Relock => {}
                Select => {
                    draft.leave_hidden(&ui, &state);
                    draft.view = CategoryView::Custom;
                    draft.selected = Some(index as usize);
                }
                Create | Rename => {
                    let name = value.trim();
                    let invalid = name.is_empty()
                        || name.contains(',')
                        || draft.rows.iter().enumerate().any(|(i, r)| {
                            (action == Create || Some(i) != draft.selected) && r.name == name
                        });
                    bridge.set_invalid(invalid);
                    if invalid {
                        return;
                    }
                    draft.query.clear();
                    if action == Create {
                        draft.leave_hidden(&ui, &state);
                        draft.view = CategoryView::Custom;
                        draft.selected = Some(draft.rows.len());
                        draft.rows.push(Category {
                            original: None,
                            name: name.into(),
                            pinned: false,
                            members: HashSet::new(),
                        });
                    } else if let Some(i) = draft.selected {
                        draft.rows[i].name = name.into();
                    }
                }
                Toggle => {
                    let games = bridge.get_games();
                    let Some(mut game) = games.row_data(index as usize) else {
                        return;
                    };
                    if game.id != value {
                        return;
                    }
                    match draft.view {
                        CategoryView::Uncategorized => return,
                        CategoryView::Favorites | CategoryView::Hidden => {
                            let changes = if draft.view == CategoryView::Hidden {
                                &mut draft.hidden_changes
                            } else {
                                &mut draft.favorite_changes
                            };
                            if !changes.remove(value.as_str()) {
                                changes.insert(value.to_string());
                            }
                        }
                        CategoryView::Custom => {
                            let Some(i) = draft.selected else { return };
                            if game.checked {
                                draft.rows[i].members.remove(value.as_str());
                            } else {
                                draft.rows[i].members.insert(value.to_string());
                            }
                        }
                    }
                    game.checked = !game.checked;
                    games.set_row_data(index as usize, game);
                }
                Pin | Remove => {
                    let Some(i) = draft.selected else { return };
                    if action == Pin {
                        draft.rows[i].pinned = !draft.rows[i].pinned;
                    } else {
                        if let Some(name) = draft.rows.remove(i).original {
                            draft.removed.insert(name);
                        }
                        draft.selected = draft.rows.len().checked_sub(1).map(|last| last.min(i));
                        if draft.selected.is_none() {
                            draft.view = CategoryView::Favorites;
                        }
                    }
                }
                Save | Cancel => {
                    if action == Save && !draft.save(&ui, &state) {
                        return;
                    }
                    draft.leave_hidden(&ui, &state);
                    let from_settings = bridge.get_from_settings();
                    if action == Save {
                        let startup = from_settings.then(|| {
                            let index = ui.global::<SettingsBridge>().get_set_startup_category();
                            draft.updated_startup(StartupCategory::from_combo_index(
                                index,
                                &state.ui().categories,
                            ))
                        });
                        publish(&ui, &state);
                        if let Some(selected) = startup {
                            crate::settings::set_startup_categories(
                                &ui,
                                &state.ui().categories,
                                &selected,
                            );
                        }
                    }
                    *draft = Draft::default();
                    bridge.set_games(ModelRc::default());
                    bridge.set_hidden(0);
                    ui.set_mode(if from_settings {
                        AppMode::Settings
                    } else {
                        AppMode::Shelf
                    });
                    bridge.set_from_settings(false);
                    return;
                }
            }
            draft.show(&ui, &state, !matches!(action, Toggle | Search | Pin));
        });
}
