use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use arcana::import::{self, save_library};
use arcana::model::{game_monogram, Game, LibraryFilter};
use arcana::paths;
use arcana::wallpaper::CurrentArtPaths;

use crate::app_state::*;
use crate::shelf::{publish, remember_selected_id};
use crate::stage::{apply_play_accent, invalidate_game_caches, set_hero_smooth, spawn_wallpapers};
use crate::{GameCard, MainWindow, SteamOption};

thread_local! {
    static STEAM_ICONS: RefCell<Vec<(String, slint::Image)>> = RefCell::new(Vec::new());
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

pub(crate) fn open_add_panel(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    crate::art_panel::purge_visuals_ram(ui, state);
    let (has_key, placeholder, lang) = {
        let mut app = state.lock().expect("library");
        let has_key = !app.settings.steamgriddb_api_key.trim().is_empty();
        let lang = app.lang;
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
            art_query_linked: false,
            art_query_searched: String::new(),
            art_query_mirroring: false,
        });
        (has_key, placeholder, lang)
    };

    ui.set_new_title(SharedString::new());
    ui.set_new_path(SharedString::new());
    ui.set_add_sources(string_model(&source_labels(lang)));
    reset_steam_picker(ui, state);
    ui.set_add_status(SharedString::new());
    ui.set_add_busy(state.lock().expect("library").install.is_some());
    ui.set_add_source(0);
    ui.set_add_runtime_index(0);
    ui.set_runtime_names(string_model(&runtime_labels(lang)));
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
        loading: false,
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
    ui.set_mode(MODE_ADD);
}

fn linked_art_query(linked: bool, next_title: &str, query: &str) -> Option<String> {
    let next = next_title.trim();
    if !linked || next.is_empty() || next == query.trim() {
        None
    } else {
        Some(next.to_string())
    }
}

fn title_blur_searches(query: &str, last_searched: &str) -> bool {
    let query = query.trim();
    !query.is_empty() && query != last_searched.trim()
}

fn set_art_query_quietly(ui: &MainWindow, state: &Arc<Mutex<AppState>>, query: &str, link: bool) {
    {
        let mut app = state.lock().expect("library");
        if let Some(session) = app.visuals.as_mut() {
            session.art_query_mirroring = true;
        }
    }
    ui.set_art_query(query.into());
    {
        let mut app = state.lock().expect("library");
        if let Some(session) = app.visuals.as_mut() {
            session.art_query_mirroring = false;
            if link {
                session.art_query_linked = true;
            }
        }
    }
}

pub(crate) fn handle_edit_new_title(ui: &MainWindow, state: &Arc<Mutex<AppState>>, text: &str) {
    ui.set_new_title(text.into());
    let trimmed = text.trim();
    let (fallback, linked, query) = {
        let app = state.lock().expect("library");
        let fallback = if app.lang == "fr" {
            "Nouveau jeu"
        } else {
            "New game"
        };
        let linked = app
            .visuals
            .as_ref()
            .is_some_and(|session| session.art_query_linked);
        (fallback, linked, ui.get_art_query().to_string())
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
    if let Some(next) = linked_art_query(linked, text, &query) {
        set_art_query_quietly(ui, state, &next, false);
    }
}

pub(crate) fn handle_edit_art_query(state: &Arc<Mutex<AppState>>) {
    let mut app = state.lock().expect("library");
    let Some(session) = app.visuals.as_mut() else {
        return;
    };
    if session.art_query_mirroring {
        return;
    }
    session.art_query_linked = false;
}

pub(crate) fn handle_title_blur(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let query = ui.get_art_query().to_string();
    let last = state
        .lock()
        .expect("library")
        .visuals
        .as_ref()
        .map(|session| session.art_query_searched.clone())
        .unwrap_or_default();
    if title_blur_searches(&query, &last) {
        crate::art_panel::start_art_search(ui, state, query.trim().to_string());
    }
}

fn source_labels(lang: &str) -> Vec<String> {
    let mut labels = vec![
        if lang == "fr" {
            "Exécutable Windows".to_string()
        } else {
            "Windows executable".to_string()
        },
        if lang == "fr" {
            "Jeu Linux".to_string()
        } else {
            "Linux game".to_string()
        },
        "Steam".to_string(),
    ];
    for client in arcana::stores::clients() {
        labels.push(client.title.to_string());
    }
    labels
}

fn pop_char(text: &mut String) {
    let mut chars = text.chars();
    chars.next_back();
    let keep = chars.as_str().len();
    text.truncate(keep);
}

fn typed_char(key: &str) -> Option<char> {
    let mut chars = key.chars();
    let ch = chars.next()?;
    if chars.next().is_some() || ch.is_control() || ('\u{E000}'..='\u{F8FF}').contains(&ch) {
        return None;
    }
    Some(ch)
}

fn steam_icon(path: Option<&std::path::Path>) -> (slint::Image, bool) {
    let Some(path) = path else {
        return (slint::Image::default(), false);
    };
    let key = path.to_string_lossy().into_owned();
    let cached = STEAM_ICONS.with(|icons| {
        icons
            .borrow()
            .iter()
            .find(|(cached, _)| cached == &key)
            .map(|(_, image)| image.clone())
    });
    if let Some(image) = cached {
        return (image, true);
    }
    let Ok(image) = slint::Image::load_from_path(path) else {
        return (slint::Image::default(), false);
    };
    STEAM_ICONS.with(|icons| icons.borrow_mut().push((key, image.clone())));
    (image, true)
}

fn steam_options(picks: &SteamPicks) -> Vec<SteamOption> {
    picks
        .shown
        .iter()
        .map(|index| {
            let row = &picks.games[*index];
            let (icon, has_icon) = steam_icon(row.icon.as_deref());
            SteamOption {
                name: row.name.clone().into(),
                mark: row.mark.clone().into(),
                icon,
                has_icon,
            }
        })
        .collect()
}

fn steam_highlight(picks: &SteamPicks) -> i32 {
    let Some(chosen) = picks.chosen else {
        return 0;
    };
    picks
        .shown
        .iter()
        .position(|slot| *slot == chosen)
        .unwrap_or(0) as i32
}

fn publish_steam(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let (options, highlight, filter, empty) = {
        let picks = &state.lock().expect("library").steam_picks;
        (
            steam_options(picks),
            steam_highlight(picks),
            picks.filter.clone(),
            picks.games.is_empty(),
        )
    };
    ui.set_steam_filter(filter.into());
    ui.set_steam_options(ModelRc::new(VecModel::from(options)));
    ui.set_steam_highlight(highlight);
    ui.set_steam_empty(empty);
}

fn clear_steam_choice(ui: &MainWindow) {
    ui.set_steam_chosen_name(SharedString::new());
    ui.set_steam_chosen_mark(SharedString::new());
    ui.set_steam_chosen_icon(slint::Image::default());
    ui.set_steam_chosen_has_icon(false);
}

fn reset_steam_picker(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    state.lock().expect("library").steam_picks = SteamPicks::default();
    STEAM_ICONS.with(|icons| icons.borrow_mut().clear());
    publish_steam(ui, state);
    clear_steam_choice(ui);
}

fn load_steam_games(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let roots = arcana::steam_library::steam_roots();
    let games = arcana::steam_library::installed_games(&roots);
    let rows = games
        .into_iter()
        .map(|game| SteamRow {
            mark: game_monogram(&game.name),
            icon: arcana::steam_library::library_icon(&game.app_id, &roots),
            app_id: game.app_id,
            name: game.name,
        })
        .collect::<Vec<_>>();
    {
        let mut app = state.lock().expect("library");
        let picks = &mut app.steam_picks;
        picks.shown = (0..rows.len()).collect();
        picks.games = rows;
        picks.chosen = None;
        picks.filter.clear();
    }
    STEAM_ICONS.with(|icons| icons.borrow_mut().clear());
    publish_steam(ui, state);
    clear_steam_choice(ui);
}

pub(crate) fn apply_add_source(ui: &MainWindow, state: &Arc<Mutex<AppState>>, source: i32) {
    let locked_source = state
        .lock()
        .expect("library")
        .install
        .as_ref()
        .map(|slot| slot.source);
    if let Some(locked_source) = locked_source {
        if source != locked_source {
            ui.set_add_source(locked_source);
        }
        return;
    }
    if source == 2 {
        load_steam_games(ui, state);
        return;
    }
    if source >= 3 {
        let Some(client) = arcana::stores::client_at((source - 3) as usize) else {
            return;
        };
        ui.set_new_path(SharedString::new());
        if ui.get_new_title().trim().is_empty() {
            handle_edit_new_title(ui, state, client.title);
        }
        set_art_query_quietly(ui, state, client.title, true);
        crate::art_panel::set_art_hint(state, None, client.title);
        crate::art_panel::start_art_search(ui, state, client.title.to_string());
        return;
    }
    crate::art_panel::set_art_hint(state, None, "");
}

fn refill_steam(picks: &mut SteamPicks) {
    let needle = picks.filter.trim().to_lowercase();
    picks.shown = picks
        .games
        .iter()
        .enumerate()
        .filter(|(_, game)| needle.is_empty() || game.name.to_lowercase().contains(&needle))
        .map(|(index, _)| index)
        .collect();
}

pub(crate) fn type_steam_key(ui: &MainWindow, state: &Arc<Mutex<AppState>>, key: &str) {
    {
        let mut app = state.lock().expect("library");
        let picks = &mut app.steam_picks;
        if key == "\u{8}" {
            pop_char(&mut picks.filter);
        } else if let Some(ch) = typed_char(key) {
            picks.filter.push(ch);
        } else {
            return;
        }
        refill_steam(picks);
    }
    publish_steam(ui, state);
}

pub(crate) fn open_steam_menu(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    {
        let mut app = state.lock().expect("library");
        let picks = &mut app.steam_picks;
        picks.filter.clear();
        picks.shown = (0..picks.games.len()).collect();
    }
    publish_steam(ui, state);
}

pub(crate) fn pick_steam_game(ui: &MainWindow, state: &Arc<Mutex<AppState>>, index: i32) {
    if index < 0 {
        return;
    }
    let row = {
        let mut app = state.lock().expect("library");
        let picks = &mut app.steam_picks;
        let Some(slot) = picks.shown.get(index as usize).copied() else {
            return;
        };
        picks.chosen = Some(slot);
        picks.games[slot].clone()
    };
    let (icon, has_icon) = steam_icon(row.icon.as_deref());
    ui.set_steam_chosen_name(row.name.clone().into());
    ui.set_steam_chosen_mark(row.mark.into());
    ui.set_steam_chosen_icon(icon);
    ui.set_steam_chosen_has_icon(has_icon);
    if ui.get_new_title().trim().is_empty() {
        handle_edit_new_title(ui, state, &row.name);
    }
    set_art_query_quietly(ui, state, &row.name, true);
    crate::art_panel::set_art_hint(state, Some(row.app_id), &row.name);
    crate::art_panel::start_art_search(ui, state, row.name);
}

pub(crate) fn cancel_add(state: &Arc<Mutex<AppState>>) {
    let _ = crate::install_client::cancel_install(state);
}

pub(crate) fn confirm_add(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    if state.lock().expect("library").install.is_some() {
        return;
    }
    let source = window.get_add_source();
    if source <= 0 {
        confirm_exe(ui, state);
    } else if source == 1 {
        confirm_linux(ui, state);
    } else if source == 2 {
        confirm_steam(ui, state);
    } else {
        crate::install_client::confirm_client(ui, state, source);
    }
}

fn confirm_linux(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let path = window.get_new_path().to_string();
    if path.is_empty() {
        window.set_notice(NOTICE_NEED_FILE);
        return;
    }
    let title = window.get_new_title().to_string();
    let runtime = runtime_at(window.get_add_runtime_index());
    let game = {
        let app = state.lock().expect("library");
        import::new_linux_game(
            &title,
            std::path::Path::new(&path),
            runtime,
            &app.library.ids(),
        )
    };
    commit_new_game(ui, state, game);
}

pub(crate) fn runtime_labels(lang: &str) -> Vec<String> {
    let disabled = if lang == "fr" {
        "Désactivé"
    } else {
        "Disabled"
    };
    vec![
        "SteamRT4".to_string(),
        "Sniper".to_string(),
        "Soldier".to_string(),
        "Scout".to_string(),
        disabled.to_string(),
    ]
}

pub(crate) fn runtime_at(index: i32) -> &'static str {
    arcana::model::linux_runtimes()
        .get(index.max(0) as usize)
        .copied()
        .unwrap_or("umu-steamrt4")
}

pub(crate) fn runtime_index(value: &str) -> i32 {
    arcana::model::linux_runtimes()
        .iter()
        .position(|item| *item == value)
        .unwrap_or(0) as i32
}

fn confirm_exe(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let path = window.get_new_path().to_string();
    if path.is_empty() {
        window.set_notice(NOTICE_NEED_FILE);
        return;
    }
    let title = window.get_new_title().to_string();
    let game = {
        let app = state.lock().expect("library");
        import::new_game(
            &title,
            std::path::Path::new(&path),
            &paths::effective_prefix_root(&app.settings.default_prefix),
            &app.library.ids(),
        )
    };
    if let Err(error) = std::fs::create_dir_all(&game.prefix) {
        eprintln!("{error}");
        window.set_notice(NOTICE_PREFIX);
        return;
    }
    commit_new_game(ui, state, game);
}

fn confirm_steam(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let row = {
        let picks = &state.lock().expect("library").steam_picks;
        picks.chosen.and_then(|slot| picks.games.get(slot).cloned())
    };
    let Some(row) = row else {
        window.set_notice(NOTICE_NEED_STEAM);
        return;
    };
    let app_id = row.app_id;
    let name = row.name;
    let typed = window.get_new_title().to_string();
    let title = if typed.trim().is_empty() { name } else { typed };
    let game = {
        let app = state.lock().expect("library");
        if import::steam_taken(&app.library.games, &app_id) {
            window.set_notice(NOTICE_DUPLICATE);
            return;
        }
        import::new_steam_game(&title, &app_id, &app.library.ids())
    };
    commit_new_game(ui, state, game);
}

pub(crate) fn commit_new_game(
    ui: &slint::Weak<MainWindow>,
    state: &Arc<Mutex<AppState>>,
    mut game: Game,
) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let session_opt = state.lock().expect("library").visuals.take();
    let artwork = paths::artwork_dir();
    let deferred = if let Some(session) = session_opt {
        crate::art_panel::commit_slot_decisions(
            &mut game,
            session.decisions,
            session.settled_hd,
            &artwork,
        )
    } else {
        Vec::new()
    };
    let new_id = game.id.clone();

    {
        let mut app = state.lock().expect("library");
        if game.kind == arcana::model::GameKind::Umu || game.kind == arcana::model::GameKind::Native
        {
            game.gamemode = app.settings.default_gamemode;
            game.mangohud = app.settings.default_mangohud;
            game.gamescope = app.settings.default_gamescope;
        }
        if app.settings.auto_create_shortcuts
            && (game.kind == arcana::model::GameKind::Umu
                || game.kind == arcana::model::GameKind::Native)
        {
            if let Ok(exe) = std::env::current_exe() {
                let _ = import::write_shortcut(&game, &paths::applications_dir(), &exe);
            }
        }
        app.library.games.push(game);
        app.filter = LibraryFilter::All;
        app.selected = app.library.games.len().saturating_sub(1);
        remember_selected_id(&mut app, &new_id);
        let _ = save_library(&app.library_path, &app.library);
    }
    invalidate_game_caches(&new_id, &[]);
    crate::art_panel::purge_visuals_ram(&window, state);
    window.set_draft_stage(false);
    window.set_filter_index(0);
    window.set_mode(MODE_SHELF);
    window.set_notice(0);
    window.set_add_busy(false);
    window.set_add_status(SharedString::new());
    publish(&window, state);
    crate::art_panel::spawn_deferred_saves(ui.clone(), state.clone(), new_id, deferred);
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
    ui.on_confirm_add(move || confirm_add(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_add_source(move |source| {
        if let Some(ui) = ui_weak.upgrade() {
            apply_add_source(&ui, &ui_state, source);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_type_steam(move |key| {
        if let Some(ui) = ui_weak.upgrade() {
            type_steam_key(&ui, &ui_state, key.as_str());
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_open_steam_menu(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_steam_menu(&ui, &ui_state);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_steam(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            pick_steam_game(&ui, &ui_state, index);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_cancel_add(move || {
        cancel_add(&ui_state);
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_add_status(SharedString::new());
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_edit_new_title(move |text| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_edit_new_title(&ui, &ui_state, text.as_str());
        }
    });

    let ui_state = state.clone();
    ui.on_edit_art_query(move |_text| {
        handle_edit_art_query(&ui_state);
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_blur_new_title(move || {
        if let Some(ui) = ui_weak.upgrade() {
            handle_title_blur(&ui, &ui_state);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_exe(move || {
        let linux = ui_weak.upgrade().is_some_and(|ui| ui.get_add_source() == 1);
        let mut dialog = rfd::FileDialog::new();
        if !linux {
            dialog = dialog
                .add_filter("Windows", &["exe"])
                .add_filter("Tous les fichiers", &["*"]);
        }
        let file = dialog.pick_file();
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
        if ui.get_new_title().trim().is_empty() && !stem.is_empty() {
            handle_edit_new_title(&ui, &ui_state, &stem);
        }
        let query_was_empty = ui.get_art_query().trim().is_empty();
        let query = if query_was_empty {
            if !ui.get_new_title().trim().is_empty() {
                ui.get_new_title().trim().to_string()
            } else {
                stem
            }
        } else {
            ui.get_art_query().to_string()
        };
        if query_was_empty && !query.trim().is_empty() {
            set_art_query_quietly(&ui, &ui_state, query.trim(), true);
        }
        if !query.trim().is_empty() {
            crate::art_panel::start_art_search(&ui, &ui_state, query.trim().to_string());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{linked_art_query, title_blur_searches};

    #[test]
    fn linked_art_query_follows_a_title_until_it_is_edited() {
        assert_eq!(
            linked_art_query(true, " Baldur ", "setup").as_deref(),
            Some("Baldur")
        );
        assert_eq!(linked_art_query(true, "  ", "setup"), None);
        assert_eq!(linked_art_query(false, "Baldur", "custom"), None);
        assert_eq!(linked_art_query(true, "setup", " setup "), None);
    }

    #[test]
    fn title_blur_searches_only_when_the_query_changed() {
        assert!(title_blur_searches("Baldur", "setup"));
        assert!(!title_blur_searches("setup", "setup"));
        assert!(!title_blur_searches("  ", "setup"));
        assert!(!title_blur_searches(" Baldur ", "Baldur"));
    }
}
