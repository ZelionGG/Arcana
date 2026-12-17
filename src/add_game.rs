use std::sync::atomic::Ordering;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use arcana::import;
use arcana::model::{game_monogram, Game, LibraryFilter};
use arcana::paths;
use arcana::wallpaper::CurrentArtPaths;

use crate::app_state::*;
use crate::shelf::{publish, remember_selected_id};
use crate::stage::{apply_play_accent, invalidate_game_caches, set_hero_smooth, spawn_wallpapers};
use crate::{
    AppMode, ArtBridge, GameCard, MainWindow, NoticeKind, SheetBridge, SteamOption, StoreBadge,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AddKind {
    Windows,
    Linux,
    Steam,
    EpicGame,
    EpicLauncher,
    Client(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AddForm {
    pub file: bool,
    pub runtime: bool,
    pub catalog: bool,
    pub catalog_epic: bool,
    pub installs: bool,
    pub badge: StoreBadge,
}

impl Default for AddForm {
    fn default() -> Self {
        Self {
            file: false,
            runtime: false,
            catalog: false,
            catalog_epic: false,
            installs: false,
            badge: StoreBadge::None,
        }
    }
}

pub(crate) fn catalog(client_count: usize) -> Vec<AddKind> {
    let mut kinds = vec![
        AddKind::Windows,
        AddKind::Linux,
        AddKind::Steam,
        AddKind::EpicGame,
        AddKind::EpicLauncher,
    ];
    kinds.extend((0..client_count).map(AddKind::Client));
    kinds
}

pub(crate) fn kind_at(order: &[AddKind], index: i32) -> Option<AddKind> {
    usize::try_from(index)
        .ok()
        .and_then(|index| order.get(index).copied())
}

pub(crate) fn add_form(kind: AddKind, epic_ready: bool) -> AddForm {
    match kind {
        AddKind::Windows => AddForm {
            file: true,
            ..AddForm::default()
        },
        AddKind::Linux => AddForm {
            file: true,
            runtime: true,
            ..AddForm::default()
        },
        AddKind::Steam => AddForm {
            catalog: true,
            badge: StoreBadge::Steam,
            ..AddForm::default()
        },
        AddKind::EpicGame => AddForm {
            catalog: true,
            catalog_epic: true,
            badge: StoreBadge::Epic,
            ..AddForm::default()
        },
        AddKind::EpicLauncher => AddForm {
            installs: !epic_ready,
            ..AddForm::default()
        },
        AddKind::Client(_) => AddForm {
            installs: true,
            ..AddForm::default()
        },
    }
}

fn current_kind(source: i32) -> Option<AddKind> {
    kind_at(&catalog(arcana::stores::clients().len()), source)
}

fn publish_add_form(ui: &MainWindow, source: i32) {
    let kind = current_kind(source);
    let epic_ready = matches!(kind, Some(AddKind::EpicLauncher)) && arcana::epic::handler_present();
    let form = kind
        .map(|kind| add_form(kind, epic_ready))
        .unwrap_or_default();
    let sheet = ui.global::<SheetBridge>();
    sheet.set_add_file(form.file);
    sheet.set_add_runtime(form.runtime);
    sheet.set_add_catalog(form.catalog);
    sheet.set_add_catalog_epic(form.catalog_epic);
    sheet.set_add_installs(form.installs);
}

pub(crate) fn client_of(source: i32) -> Option<&'static arcana::stores::StoreClient> {
    match current_kind(source) {
        Some(AddKind::Client(index)) => arcana::stores::client_at(index),
        _ => None,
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

pub(crate) fn open_add_panel(ui: &MainWindow, state: &AppState) {
    crate::art_panel::purge_visuals_ram(ui, state);
    let (has_key, placeholder, lang, busy) = {
        let app = state.shared();
        let has_key = !app.settings.steamgriddb_api_key.trim().is_empty();
        let lang = app.lang;
        let placeholder = if lang == "fr" {
            "Nouveau jeu"
        } else {
            "New game"
        };
        (has_key, placeholder, lang, app.install.is_some())
    };
    state.ui_mut().visuals = Some(VisualsSession {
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

    ui.global::<SheetBridge>()
        .set_new_title(SharedString::new());
    ui.global::<SheetBridge>().set_new_path(SharedString::new());
    ui.global::<SheetBridge>()
        .set_add_sources(string_model(&source_labels(lang)));
    reset_steam_picker(ui, state);
    ui.global::<SheetBridge>()
        .set_add_status(SharedString::new());
    ui.global::<SheetBridge>().set_add_busy(busy);
    ui.global::<SheetBridge>().set_add_source(0);
    publish_add_form(ui, 0);
    ui.global::<SheetBridge>().set_add_runtime_index(0);
    ui.global::<SheetBridge>()
        .set_add_game_arguments(SharedString::new());
    ui.global::<SheetBridge>()
        .set_runtime_names(string_model(&runtime_labels(lang)));
    ui.global::<ArtBridge>().set_query(SharedString::new());
    let art = ui.global::<ArtBridge>();
    art.set_tab(crate::ArtTab::Tile);
    art.set_source_filter(0);
    art.set_choice_mode(crate::ArtChoiceMode::Auto);
    art.set_has_sgdb_key(has_key);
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
        store_badge: StoreBadge::None,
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
    set_notice(ui, NoticeKind::None, None);
    ui.set_mode(AppMode::Add);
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

fn set_art_query_quietly(ui: &MainWindow, state: &AppState, query: &str, link: bool) {
    if let Some(session) = state.ui_mut().visuals.as_mut() {
        session.art_query_mirroring = true;
    }
    ui.global::<ArtBridge>().set_query(query.into());
    if let Some(session) = state.ui_mut().visuals.as_mut() {
        session.art_query_mirroring = false;
        if link {
            session.art_query_linked = true;
        }
    }
}

pub(crate) fn handle_edit_new_title(ui: &MainWindow, state: &AppState, text: &str) {
    ui.global::<SheetBridge>().set_new_title(text.into());
    let trimmed = text.trim();
    let fallback = if state.shared().lang == "fr" {
        "Nouveau jeu"
    } else {
        "New game"
    };
    let linked = state
        .ui()
        .visuals
        .as_ref()
        .is_some_and(|session| session.art_query_linked);
    let query = ui.global::<ArtBridge>().get_query().to_string();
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

pub(crate) fn handle_edit_art_query(state: &AppState) {
    let mut ui_st = state.ui_mut();
    let Some(session) = ui_st.visuals.as_mut() else {
        return;
    };
    if session.art_query_mirroring {
        return;
    }
    session.art_query_linked = false;
}

pub(crate) fn handle_title_blur(ui: &MainWindow, state: &AppState) {
    let query = ui.global::<ArtBridge>().get_query().to_string();
    let last = state
        .ui()
        .visuals
        .as_ref()
        .map(|session| session.art_query_searched.clone())
        .unwrap_or_default();
    if !title_blur_searches(&query, &last) {
        return;
    }
    // Focus can leave Title before the Close click reaches the sheet.
    let generation = state.shared().vis_async.search_gen.load(Ordering::SeqCst);
    let weak = ui.as_weak();
    let state = state.clone();
    slint::Timer::single_shot(Duration::from_millis(200), move || {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_mode() == AppMode::Add
            && state.shared().vis_async.search_gen.load(Ordering::SeqCst) == generation
            && ui.global::<ArtBridge>().get_query() == query
        {
            crate::art_panel::start_art_search(&ui, &state, query.trim().to_string());
        }
    });
}

fn source_label(kind: AddKind, lang: &str) -> String {
    let fr = lang == "fr";
    match kind {
        AddKind::Windows => {
            if fr {
                "Exécutable Windows"
            } else {
                "Windows executable"
            }
        }
        AddKind::Linux => {
            if fr {
                "Jeu Linux"
            } else {
                "Linux game"
            }
        }
        AddKind::Steam => "Steam",
        AddKind::EpicGame => {
            if fr {
                "Jeu Epic"
            } else {
                "Epic game"
            }
        }
        AddKind::EpicLauncher => "Epic Games (preview)",
        AddKind::Client(index) => {
            return arcana::stores::client_at(index)
                .map(|client| client.title.to_string())
                .unwrap_or_default();
        }
    }
    .to_string()
}

fn source_labels(lang: &str) -> Vec<String> {
    catalog(arcana::stores::clients().len())
        .into_iter()
        .map(|kind| source_label(kind, lang))
        .collect()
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
    let cached = with_ui_caches(|c| {
        c.steam_icons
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
    with_ui_caches(|c| c.steam_icons.push((key, image.clone())));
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

fn publish_steam(ui: &MainWindow, state: &AppState) {
    let (options, highlight, filter, empty) = {
        let ui_st = state.ui();
        let picks = &ui_st.steam_picks;
        (
            steam_options(picks),
            steam_highlight(picks),
            picks.filter.clone(),
            picks.games.is_empty(),
        )
    };
    ui.global::<SheetBridge>().set_steam_filter(filter.into());
    ui.global::<SheetBridge>()
        .set_steam_options(ModelRc::new(VecModel::from(options)));
    ui.global::<SheetBridge>().set_steam_highlight(highlight);
    ui.global::<SheetBridge>().set_steam_empty(empty);
}

fn clear_steam_choice(ui: &MainWindow) {
    ui.global::<SheetBridge>()
        .set_steam_chosen_name(SharedString::new());
    ui.global::<SheetBridge>()
        .set_steam_chosen_mark(SharedString::new());
    ui.global::<SheetBridge>()
        .set_steam_chosen_icon(slint::Image::default());
    ui.global::<SheetBridge>().set_steam_chosen_has_icon(false);
}

fn reset_steam_picker(ui: &MainWindow, state: &AppState) {
    state.ui_mut().steam_picks = SteamPicks::default();
    with_ui_caches(|c| c.steam_icons.clear());
    publish_steam(ui, state);
    clear_steam_choice(ui);
}

fn load_steam_games(ui: &MainWindow, state: &AppState) {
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
    fill_picker(ui, state, rows);
}

fn load_epic_games(ui: &MainWindow, state: &AppState) {
    let needs_launcher = !arcana::epic::handler_present();
    ui.global::<SheetBridge>()
        .set_epic_needs_launcher(needs_launcher);
    let rows = if needs_launcher {
        Vec::new()
    } else {
        arcana::epic::installed_games()
            .into_iter()
            .map(|game| SteamRow {
                mark: game_monogram(&game.title),
                icon: None,
                app_id: game.identity,
                name: game.title,
            })
            .collect()
    };
    fill_picker(ui, state, rows);
}

fn fill_picker(ui: &MainWindow, state: &AppState, rows: Vec<SteamRow>) {
    {
        let mut ui_st = state.ui_mut();
        let picks = &mut ui_st.steam_picks;
        picks.shown = (0..rows.len()).collect();
        picks.games = rows;
        picks.chosen = None;
        picks.filter.clear();
    }
    with_ui_caches(|c| c.steam_icons.clear());
    publish_steam(ui, state);
    clear_steam_choice(ui);
}

pub(crate) fn apply_add_source(ui: &MainWindow, state: &AppState, source: i32) {
    let locked_source = state.shared().install.as_ref().map(|slot| slot.source);
    if let Some(locked_source) = locked_source {
        if source != locked_source {
            ui.global::<SheetBridge>().set_add_source(locked_source);
        }
        publish_add_form(ui, locked_source);
        return;
    }
    publish_add_form(ui, source);
    let kind = current_kind(source);
    let mut card = ui.get_draft_card();
    card.store_badge = kind
        .map(|kind| add_form(kind, false).badge)
        .unwrap_or(StoreBadge::None);
    ui.set_draft_card(card);
    ui.global::<SheetBridge>().set_epic_needs_launcher(false);
    match kind {
        Some(AddKind::Steam) => load_steam_games(ui, state),
        Some(AddKind::EpicGame) => load_epic_games(ui, state),
        Some(AddKind::EpicLauncher) => {
            if ui.global::<SheetBridge>().get_new_title().trim().is_empty() {
                handle_edit_new_title(ui, state, arcana::epic::LAUNCHER_TITLE);
            }
            set_art_query_quietly(ui, state, arcana::epic::LAUNCHER_TITLE, true);
            crate::art_panel::set_art_hint(state, None, arcana::epic::LAUNCHER_TITLE);
            crate::art_panel::start_art_search(ui, state, arcana::epic::LAUNCHER_TITLE.to_string());
        }
        Some(AddKind::Client(index)) => {
            let Some(client) = arcana::stores::client_at(index) else {
                return;
            };
            ui.global::<SheetBridge>().set_new_path(SharedString::new());
            if ui.global::<SheetBridge>().get_new_title().trim().is_empty() {
                handle_edit_new_title(ui, state, client.title);
            }
            set_art_query_quietly(ui, state, client.title, true);
            crate::art_panel::set_art_hint(state, None, client.title);
            crate::art_panel::start_art_search(ui, state, client.title.to_string());
        }
        _ => crate::art_panel::set_art_hint(state, None, ""),
    }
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

pub(crate) fn type_steam_key(ui: &MainWindow, state: &AppState, key: &str) {
    {
        let mut ui_st = state.ui_mut();
        let picks = &mut ui_st.steam_picks;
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

pub(crate) fn open_steam_menu(ui: &MainWindow, state: &AppState) {
    {
        let mut ui_st = state.ui_mut();
        let picks = &mut ui_st.steam_picks;
        picks.filter.clear();
        picks.shown = (0..picks.games.len()).collect();
    }
    publish_steam(ui, state);
}

pub(crate) fn pick_steam_game(ui: &MainWindow, state: &AppState, index: i32) {
    if index < 0 {
        return;
    }
    let row = {
        let mut ui_st = state.ui_mut();
        let picks = &mut ui_st.steam_picks;
        let Some(slot) = picks.shown.get(index as usize).copied() else {
            return;
        };
        picks.chosen = Some(slot);
        picks.games[slot].clone()
    };
    let (icon, has_icon) = steam_icon(row.icon.as_deref());
    ui.global::<SheetBridge>()
        .set_steam_chosen_name(row.name.clone().into());
    ui.global::<SheetBridge>()
        .set_steam_chosen_mark(row.mark.into());
    ui.global::<SheetBridge>().set_steam_chosen_icon(icon);
    ui.global::<SheetBridge>()
        .set_steam_chosen_has_icon(has_icon);
    if ui.global::<SheetBridge>().get_new_title().trim().is_empty() {
        handle_edit_new_title(ui, state, &row.name);
    }
    set_art_query_quietly(ui, state, &row.name, true);
    let app_id = matches!(
        current_kind(ui.global::<SheetBridge>().get_add_source()),
        Some(AddKind::Steam)
    )
    .then_some(row.app_id);
    crate::art_panel::set_art_hint(state, app_id, &row.name);
    crate::art_panel::start_art_search(ui, state, row.name);
}

pub(crate) fn cancel_add(state: &AppState) {
    let _ = crate::install_client::cancel_install(state);
}

pub(crate) fn confirm_add(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    if state.shared().install.is_some() {
        return;
    }
    let source = window.global::<SheetBridge>().get_add_source();
    match current_kind(source) {
        Some(AddKind::Linux) => confirm_linux(ui, state),
        Some(AddKind::Steam) => confirm_steam(ui, state),
        Some(AddKind::EpicGame) => confirm_epic(ui, state),
        Some(AddKind::EpicLauncher) => {
            crate::install_client::confirm_epic_preview(ui, state, source);
        }
        Some(AddKind::Client(_)) => crate::install_client::confirm_client(ui, state, source),
        Some(AddKind::Windows) | None => confirm_exe(ui, state),
    }
}

pub(crate) fn add_epic_launcher(ui: &slint::Weak<MainWindow>, state: &AppState) -> bool {
    let Some(window) = ui.upgrade() else {
        return false;
    };
    let typed = window.global::<SheetBridge>().get_new_title().to_string();
    let title = if typed.trim().is_empty() {
        arcana::epic::LAUNCHER_TITLE.to_string()
    } else {
        typed
    };
    let game = {
        let app = state.shared();
        if import::epic_taken(&app.library.games, arcana::epic::LAUNCHER_ID) {
            set_notice(&window, NoticeKind::Duplicate, None);
            return false;
        }
        import::new_epic_game(&title, arcana::epic::LAUNCHER_ID, &app.library.ids())
    };
    commit_new_game(ui, state, game);
    true
}

fn confirm_epic(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let row = {
        let ui_st = state.ui();
        let picks = &ui_st.steam_picks;
        picks.chosen.and_then(|slot| picks.games.get(slot).cloned())
    };
    let Some(row) = row else {
        set_notice(&window, NoticeKind::NeedEpic, None);
        return;
    };
    let identity = row.app_id;
    let name = row.name;
    let typed = window.global::<SheetBridge>().get_new_title().to_string();
    let title = if typed.trim().is_empty() { name } else { typed };
    let game = {
        let app = state.shared();
        if import::epic_taken(&app.library.games, &identity) {
            set_notice(&window, NoticeKind::Duplicate, None);
            return;
        }
        import::new_epic_game(&title, &identity, &app.library.ids())
    };
    commit_new_game(ui, state, game);
}

fn confirm_linux(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let path = window.global::<SheetBridge>().get_new_path().to_string();
    if path.is_empty() {
        set_notice(&window, NoticeKind::NeedFile, None);
        return;
    }
    let title = window.global::<SheetBridge>().get_new_title().to_string();
    let runtime = runtime_at(window.global::<SheetBridge>().get_add_runtime_index());
    let game_arguments = window
        .global::<SheetBridge>()
        .get_add_game_arguments()
        .to_string();
    let game = {
        let app = state.shared();
        import::new_linux_game(
            &title,
            std::path::Path::new(&path),
            runtime,
            &game_arguments,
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

fn confirm_exe(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let path = window.global::<SheetBridge>().get_new_path().to_string();
    if path.is_empty() {
        set_notice(&window, NoticeKind::NeedFile, None);
        return;
    }
    let title = window.global::<SheetBridge>().get_new_title().to_string();
    let game = {
        let app = state.shared();
        import::new_game(
            &title,
            std::path::Path::new(&path),
            &paths::effective_prefix_root(&app.settings.default_prefix),
            &app.library.ids(),
        )
    };
    if let Err(error) = std::fs::create_dir_all(&game.prefix) {
        eprintln!("{error}");
        set_notice(&window, NoticeKind::Prefix, None);
        return;
    }
    commit_new_game(ui, state, game);
}

fn confirm_steam(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let row = {
        let ui_st = state.ui();
        let picks = &ui_st.steam_picks;
        picks.chosen.and_then(|slot| picks.games.get(slot).cloned())
    };
    let Some(row) = row else {
        set_notice(&window, NoticeKind::NeedSteam, None);
        return;
    };
    let app_id = row.app_id;
    let name = row.name;
    let typed = window.global::<SheetBridge>().get_new_title().to_string();
    let title = if typed.trim().is_empty() { name } else { typed };
    let game = {
        let app = state.shared();
        if import::steam_taken(&app.library.games, &app_id) {
            set_notice(&window, NoticeKind::Duplicate, None);
            return;
        }
        import::new_steam_game(&title, &app_id, &app.library.ids())
    };
    commit_new_game(ui, state, game);
}

pub(crate) fn commit_new_game(ui: &slint::Weak<MainWindow>, state: &AppState, mut game: Game) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Ok(_access) = arcana::backup::artwork_job() else {
        set_notice(&window, NoticeKind::Save, None);
        return;
    };
    let session_opt = state.ui();
    let mut writes = crate::art_session::ArtWrites::default();
    let deferred = if let Some(session) = &session_opt.visuals {
        let Some(deferred) = crate::art_panel::commit_slot_decisions(
            &mut game,
            session.decisions.clone(),
            session.settled_hd.clone(),
            &mut writes,
        ) else {
            set_notice(&window, NoticeKind::Save, None);
            window.global::<SheetBridge>().set_add_busy(false);
            return;
        };
        deferred
    } else {
        Vec::new()
    };
    drop(session_opt);
    let new_id = game.id.clone();

    let new_selected = {
        let mut app = state.shared();
        if game.kind == arcana::model::GameKind::Umu || game.kind == arcana::model::GameKind::Native
        {
            game.gamemode = app.settings.default_gamemode;
            game.mangohud = app.settings.default_mangohud;
            game.gamescope = app.settings.default_gamescope;
        }
        app.library.games.push(game);
        if !save_library_noticing(&window, &mut app) {
            window.global::<SheetBridge>().set_add_busy(false);
            return;
        }
        writes.commit();
        let idx = app
            .library
            .games
            .iter()
            .position(|g| g.id == new_id)
            .expect("committed game");
        let game = &app.library.games[idx];
        if app.settings.auto_create_shortcuts
            && (game.kind == arcana::model::GameKind::Umu
                || game.kind == arcana::model::GameKind::Native)
        {
            if let Ok(exe) = std::env::current_exe() {
                let _ = import::write_shortcut(game, &paths::applications_dir(), &exe);
            }
        }
        remember_selected_id(&window, &mut app, &new_id);
        idx
    };
    {
        let mut ui_st = state.ui_mut();
        ui_st.filter = LibraryFilter::All;
        ui_st.visuals = None;
        ui_st.selected = new_selected;
    }
    invalidate_game_caches(&new_id, &[]);
    crate::art_panel::purge_visuals_ram(&window, state);
    window.set_draft_stage(false);
    window.set_filter_index(0);
    window.set_mode(AppMode::Shelf);
    set_notice(&window, NoticeKind::None, None);
    window.global::<SheetBridge>().set_add_busy(false);
    window
        .global::<SheetBridge>()
        .set_add_status(SharedString::new());
    publish(&window, state);
    crate::art_panel::spawn_deferred_saves(ui.clone(), state.clone(), new_id, deferred);
    spawn_wallpapers(ui.clone(), state.clone());
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_add(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_add_panel(&ui, &ui_state);
        }
    });

    let sheet = ui.global::<SheetBridge>();
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_confirm_add(move || confirm_add(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_pick_add_source(move |source| {
        if let Some(ui) = ui_weak.upgrade() {
            apply_add_source(&ui, &ui_state, source);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    sheet.on_type_steam(move |key| {
        if let Some(ui) = ui_weak.upgrade() {
            type_steam_key(&ui, &ui_state, key.as_str());
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_open_steam_menu(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_steam_menu(&ui, &ui_state);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_pick_steam(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            pick_steam_game(&ui, &ui_state, index);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    sheet.on_cancel_add(move || {
        cancel_add(&ui_state);
        if let Some(ui) = ui_weak.upgrade() {
            ui.global::<SheetBridge>()
                .set_add_status(SharedString::new());
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_edit_new_title(move |text| {
        if let Some(ui) = ui_weak.upgrade() {
            handle_edit_new_title(&ui, &ui_state, text.as_str());
        }
    });

    let ui_state = state.clone();
    ui.global::<ArtBridge>().on_edit_query(move |_text| {
        handle_edit_art_query(&ui_state);
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_blur_new_title(move || {
        if let Some(ui) = ui_weak.upgrade() {
            handle_title_blur(&ui, &ui_state);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_pick_exe(move || {
        let linux = ui_weak.upgrade().is_some_and(|ui| {
            matches!(
                current_kind(ui.global::<SheetBridge>().get_add_source()),
                Some(AddKind::Linux)
            )
        });
        let lang = ui_state.shared().lang;
        let all_files = arcana::i18n::label(lang, "All files", "Tous les fichiers");
        let mut dialog = rfd::FileDialog::new();
        if !linux {
            dialog = dialog
                .add_filter("Windows", &["exe"])
                .add_filter(all_files, &["*"]);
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
        ui.global::<SheetBridge>()
            .set_new_path(file.to_string_lossy().to_string().into());
        if ui.global::<SheetBridge>().get_new_title().trim().is_empty() && !stem.is_empty() {
            handle_edit_new_title(&ui, &ui_state, &stem);
        }
        let query_was_empty = ui.global::<ArtBridge>().get_query().trim().is_empty();
        let query = if query_was_empty {
            if !ui.global::<SheetBridge>().get_new_title().trim().is_empty() {
                ui.global::<SheetBridge>()
                    .get_new_title()
                    .trim()
                    .to_string()
            } else {
                stem
            }
        } else {
            ui.global::<ArtBridge>().get_query().to_string()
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
    use super::{add_form, catalog, kind_at, linked_art_query, title_blur_searches, AddKind};
    use crate::StoreBadge;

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

    fn form_at(order: &[AddKind], index: i32, epic_ready: bool) -> super::AddForm {
        add_form(kind_at(order, index).unwrap(), epic_ready)
    }

    #[test]
    fn reordered_sources_keep_fields_badge_and_action() {
        let last = arcana::stores::clients().len() - 1;
        let order = [
            AddKind::Client(last),
            AddKind::Windows,
            AddKind::Linux,
            AddKind::Steam,
            AddKind::EpicGame,
            AddKind::EpicLauncher,
            AddKind::Client(0),
        ];
        let windows = form_at(&order, 1, false);
        assert!(windows.file && !windows.runtime && !windows.catalog && !windows.installs);
        assert_eq!(windows.badge, StoreBadge::None);

        let linux = form_at(&order, 2, false);
        assert!(linux.file && linux.runtime && !linux.installs);
        assert_eq!(linux.badge, StoreBadge::None);

        let steam = form_at(&order, 3, false);
        assert!(steam.catalog && !steam.catalog_epic && !steam.installs);
        assert_eq!(steam.badge, StoreBadge::Steam);

        let epic = form_at(&order, 4, false);
        assert!(epic.catalog && epic.catalog_epic && !epic.file && !epic.installs);
        assert_eq!(epic.badge, StoreBadge::Epic);

        let launcher_missing = form_at(&order, 5, false);
        assert!(launcher_missing.installs && !launcher_missing.file && !launcher_missing.catalog);
        assert_eq!(launcher_missing.badge, StoreBadge::None);
        let launcher_ready = form_at(&order, 5, true);
        assert!(!launcher_ready.installs);

        let first_client = form_at(&order, 6, false);
        assert!(first_client.installs && !first_client.file && !first_client.catalog);
        assert_eq!(first_client.badge, StoreBadge::None);
        let last_client = form_at(&order, 0, true);
        assert!(last_client.installs && !last_client.catalog);
        assert_eq!(order[0], AddKind::Client(last));
        assert_eq!(order[6], AddKind::Client(0));
    }

    #[test]
    fn production_catalog_keeps_the_selector_order() {
        let kinds = catalog(arcana::stores::clients().len());
        assert_eq!(
            kinds[..5],
            [
                AddKind::Windows,
                AddKind::Linux,
                AddKind::Steam,
                AddKind::EpicGame,
                AddKind::EpicLauncher,
            ]
        );
        assert_eq!(*kinds.last().unwrap(), AddKind::Client(kinds.len() - 6));
        assert_eq!(
            super::source_labels("en").len(),
            kinds.len(),
            "labels follow the same catalog as the selector"
        );
    }
}
