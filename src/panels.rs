use slint::ComponentHandle;

use arcana::import;
use arcana::launch::PrefixTool;
use arcana::model::{Game, GameKind};
use arcana::paths;

use crate::app_state::*;
use crate::shelf::publish;
use crate::{AppMode, MainWindow, NoticeKind, SheetBridge};

// Options keep their original target even if the row is reordered while editing.
pub(crate) fn action_id(ui: &MainWindow, state: &AppState) -> Option<String> {
    match ui.get_mode() {
        AppMode::GameMenu => Some(ui.get_menu_game().id.to_string()),
        AppMode::Options => Some(ui.global::<SheetBridge>().get_edit_id().to_string()),
        _ => selected_id(&state.ui()),
    }
}

fn open_options(ui: &MainWindow, state: &AppState) {
    let Some(id) = action_id(ui, state) else {
        return;
    };
    open_game_options(ui, state, id);
}

pub(crate) fn open_game_options(ui: &MainWindow, state: &AppState, id: String) {
    let app = state.shared();
    let Some(game) = app.library.games.iter().find(|game| game.id == id) else {
        return;
    };
    let sheet = ui.global::<SheetBridge>();
    sheet.set_edit_id(game.id.clone().into());
    sheet.set_original_title(game.title.clone().into());
    sheet.set_edit_store(matches!(game.kind, GameKind::Steam | GameKind::Epic));
    sheet.set_edit_native(game.kind == GameKind::Native);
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
    ui.global::<SheetBridge>().set_edit_proton_custom(custom);
    ui.global::<SheetBridge>().set_edit_proton_index(index);
    ui.global::<SheetBridge>()
        .set_runtime_names(string_model(&crate::add_game::runtime_labels(app.lang)));
    ui.global::<SheetBridge>()
        .set_edit_runtime_index(crate::add_game::runtime_index(&game.runtime));
    ui.global::<SheetBridge>().set_edit_gamemode(game.gamemode);
    ui.global::<SheetBridge>().set_edit_mangohud(game.mangohud);
    ui.global::<SheetBridge>()
        .set_edit_gamescope(game.gamescope);
    ui.global::<SheetBridge>()
        .set_edit_title(game.title.clone().into());
    ui.global::<SheetBridge>()
        .set_edit_path(game.path.clone().into());
    ui.global::<SheetBridge>()
        .set_edit_prefix(game.prefix.clone().into());
    ui.global::<SheetBridge>()
        .set_edit_path_missing(exe_missing(&game.path));
    ui.global::<SheetBridge>()
        .set_edit_arguments(game.launch_arguments.clone().into());
    ui.global::<SheetBridge>()
        .set_edit_game_arguments(game.game_arguments.clone().into());
    ui.global::<SheetBridge>()
        .set_edit_prelaunch(game.pre_launch.clone().into());
    ui.global::<SheetBridge>()
        .set_edit_category(game.categories.join(", ").into());
    ui.global::<SheetBridge>().set_edit_hidden(game.hidden);
    ui.global::<SheetBridge>().set_delete_ask(false);
    ui.global::<SheetBridge>().set_delete_prefix(false);
    ui.set_mode(AppMode::Options);
    set_notice(ui, NoticeKind::None, None);
}

fn save_options(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(id) = action_id(&window, state) else {
        return;
    };
    let proton_index = window
        .global::<SheetBridge>()
        .get_edit_proton_index()
        .max(0) as usize;
    let steam = window.global::<SheetBridge>().get_edit_store();
    let edited_path = window.global::<SheetBridge>().get_edit_path().to_string();
    let edited_prefix = window.global::<SheetBridge>().get_edit_prefix().to_string();
    let edited_title = window.global::<SheetBridge>().get_edit_title().to_string();
    window
        .global::<SheetBridge>()
        .set_edit_path_missing(exe_missing(&edited_path));
    let decision = {
        let mut app = state.shared();
        let proton = if steam {
            None
        } else {
            app.protons.get(proton_index).cloned()
        };
        let running = app.live.contains_key(&id);
        let hidden_enabled = app.settings.filter_visibility.hidden_enabled;
        let Some(game) = app.library.games.iter_mut().find(|game| game.id == id) else {
            return;
        };
        let decision = launch_paths(
            game.kind,
            running,
            &game.path,
            &game.prefix,
            &edited_path,
            &edited_prefix,
        );
        if !steam && game.kind != GameKind::Native {
            game.proton = if window.global::<SheetBridge>().get_edit_proton_custom() {
                proton.unwrap_or_default()
            } else {
                String::new()
            };
        }
        if game.kind == GameKind::Native {
            let index = window.global::<SheetBridge>().get_edit_runtime_index();
            if index != crate::add_game::runtime_index(&game.runtime) {
                game.runtime = crate::add_game::runtime_at(index).to_string();
            }
        }
        if !steam {
            game.gamemode = window.global::<SheetBridge>().get_edit_gamemode();
            game.mangohud = window.global::<SheetBridge>().get_edit_mangohud();
            game.gamescope = window.global::<SheetBridge>().get_edit_gamescope();
            game.launch_arguments = window
                .global::<SheetBridge>()
                .get_edit_arguments()
                .to_string();
            game.game_arguments = window
                .global::<SheetBridge>()
                .get_edit_game_arguments()
                .to_string();
            game.pre_launch = window
                .global::<SheetBridge>()
                .get_edit_prelaunch()
                .to_string();
        }
        game.categories = window
            .global::<SheetBridge>()
            .get_edit_category()
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect();
        if hidden_enabled {
            game.hidden = window.global::<SheetBridge>().get_edit_hidden();
        }
        game.path = decision.path;
        game.prefix = decision.prefix;
        let title_changed = apply_renamed_title(game, &edited_title);
        let shown = game.title.clone();
        if edited_title != shown {
            window.global::<SheetBridge>().set_edit_title(shown.into());
        }

        let keep_open = decision.keep_open;
        let running_notice = decision.running_notice;
        if !save_library_noticing(&window, &mut app) {
            return;
        }
        let shortcut_failed = title_changed
            && app
                .library
                .games
                .iter()
                .find(|g| g.id == id)
                .is_some_and(shortcut_refresh_failed);
        (keep_open, running_notice, shortcut_failed)
    };
    let (keep_open, running_notice, shortcut_failed) = decision;
    if shortcut_failed {
        set_notice(&window, NoticeKind::ShortcutFail, None);
    }
    if keep_open {
        publish(&window, state);
        return;
    }
    if running_notice && !shortcut_failed {
        set_notice(&window, NoticeKind::Paths, None);
    }
    window.set_mode(AppMode::Shelf);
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
    kind: GameKind,
    running: bool,
    previous_path: &str,
    previous_prefix: &str,
    edited_path: &str,
    edited_prefix: &str,
) -> LaunchPaths {
    if matches!(kind, GameKind::Steam | GameKind::Epic) {
        return LaunchPaths {
            path: previous_path.to_string(),
            prefix: previous_prefix.to_string(),
            keep_open: false,
            running_notice: false,
        };
    }
    let edited_path = edited_path.trim();
    let edited_prefix = if kind == GameKind::Native {
        previous_prefix
    } else {
        edited_prefix.trim()
    };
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
    let prefix_empty = kind == GameKind::Umu && edited_prefix.is_empty();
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

fn has_removable_prefix(game: &Game) -> bool {
    !matches!(game.kind, GameKind::Steam | GameKind::Epic) && !game.prefix.trim().is_empty()
}

fn request_remove(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(id) = action_id(&window, state) else {
        return;
    };
    let app = state.shared();
    if app.live.contains_key(&id) {
        set_notice(&window, NoticeKind::Running, None);
        return;
    }
    let Some(game) = app.library.games.iter().find(|game| game.id == id) else {
        return;
    };
    let has_prefix = has_removable_prefix(game);
    let shared = has_prefix && import::prefix_shared(&app.library.games, &game.prefix, &game.id);
    let path = game.prefix.clone();
    drop(app);
    set_notice(&window, NoticeKind::None, None);
    window.global::<SheetBridge>().set_delete_prefix(false);
    window
        .global::<SheetBridge>()
        .set_delete_has_prefix(has_prefix && !shared);
    window
        .global::<SheetBridge>()
        .set_delete_prefix_shared(shared);
    window
        .global::<SheetBridge>()
        .set_delete_prefix_path(path.into());
    window.global::<SheetBridge>().set_delete_ask(true);
}

fn confirm_remove(ui: &slint::Weak<MainWindow>, state: &AppState, drop_prefix: bool) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(id) = action_id(&window, state) else {
        return;
    };
    let prefix = {
        let mut app = state.shared();
        if app.live.contains_key(&id) {
            set_notice(&window, NoticeKind::Running, None);
            return;
        }
        let Some(index) = app.library.games.iter().position(|game| game.id == id) else {
            return;
        };
        let game = app.library.games.remove(index);
        if !save_library_noticing(&window, &mut app) {
            return;
        }
        let delete = drop_prefix
            && has_removable_prefix(&game)
            && !import::prefix_shared(&app.library.games, &game.prefix, &id);
        delete.then(|| std::path::PathBuf::from(game.prefix))
    };
    let cleared = import::forget_game_files(
        &id,
        &paths::artwork_dir(),
        &paths::applications_dir(),
        prefix.as_deref(),
    );
    window.global::<SheetBridge>().set_delete_ask(false);
    window.set_mode(AppMode::Shelf);
    if state.shared().library.games.is_empty() {
        crate::shelf::request_filter(&window, state, 0);
    } else {
        publish(&window, state);
    }
    let notice = if cleared {
        NoticeKind::None
    } else {
        NoticeKind::CleanupIncomplete
    };
    set_notice(&window, notice, None);
}

fn create_shortcut(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(id) = action_id(&window, state) else {
        return;
    };
    let game = {
        let app = state.shared();
        let Some(game) = app.library.games.iter().find(|game| game.id == id).cloned() else {
            return;
        };
        game
    };
    let Ok(executable) = std::env::current_exe() else {
        set_notice(&window, NoticeKind::ShortcutFail, None);
        return;
    };
    match import::write_shortcut(&game, &paths::applications_dir(), &executable) {
        Ok(_) => set_notice(&window, NoticeKind::Shortcut, None),
        Err(error) => {
            eprintln!("{error}");
            set_notice(&window, NoticeKind::ShortcutFail, None);
        }
    }
}

fn run_tool(ui: &slint::Weak<MainWindow>, state: &AppState, tool: PrefixTool) {
    let Some(window) = ui.upgrade() else { return };
    let Some(id) = action_id(&window, state) else {
        return;
    };
    let game = {
        let app = state.shared();
        let Some(game) = app.library.games.iter().find(|game| game.id == id).cloned() else {
            return;
        };
        game
    };
    if game.kind == GameKind::Steam || game.kind == GameKind::Epic || game.kind == GameKind::Native
    {
        return;
    }
    let (name, refresh) = {
        let app = state.shared();
        (
            arcana::proton::proton_name(&game.proton, &app.settings.default_proton),
            app.settings.umu_auto_update,
        )
    };
    let ui_done = ui.clone();
    let shared_done = state.shared.clone();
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
                    crate::fetch::show_fetch_fail(&window, fail);
                    return;
                }
            };
            window.set_mode(outcome.previous_mode);
            let (defaults, mut tools) = {
                let app = shared_done.lock().expect("shared state");
                (crate::launch_defaults(&app.settings), app.tools.clone())
            };
            tools.umu = ready.umu;
            crate::tool_launch::spawn_prepared_tool(
                &window,
                &game,
                &ready.proton,
                &tools,
                tool,
                &defaults,
                true,
            );
        },
    );
}

fn pick_game_exe(ui: &MainWindow, lang: &str) {
    let current = ui.global::<SheetBridge>().get_edit_path().to_string();
    let all_files = arcana::i18n::label(lang, "All files", "Tous les fichiers");
    let mut dialog = rfd::FileDialog::new();
    if !ui.global::<SheetBridge>().get_edit_native() {
        dialog = dialog.add_filter("Windows", &["exe"]);
    }
    dialog = dialog.add_filter(all_files, &["*"]);
    if let Some(parent) = std::path::Path::new(current.trim()).parent() {
        if parent.is_dir() {
            dialog = dialog.set_directory(parent);
        }
    }
    let Some(file) = dialog.pick_file() else {
        return;
    };
    let path = file.to_string_lossy().to_string();
    ui.global::<SheetBridge>()
        .set_edit_path_missing(exe_missing(&path));
    ui.global::<SheetBridge>().set_edit_path(path.into());
}

fn pick_game_prefix(ui: &MainWindow) {
    let current = ui.global::<SheetBridge>().get_edit_prefix().to_string();
    let mut dialog = rfd::FileDialog::new();
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        dialog = dialog.set_directory(trimmed);
    }
    if let Some(dir) = dialog.pick_folder() {
        ui.global::<SheetBridge>()
            .set_edit_prefix(dir.to_string_lossy().to_string().into());
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_request_options(move || {
        if let Some(ui) = ui_weak.upgrade() {
            open_options(&ui, &ui_state);
        }
    });
    let sheet = ui.global::<SheetBridge>();
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_save_options(move || save_options(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_create_shortcut(move || create_shortcut(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_request_remove(move || request_remove(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_confirm_remove(move |drop_prefix| confirm_remove(&ui_weak, &ui_state, drop_prefix));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_winecfg(move || run_tool(&ui_weak, &ui_state, PrefixTool::Winecfg));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_winetricks(move || run_tool(&ui_weak, &ui_state, PrefixTool::Winetricks));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sheet.on_pick_game_exe(move || {
        if let Some(ui) = ui_weak.upgrade() {
            let lang = ui_state.shared().lang;
            pick_game_exe(&ui, lang);
        }
    });
    let ui_weak = ui.as_weak();
    sheet.on_pick_game_prefix(move || {
        if let Some(ui) = ui_weak.upgrade() {
            pick_game_prefix(&ui);
        }
    });
    let ui_weak = ui.as_weak();
    sheet.on_refresh_exe_warning(move || {
        if let Some(ui) = ui_weak.upgrade() {
            let sheet = ui.global::<SheetBridge>();
            sheet.set_edit_path_missing(exe_missing(&sheet.get_edit_path()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{apply_renamed_title, kept_title, launch_paths, GameKind};

    #[test]
    fn launch_paths_follow_the_options_rules() {
        let missing = launch_paths(
            GameKind::Umu,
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
            GameKind::Umu,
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
            GameKind::Umu,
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
            GameKind::Umu,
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
            GameKind::Umu,
            true,
            "/old/game.exe",
            "/old/prefix",
            "/old/game.exe",
            "/old/prefix",
        );
        assert!(!untouched.running_notice);
        assert!(!untouched.keep_open);

        let steam = launch_paths(GameKind::Steam, false, "123", "", "/nope.exe", "/pfx");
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
