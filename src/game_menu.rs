use std::path::{Path, PathBuf};

use arcana::model::{Game, GameKind};
use arcana::{epic, launch, paths, steam_library};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::app_state::{open_external, save_library_noticing, set_notice, AppState};
use crate::{
    shelf, AppMode, GameAction, MainWindow, MenuCategory, MenuGame, NoticeKind, SheetBridge,
};

fn folder(game: &Game) -> Option<PathBuf> {
    match game.kind {
        GameKind::Steam => steam_library::install_dir(&game.path, &steam_library::steam_roots()),
        GameKind::Epic => epic::install_dir(&game.path).map(PathBuf::from),
        GameKind::Native | GameKind::Umu => Path::new(&game.path).parent().map(Path::to_owned),
    }
    .filter(|dir| dir.is_dir())
}

fn open(ui: &MainWindow, state: &AppState, id: &str) {
    if ui.get_mode() != AppMode::Shelf || ui.get_draft_stage() {
        return;
    }
    let menu = {
        let row = state.ui();
        if !row.visible_ids.iter().any(|v| v == id) {
            return;
        }
        let app = state.shared();
        let Some(game) = app.library.games.iter().find(|g| g.id == id) else {
            return;
        };
        let running = app.live.contains_key(id);
        if !running && crate::app_state::selected_id(&row).as_deref() != Some(id) {
            crate::stage::prefetch_launch_art(&app.loader, game);
        }
        let platform = match game.kind {
            GameKind::Umu => "Proton",
            GameKind::Native => "Linux",
            GameKind::Steam => "Steam",
            GameKind::Epic => "Epic Games",
        };
        let categories = row
            .categories
            .iter()
            .map(|name| MenuCategory {
                name: name.as_str().into(),
                checked: game.categories.contains(name),
            })
            .collect::<Vec<_>>();
        MenuGame {
            id: id.into(),
            title: game.title.as_str().into(),
            platform: platform.into(),
            running,
            favorite: game.favorite,
            hidden: app.settings.filter_visibility.hidden_enabled && game.hidden,
            missing: game.is_locked(),
            store: matches!(game.kind, GameKind::Steam | GameKind::Epic),
            windows: game.kind == GameKind::Umu,
            has_prefix: Path::new(&game.prefix).is_dir(),
            has_log: launch::game_log_path(game, &paths::logs_dir()).is_file(),
            categories: ModelRc::new(VecModel::from(categories)),
        }
    };
    ui.invoke_cancel_confirm_stop();
    ui.set_menu_game(menu);
    ui.set_mode(AppMode::GameMenu);
}

fn act(ui: &MainWindow, state: &AppState, action: GameAction, category: &str) {
    if ui.get_mode() != AppMode::GameMenu {
        return;
    }
    let target = ui.get_menu_game();
    let id = target.id.to_string();
    if !state.ui().visible_ids.contains(&id) {
        ui.set_mode(AppMode::Shelf);
        return;
    }
    let sheet = ui.global::<SheetBridge>();
    match action {
        GameAction::ManageCategories => {
            return ui.global::<crate::Categories>().invoke_act(
                crate::CategoryAction::Manage,
                0,
                id.into(),
            );
        }
        GameAction::Options | GameAction::Remove => {
            ui.invoke_request_options();
            if action == GameAction::Remove && ui.get_mode() == AppMode::Options {
                sheet.invoke_request_remove();
            }
            return;
        }
        GameAction::Visuals => return ui.invoke_request_visuals(),
        GameAction::Shortcut => sheet.invoke_create_shortcut(),
        _ => {}
    }
    ui.set_mode(AppMode::Shelf);
    match action {
        GameAction::Play | GameAction::Stop => {
            let stop = action == GameAction::Stop;
            if target.missing && !stop {
                crate::panels::open_game_options(ui, state, id);
            } else if state.shared().live.contains_key(&id) == stop {
                crate::play::play_game(ui, state, id, stop);
            }
        }
        GameAction::Favorite => shelf::favorite_by_id(ui, state, id),
        GameAction::Hide | GameAction::Category => {
            let mut app = state.shared();
            if action == GameAction::Hide && !app.settings.filter_visibility.hidden_enabled {
                return;
            }
            let Some(game) = app.library.games.iter_mut().find(|g| g.id == id) else {
                return;
            };
            if action == GameAction::Hide {
                game.hidden = !game.hidden;
            } else if game.categories.iter().any(|c| c == category) {
                game.categories.retain(|c| c != category);
            } else {
                game.categories.push(category.to_owned());
            }
            if !save_library_noticing(ui, &mut app) {
                return;
            }
            drop(app);
            shelf::publish(ui, state);
        }
        GameAction::Folder | GameAction::Prefix | GameAction::Log => {
            let app = state.shared();
            let Some(game) = app.library.games.iter().find(|g| g.id == id).cloned() else {
                return;
            };
            drop(app);
            let path = match action {
                GameAction::Folder => folder(&game),
                GameAction::Prefix
                    if game.kind == GameKind::Umu && Path::new(&game.prefix).is_dir() =>
                {
                    Some(game.prefix.into())
                }
                GameAction::Log if matches!(game.kind, GameKind::Umu | GameKind::Native) => {
                    Some(launch::game_log_path(&game, &paths::logs_dir())).filter(|p| p.is_file())
                }
                _ => None,
            };
            if let Some(path) = path {
                open_external(&path.to_string_lossy());
            } else {
                set_notice(ui, NoticeKind::Missing, None);
            }
        }
        _ => {}
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    let weak = ui.as_weak();
    let menu_state = state.clone();
    ui.on_request_game_menu(move |id| {
        if let Some(ui) = weak.upgrade() {
            open(&ui, &menu_state, &id);
        }
    });
    let weak = ui.as_weak();
    let state = state.clone();
    ui.on_game_action(move |action, category| {
        if let Some(ui) = weak.upgrade() {
            act(&ui, &state, action, &category);
        }
    });
}
