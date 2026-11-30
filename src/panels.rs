use std::sync::{Arc, Mutex};

use slint::ComponentHandle;

use arcana::import::{self, save_library};
use arcana::launch::{plan_tool_with, spawn, PrefixTool};
use arcana::model::{Game, GameKind};
use arcana::paths;

use crate::app_state::*;
use crate::shelf::publish;
use crate::MainWindow;

fn open_options(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let app = state.lock().expect("library");
    let Some(id) = selected_id(&app) else {
        return;
    };
    let Some(game) = app.library.games.iter().find(|game| game.id == id) else {
        return;
    };
    let custom = !game.proton.trim().is_empty();
    let shown = if custom {
        game.proton.as_str()
    } else {
        app.settings.default_proton.as_str()
    };
    let index = app
        .protons
        .iter()
        .position(|name| name == shown)
        .unwrap_or(0) as i32;
    ui.set_edit_proton_custom(custom);
    ui.set_edit_proton_index(index);
    ui.set_runtime_names(string_model(&crate::add_game::runtime_labels(&app.lang)));
    ui.set_edit_runtime_index(crate::add_game::runtime_index(&game.runtime));
    ui.set_edit_gamemode(game.gamemode);
    ui.set_edit_mangohud(game.mangohud);
    ui.set_edit_gamescope(game.gamescope);
    ui.set_edit_title(game.title.clone().into());
    ui.set_edit_path(game.path.clone().into());
    ui.set_edit_prefix(game.prefix.clone().into());
    ui.set_edit_path_missing(exe_missing(&game.path));
    ui.set_edit_arguments(game.launch_arguments.clone().into());
    ui.set_edit_prelaunch(game.pre_launch.clone().into());
    ui.set_edit_category(game.categories.join(", ").into());
    ui.set_edit_hidden(game.hidden);
    ui.set_delete_ask(false);
    ui.set_delete_prefix(false);
    ui.set_mode(MODE_OPTIONS);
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
    let edited_path = window.get_edit_path().to_string();
    let edited_prefix = window.get_edit_prefix().to_string();
    let edited_title = window.get_edit_title().to_string();
    window.set_edit_path_missing(exe_missing(&edited_path));
    let decision = {
        let mut app = state.lock().expect("library");
        let proton = if steam {
            None
        } else {
            app.protons.get(proton_index).cloned()
        };
        let running = app.live.contains_key(&id);
        let Some(game) = app.library.games.iter_mut().find(|game| game.id == id) else {
            return;
        };
        let decision = launch_paths(
            game.kind == GameKind::Umu,
            running,
            &game.path,
            &game.prefix,
            &edited_path,
            &edited_prefix,
        );
        if !steam && game.kind != GameKind::Native {
            game.proton = if window.get_edit_proton_custom() {
                proton.unwrap_or_default()
            } else {
                String::new()
            };
        }
        if game.kind == GameKind::Native {
            game.runtime =
                crate::add_game::runtime_at(window.get_edit_runtime_index()).to_string();
        }
        if !steam {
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
        if game.kind == GameKind::Umu {
            game.path = decision.path;
            game.prefix = decision.prefix;
        }
        let title_changed = apply_renamed_title(game, &edited_title);
        let shown = game.title.clone();
        if edited_title != shown {
            window.set_edit_title(shown.into());
        }
        let shortcut_failed = title_changed && shortcut_refresh_failed(game);
        let keep_open = decision.keep_open;
        let running_notice = decision.running_notice;
        let _ = save_library(&app.library_path, &app.library);
        (keep_open, running_notice, shortcut_failed)
    };
    let (keep_open, running_notice, shortcut_failed) = decision;
    if shortcut_failed {
        window.set_notice(NOTICE_SHORTCUT_FAIL);
    }
    if keep_open {
        publish(&window, state);
        return;
    }
    if running_notice && !shortcut_failed {
        window.set_notice(NOTICE_PATHS);
    }
    window.set_mode(MODE_SHELF);
    publish(&window, state);
}

fn kept_title(edited: &str, current: &str) -> String {
    let trimmed = edited.trim();
    if trimmed.is_empty() {
        current.to_string()
    } else {
        trimmed.to_string()
    }
}


fn apply_renamed_title(game: &mut Game, edited: &str) -> bool {
    let next = kept_title(edited, &game.title);
    if next == game.title {
        return false;
    }
    game.title = next;
    true
}


fn shortcut_refresh_failed(game: &Game) -> bool {
    let applications = paths::applications_dir();
    if !import::shortcut_path(&applications, &game.id).is_file() {
        return false;
    }
    let Ok(executable) = std::env::current_exe() else {
        eprintln!("arcana executable missing, shortcut name stays unchanged");
        return true;
    };
    match import::rewrite_shortcut_if_present(game, &applications, &executable) {
        Ok(_) => false,
        Err(error) => {
            eprintln!("{error}");
            true
        }
    }
}


struct LaunchPaths {
    path: String,
    prefix: String,
    keep_open: bool,
    running_notice: bool,
}

fn launch_paths(
    windows: bool,
    running: bool,
    previous_path: &str,
    previous_prefix: &str,
    edited_path: &str,
    edited_prefix: &str,
) -> LaunchPaths {
    if !windows {
        return LaunchPaths {
            path: previous_path.to_string(),
            prefix: previous_prefix.to_string(),
            keep_open: false,
            running_notice: false,
        };
    }
    let edited_path = edited_path.trim();
    let edited_prefix = edited_prefix.trim();
    if running {
        let changed =
            edited_path != previous_path.trim() || edited_prefix != previous_prefix.trim();
        return LaunchPaths {
            path: previous_path.to_string(),
            prefix: previous_prefix.to_string(),
            keep_open: false,
            running_notice: changed,
        };
    }
    let prefix_empty = edited_prefix.is_empty();
    LaunchPaths {
        path: edited_path.to_string(),
        prefix: if prefix_empty {
            previous_prefix.to_string()
        } else {
            edited_prefix.to_string()
        },
        keep_open: prefix_empty,
        running_notice: false,
    }
}

fn exe_missing(path: &str) -> bool {
    let path = path.trim();
    path.is_empty() || !std::path::Path::new(path).is_file()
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
    window.set_mode(MODE_SHELF);
    publish(&window, state);
    if !cleared {
        window.set_notice(NOTICE_PREFIX_LEFT);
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
    if ui.upgrade().is_none() {
        return;
    }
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
    if game.kind == GameKind::Steam || game.kind == GameKind::Native {
        return;
    }
    let (name, refresh) = {
        let app = state.lock().expect("library");
        (
            arcana::proton::proton_name(&game.proton, &app.settings.default_proton),
            app.settings.umu_auto_update,
        )
    };
    let ui_done = ui.clone();
    let state_done = state.clone();
    crate::fetch::start(
        ui.clone(),
        game.title.clone(),
        name,
        refresh,
        move |outcome| {
            let Some(window) = ui_done.upgrade() else {
                return;
            };
            let ready = match outcome.result {
                Ok(ready) => ready,
                Err(fail) => {
                    window.set_mode(outcome.previous_mode);
                    crate::settings::show_fetch_fail(&window, fail);
                    return;
                }
            };
            window.set_mode(outcome.previous_mode);
            let (defaults, mut tools) = {
                let app = state_done.lock().expect("library");
                (crate::launch_defaults(&app.settings), app.tools.clone())
            };
            tools.umu = ready.umu;
            let plan = plan_tool_with(&game, &ready.proton, &tools, tool, &defaults);
            match spawn(&plan) {
                Ok(mut spawned) => {
                    window.set_notice(0);
                    std::thread::spawn(move || {
                        let _ = spawned.child.wait();
                    });
                }
                Err(_) => window.set_notice(NOTICE_START),
            }
        },
    );
}













fn pick_game_exe(ui: &MainWindow) {
    let current = ui.get_edit_path().to_string();
    let mut dialog = rfd::FileDialog::new()
        .add_filter("Windows", &["exe"])
        .add_filter("Tous les fichiers", &["*"]);
    if let Some(parent) = std::path::Path::new(current.trim()).parent() {
        if parent.is_dir() {
            dialog = dialog.set_directory(parent);
        }
    }
    let Some(file) = dialog.pick_file() else {
        return;
    };
    let path = file.to_string_lossy().to_string();
    ui.set_edit_path_missing(exe_missing(&path));
    ui.set_edit_path(path.into());
}

fn pick_game_prefix(ui: &MainWindow) {
    let current = ui.get_edit_prefix().to_string();
    let mut dialog = rfd::FileDialog::new();
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        dialog = dialog.set_directory(trimmed);
    }
    if let Some(dir) = dialog.pick_folder() {
        ui.set_edit_prefix(dir.to_string_lossy().to_string().into());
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
    ui.on_save_options(move || save_options(&ui_weak, &ui_state));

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

    let ui_weak = ui.as_weak();
    ui.on_pick_game_exe(move || {
        if let Some(ui) = ui_weak.upgrade() {
            pick_game_exe(&ui);
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_pick_game_prefix(move || {
        if let Some(ui) = ui_weak.upgrade() {
            pick_game_prefix(&ui);
        }
    });
    let ui_weak = ui.as_weak();
    ui.on_refresh_exe_warning(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_edit_path_missing(exe_missing(&ui.get_edit_path()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{apply_renamed_title, kept_title, launch_paths};

    #[test]
    fn launch_paths_follow_the_options_rules() {
        let missing = launch_paths(
            true,
            false,
            "/old/game.exe",
            "/old/prefix",
            "/missing/game.exe",
            "/old/prefix",
        );
        assert_eq!(missing.path, "/missing/game.exe");
        assert_eq!(missing.prefix, "/old/prefix");
        assert!(!missing.keep_open);
        assert!(!missing.running_notice);

        let empty = launch_paths(
            true,
            false,
            "/old/game.exe",
            "/old/prefix",
            "/new/game.exe",
            "   ",
        );
        assert_eq!(empty.path, "/new/game.exe");
        assert_eq!(empty.prefix, "/old/prefix");
        assert!(empty.keep_open);
        assert!(!empty.running_notice);

        let fresh = launch_paths(
            true,
            false,
            "/old/game.exe",
            "/old/prefix",
            "/old/game.exe",
            "/not/created/yet",
        );
        assert_eq!(fresh.path, "/old/game.exe");
        assert_eq!(fresh.prefix, "/not/created/yet");
        assert!(!fresh.keep_open);
        assert!(!fresh.running_notice);

        let running = launch_paths(
            true,
            true,
            "/old/game.exe",
            "/old/prefix",
            "/other/game.exe",
            "/other/prefix",
        );
        assert_eq!(running.path, "/old/game.exe");
        assert_eq!(running.prefix, "/old/prefix");
        assert!(!running.keep_open);
        assert!(running.running_notice);

        let untouched = launch_paths(
            true,
            true,
            "/old/game.exe",
            "/old/prefix",
            "/old/game.exe",
            "/old/prefix",
        );
        assert!(!untouched.running_notice);
        assert!(!untouched.keep_open);

        let steam = launch_paths(false, false, "123", "", "/nope.exe", "/pfx");
        assert_eq!(steam.path, "123");
        assert_eq!(steam.prefix, "");
        assert!(!steam.keep_open);
        assert!(!steam.running_notice);
    }

    #[test]
    fn renamed_title_keeps_the_id_and_a_blank_title_keeps_the_name() {
        assert_eq!(kept_title("  Hades  ", "setup"), "Hades");
        assert_eq!(kept_title("   ", "setup"), "setup");
        assert_eq!(kept_title("", "setup"), "setup");

        let mut game = arcana::import::new_game(
            "setup",
            std::path::Path::new("/games/setup.exe"),
            std::path::Path::new("/pfx"),
            &Default::default(),
        );
        let id = game.id.clone();
        let prefix = game.prefix.clone();
        assert!(apply_renamed_title(&mut game, "  Hades  "));
        assert_eq!(game.title, "Hades");
        assert_eq!(game.id, id);
        assert_eq!(game.prefix, prefix);
        assert!(!apply_renamed_title(&mut game, "   "));
        assert_eq!(game.title, "Hades");
        assert!(!apply_renamed_title(&mut game, "Hades"));
        assert_eq!(game.id, id);
    }
}


