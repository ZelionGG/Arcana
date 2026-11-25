use std::sync::{Arc, Mutex};

use slint::ComponentHandle;

use arcana::import::{self, save_library};
use arcana::launch::{plan_tool, spawn, PrefixTool};
use arcana::model::{AppSettings, GameKind};
use arcana::paths;

use crate::app_state::*;
use crate::resolved_proton;
use crate::shelf::publish;
use crate::stage::spawn_wallpapers;
use crate::MainWindow;

fn open_options(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let app = state.lock().expect("library");
    let Some(id) = selected_id(&app) else {
        return;
    };
    let Some(game) = app.library.games.iter().find(|game| game.id == id) else {
        return;
    };
    let index = app
        .protons
        .iter()
        .position(|name| name == &game.proton)
        .unwrap_or(0) as i32;
    ui.set_edit_proton_index(index);
    ui.set_edit_gamemode(game.gamemode);
    ui.set_edit_mangohud(game.mangohud);
    ui.set_edit_gamescope(game.gamescope);
    ui.set_edit_arguments(game.launch_arguments.clone().into());
    ui.set_edit_prelaunch(game.pre_launch.clone().into());
    ui.set_edit_category(game.categories.join(", ").into());
    ui.set_edit_hidden(game.hidden);
    ui.set_delete_ask(false);
    ui.set_delete_prefix(false);
    ui.set_mode(1);
    ui.set_notice(0);
}

fn save_options(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let id = {
        let app = state.lock().expect("library");
        let Some(id) = selected_id(&app) else {
            return;
        };
        id
    };
    let proton_index = window.get_edit_proton_index().max(0) as usize;
    let steam = window.get_current_steam();
    {
        let mut app = state.lock().expect("library");
        let proton = if steam {
            None
        } else {
            app.protons.get(proton_index).cloned()
        };
        let Some(game) = app.library.games.iter_mut().find(|game| game.id == id) else {
            return;
        };
        if !steam {
            if let Some(proton) = proton {
                game.proton = proton;
            }
            game.gamemode = window.get_edit_gamemode();
            game.mangohud = window.get_edit_mangohud();
            game.gamescope = window.get_edit_gamescope();
            game.launch_arguments = window.get_edit_arguments().to_string();
            game.pre_launch = window.get_edit_prelaunch().to_string();
        }
        game.categories = window
            .get_edit_category()
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect();
        game.hidden = window.get_edit_hidden();
        let _ = save_library(&app.library_path, &app.library);
    }
    window.set_mode(0);
    publish(&window, state);
}

fn request_remove(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let app = state.lock().expect("library");
    let Some(id) = selected_id(&app) else {
        return;
    };
    if app.live.contains_key(&id) {
        window.set_notice(NOTICE_RUNNING);
        return;
    }
    let Some(game) = app.library.games.iter().find(|game| game.id == id) else {
        return;
    };
    let has_prefix = game.kind != GameKind::Steam && !game.prefix.trim().is_empty();
    let shared = has_prefix && import::prefix_shared(&app.library.games, &game.prefix, &game.id);
    let path = game.prefix.clone();
    drop(app);
    window.set_notice(0);
    window.set_delete_prefix(false);
    window.set_delete_has_prefix(has_prefix);
    window.set_delete_prefix_shared(shared);
    window.set_delete_prefix_path(path.into());
    window.set_delete_ask(true);
}

fn confirm_remove(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>, drop_prefix: bool) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let removed = {
        let mut app = state.lock().expect("library");
        let Some(id) = selected_id(&app) else {
            return;
        };
        if app.live.contains_key(&id) {
            window.set_notice(NOTICE_RUNNING);
            return;
        }
        let Some(index) = app.library.games.iter().position(|game| game.id == id) else {
            return;
        };
        let prefix = app.library.games[index].prefix.clone();
        app.library.games.remove(index);
        let _ = save_library(&app.library_path, &app.library);
        (id, prefix)
    };
    let (id, prefix) = removed;
    let prefix_path = std::path::PathBuf::from(&prefix);
    let asked = drop_prefix && !prefix.trim().is_empty();
    let cleared = import::forget_game_files(
        &id,
        &paths::artwork_dir(),
        &paths::applications_dir(),
        asked.then_some(prefix_path.as_path()),
    );
    window.set_delete_ask(false);
    window.set_mode(0);
    publish(&window, state);
    if !cleared {
        window.set_notice(NOTICE_PREFIX_LEFT);
    }
}

fn open_settings(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let settings = state.lock().expect("library").settings.clone();
    ui.set_edit_sgdb_key(settings.steamgriddb_api_key.into());
    ui.set_edit_sgdb_nsfw(settings.steamgriddb_nsfw);
    ui.set_mode(4);
    ui.set_notice(0);
}

fn save_settings_panel(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let next = AppSettings {
        steamgriddb_api_key: window.get_edit_sgdb_key().trim().to_string(),
        steamgriddb_nsfw: window.get_edit_sgdb_nsfw(),
    };
    let (changed, has_key) = {
        let mut app = state.lock().expect("library");
        let diff = app.settings != next;
        let has_key = !next.steamgriddb_api_key.is_empty();
        app.settings = next;
        let _ = import::save_settings(&app.settings_path, &app.settings);
        (diff, has_key)
    };
    window.set_has_sgdb_key(has_key);
    window.set_mode(0);
    if changed {
        spawn_wallpapers(ui.clone(), state.clone());
    }
}

fn create_shortcut(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let id = {
        let app = state.lock().expect("library");
        let Some(id) = selected_id(&app) else {
            return;
        };
        id
    };
    let game = {
        let app = state.lock().expect("library");
        let Some(game) = app.library.games.iter().find(|game| game.id == id).cloned() else {
            return;
        };
        game
    };
    let Ok(executable) = std::env::current_exe() else {
        window.set_notice(NOTICE_SHORTCUT_FAIL);
        return;
    };
    match import::write_shortcut(&game, &paths::applications_dir(), &executable) {
        Ok(_) => window.set_notice(NOTICE_SHORTCUT),
        Err(error) => {
            eprintln!("{error}");
            window.set_notice(NOTICE_SHORTCUT_FAIL);
        }
    }
}

fn run_tool(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>, tool: PrefixTool) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let id = {
        let app = state.lock().expect("library");
        let Some(id) = selected_id(&app) else {
            return;
        };
        id
    };
    let game = {
        let app = state.lock().expect("library");
        let Some(game) = app.library.games.iter().find(|game| game.id == id).cloned() else {
            return;
        };
        game
    };
    if game.kind == GameKind::Steam {
        return;
    }
    if !state.lock().expect("library").tools.umu.is_file() {
        window.set_notice(NOTICE_UMU);
        return;
    }
    let Ok(Some(proton)) = resolved_proton(&game) else {
        window.set_notice(NOTICE_PROTON);
        return;
    };
    let plan = plan_tool(&game, &proton, &state.lock().expect("library").tools, tool);
    match spawn(&plan) {
        Ok(mut spawned) => {
            window.set_notice(0);
            std::thread::spawn(move || {
                let _ = spawned.child.wait();
            });
        }
        Err(_) => window.set_notice(NOTICE_START),
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_options(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_options(&ui, &ui_state);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_settings(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_settings(&ui, &ui_state);
        }
    });

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_save_options(move || save_options(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_save_settings(move || save_settings_panel(&ui_weak, &ui_state));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_create_shortcut(move || create_shortcut(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_remove(move || request_remove(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_confirm_remove(move |drop_prefix| confirm_remove(&ui_weak, &ui_state, drop_prefix));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_winecfg(move || run_tool(&ui_weak, &ui_state, PrefixTool::Winecfg));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_winetricks(move || run_tool(&ui_weak, &ui_state, PrefixTool::Winetricks));
}
