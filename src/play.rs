use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use arcana::import::save_library;
use arcana::launch::{
    any_steam_game_running, is_umu_exe_running, kill_marked_processes, plan_game_with,
    shutdown_steam, spawn, steam_client_is_running, steam_game_is_running, steam_game_is_showing,
    steam_session_poll, steam_session_should_finish, stop_process_group, stop_steam_game,
    STEAM_SESSION_POLL,
};
use arcana::model::GameKind;

use crate::app_state::*;
use crate::shelf::{publish, refresh_card_running, shift_filter, toggle_favorite};
use crate::stage::sync_detail_meta;
use crate::MainWindow;

static GAMEPAD_ON: AtomicBool = AtomicBool::new(true);

pub(crate) fn set_gamepad(on: bool) {
    GAMEPAD_ON.store(on, Ordering::Relaxed);
}

pub(crate) fn spawn_gamepad(ui: slint::Weak<MainWindow>, state: Arc<Mutex<AppState>>) {
    std::thread::spawn(move || {
        let Ok(mut gilrs) = gilrs::Gilrs::new() else {
            return;
        };
        let mut last_stick = Instant::now() - Duration::from_secs(1);
        loop {
            while let Some(gilrs::Event { event, .. }) = gilrs.next_event() {
                let action = match event {
                    gilrs::EventType::ButtonPressed(button, _) => match button {
                        gilrs::Button::DPadLeft => Some(PadAction::Left),
                        gilrs::Button::DPadRight => Some(PadAction::Right),
                        gilrs::Button::DPadUp => Some(PadAction::Up),
                        gilrs::Button::DPadDown => Some(PadAction::Down),
                        gilrs::Button::South => Some(PadAction::Confirm),
                        gilrs::Button::East => Some(PadAction::Back),
                        gilrs::Button::West => Some(PadAction::Options),
                        gilrs::Button::North => Some(PadAction::Favorite),
                        gilrs::Button::Start => Some(PadAction::Fullscreen),
                        gilrs::Button::LeftTrigger => Some(PadAction::FilterPrev),
                        gilrs::Button::RightTrigger => Some(PadAction::FilterNext),
                        _ => None,
                    },
                    gilrs::EventType::AxisChanged(gilrs::Axis::LeftStickX, value, _) => {
                        if value.abs() < 0.55 || last_stick.elapsed() < Duration::from_millis(220) {
                            None
                        } else {
                            last_stick = Instant::now();
                            Some(if value < 0.0 {
                                PadAction::Left
                            } else {
                                PadAction::Right
                            })
                        }
                    }
                    _ => None,
                };
                if let Some(action) = action {
                    if !GAMEPAD_ON.load(Ordering::Relaxed) {
                        continue;
                    }
                    let ui = ui.clone();
                    let state = state.clone();
                    let _ = slint::invoke_from_event_loop(move || apply_pad(&ui, &state, action));
                }
            }
            gilrs.inc();
            std::thread::sleep(Duration::from_millis(16));
        }
    });
}

pub(crate) enum PadAction {
    Left,
    Right,
    Up,
    Down,
    Confirm,
    Back,
    Options,
    Favorite,
    Fullscreen,
    FilterPrev,
    FilterNext,
}

fn apply_pad(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>, action: PadAction) {
    let Some(ui) = ui.upgrade() else {
        return;
    };
    if !ui.get_window_focused() {
        // The shortcut scope lost focus to the search field. One press gives
        // the keyboard back. The action waits for the next press.
        if ui.get_onboarding_open() && ui.get_onboarding_search_focused() {
            ui.set_onboarding_restore_keys(true);
        }
        return;
    }
    if ui.get_onboarding_open() {
        if ui.get_onboarding_finishing() {
            return;
        }
        match action {
            PadAction::Fullscreen => {
                let mut app = state.lock().expect("library");
                app.fullscreen = !app.fullscreen;
                let enabled = app.fullscreen;
                drop(app);
                ui.window().set_fullscreen(enabled);
            }
            PadAction::Back => {
                if ui.get_onboarding_skip_confirm() {
                    ui.invoke_onboarding_cancel_skip();
                } else if ui.get_onboarding_can_go_back() && !ui.get_onboarding_proton_busy() {
                    ui.invoke_onboarding_prev_step();
                } else if ui.get_onboarding_step() == 0 {
                    ui.invoke_onboarding_request_skip();
                }
            }
            PadAction::Confirm => {
                if ui.get_onboarding_skip_confirm() {
                    ui.invoke_onboarding_confirm_skip();
                } else if ui.get_onboarding_step() == 3 {
                    if !ui.get_onboarding_proton_busy() {
                        ui.invoke_onboarding_finish();
                    }
                } else {
                    ui.invoke_onboarding_next_step();
                }
            }
            PadAction::Left
                if !ui.get_onboarding_skip_confirm() && ui.get_onboarding_step() == 1 =>
            {
                let next = (ui.get_onboarding_faugus_mode() - 1).max(0);
                ui.invoke_onboarding_pick_faugus_mode(next);
            }
            PadAction::Right
                if !ui.get_onboarding_skip_confirm() && ui.get_onboarding_step() == 1 =>
            {
                let next = (ui.get_onboarding_faugus_mode() + 1).min(2);
                ui.invoke_onboarding_pick_faugus_mode(next);
            }
            _ => {}
        }
        return;
    }
    if ui.get_hidden_pin_open() {
        match action {
            PadAction::Back => ui.invoke_hidden_pin_cancel(),
            _ if ui.get_hidden_pin_busy() => {}
            PadAction::Left => ui.invoke_hidden_pin_move(-1, 0),
            PadAction::Right => ui.invoke_hidden_pin_move(1, 0),
            PadAction::Up => ui.invoke_hidden_pin_move(0, -1),
            PadAction::Down => ui.invoke_hidden_pin_move(0, 1),
            PadAction::Confirm => ui.invoke_hidden_pin_press(),
            _ => {}
        }
        return;
    }
    match action {
        PadAction::Fullscreen => {
            let mut app = state.lock().expect("library");
            app.fullscreen = !app.fullscreen;
            let enabled = app.fullscreen;
            drop(app);
            ui.window().set_fullscreen(enabled);
        }
        PadAction::Back => match ui.get_mode() {
            MODE_LAUNCHING => ui.invoke_cancel_launch(),
            MODE_SHELF => {
                if ui.get_confirm_stop() {
                    ui.invoke_cancel_confirm_stop();
                }
            }
            _ => ui.invoke_close_panel(),
        },
        PadAction::Left if ui.get_mode() == MODE_SHELF => ui.invoke_select(ui.get_selected() - 1),
        PadAction::Right if ui.get_mode() == MODE_SHELF => ui.invoke_select(ui.get_selected() + 1),
        PadAction::Left | PadAction::Right | PadAction::Up | PadAction::Down => {}
        PadAction::Confirm => match ui.get_mode() {
            MODE_OPTIONS => ui.invoke_save_options(),
            MODE_ADD => ui.invoke_confirm_add(),
            MODE_SHOTS => ui.invoke_close_panel(),
            MODE_SETTINGS => ui.invoke_save_settings(),
            MODE_VISUALS => ui.invoke_save_visuals(),
            MODE_LAUNCHING => {}
            _ => ui.invoke_play(),
        },
        PadAction::Options => {
            if ui.get_mode() == MODE_SHELF {
                ui.invoke_request_options();
            }
        }
        PadAction::Favorite => toggle_favorite(&ui, state),
        PadAction::FilterPrev => shift_filter(&ui, state, -1),
        PadAction::FilterNext => shift_filter(&ui, state, 1),
    }
}

fn play_selected(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    if window.get_mode() != MODE_SHELF {
        return;
    }
    let id = {
        let app = state.lock().expect("library");
        let Some(id) = selected_id(&app) else {
            return;
        };
        id
    };

    // If this game is already running, handle 2-step Stop ("Arrêter" -> "Confirmer ?")
    let stop_action = {
        let mut app = state.lock().expect("library");
        if let Some(session) = app.live.get(&id) {
            let steam_app = app
                .library
                .games
                .iter()
                .find(|game| game.id == id)
                .and_then(|game| (game.kind == GameKind::Steam).then(|| game.path.clone()));
            let targets = (session.pgid, session.pre_pgid, steam_app);
            let already_armed = app
                .confirm_stop_for
                .as_ref()
                .map(|(cid, at)| cid == &id && at.elapsed() < STOP_CONFIRM_WINDOW)
                .unwrap_or(false);
            if already_armed {
                app.confirm_stop_for = None;
                Some(Some(targets))
            } else {
                app.confirm_stop_for = Some((id.clone(), Instant::now()));
                Some(None)
            }
        } else {
            app.confirm_stop_for = None;
            None
        }
    };

    if let Some(action) = stop_action {
        match action {
            Some((pgid, pre_pgid, steam_app)) => {
                window.set_confirm_stop(false);
                if let Some(app_id) = steam_app {
                    stop_steam_game(&app_id);
                } else {
                    stop_process_group(pgid, pre_pgid);
                    kill_marked_processes(&id);
                }
            }
            None => {
                window.set_confirm_stop(true);
                let ui_clone = ui.clone();
                let state_clone = state.clone();
                let armed_id = id.clone();
                slint::Timer::single_shot(STOP_CONFIRM_WINDOW, move || {
                    let expired = {
                        let mut app = state_clone.lock().expect("library");
                        if app
                            .confirm_stop_for
                            .as_ref()
                            .map(|(cid, at)| {
                                cid == &armed_id
                                    && at.elapsed()
                                        >= STOP_CONFIRM_WINDOW
                                            .saturating_sub(Duration::from_millis(50))
                            })
                            .unwrap_or(false)
                        {
                            app.confirm_stop_for = None;
                            true
                        } else {
                            false
                        }
                    };
                    if expired {
                        if let Some(w) = ui_clone.upgrade() {
                            w.set_confirm_stop(false);
                        }
                    }
                });
            }
        }
        return;
    }
    window.set_confirm_stop(false);

    let game = {
        let app = state.lock().expect("library");
        let Some(game) = app.library.games.iter().find(|game| game.id == id).cloned() else {
            return;
        };
        game
    };
    if game.is_locked() {
        window.set_notice(NOTICE_MISSING);
        publish(&window, state);
        return;
    }
    if game.kind == GameKind::Native {
        if game.linux_direct() {
            let (defaults, tools) = {
                let app = state.lock().expect("library");
                (crate::launch_defaults(&app.settings), app.tools.clone())
            };
            let plan = match plan_game_with(&game, None, &tools, &defaults) {
                Ok(plan) => plan,
                Err(_) => {
                    window.set_notice(NOTICE_START);
                    return;
                }
            };
            begin_launch(ui, state, &window, id, &game, plan);
            return;
        }
        let refresh = state.lock().expect("library").settings.umu_auto_update;
        let ui_done = ui.clone();
        let state_done = state.clone();
        let id_done = id.clone();
        let game_done = game.clone();
        crate::fetch::start_linux(ui.clone(), game.title.clone(), refresh, move |outcome| {
            let Some(window) = ui_done.upgrade() else {
                return;
            };
            let ready = match outcome.result {
                Ok(ready) => ready,
                Err(fail) => {
                    window.set_mode(outcome.previous_mode);
                    match fail {
                        crate::fetch::FetchFail::Proton => window.set_notice(NOTICE_PROTON),
                        crate::fetch::FetchFail::Umu => window.set_notice(NOTICE_UMU),
                        crate::fetch::FetchFail::Cancelled => {}
                    }
                    return;
                }
            };
            let (defaults, mut tools) = {
                let app = state_done.lock().expect("library");
                (crate::launch_defaults(&app.settings), app.tools.clone())
            };
            tools.umu = ready.umu;
            let plan = match plan_game_with(&game_done, None, &tools, &defaults) {
                Ok(plan) => plan,
                Err(_) => {
                    window.set_mode(outcome.previous_mode);
                    window.set_notice(NOTICE_START);
                    return;
                }
            };
            begin_launch(&ui_done, &state_done, &window, id_done, &game_done, plan);
        });
        return;
    }
    if game.kind == GameKind::Umu {
        let (name, refresh) = {
            let app = state.lock().expect("library");
            (
                arcana::proton::proton_name(&game.proton, &app.settings.default_proton),
                app.settings.umu_auto_update,
            )
        };
        let ui_done = ui.clone();
        let state_done = state.clone();
        let id_done = id.clone();
        let game_done = game.clone();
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
                        match fail {
                            crate::fetch::FetchFail::Proton => window.set_notice(NOTICE_PROTON),
                            crate::fetch::FetchFail::Umu => window.set_notice(NOTICE_UMU),
                            crate::fetch::FetchFail::Cancelled => {}
                        }
                        return;
                    }
                };
                let (defaults, mut tools) = {
                    let app = state_done.lock().expect("library");
                    (crate::launch_defaults(&app.settings), app.tools.clone())
                };
                tools.umu = ready.umu;
                let plan = match plan_game_with(&game_done, Some(&ready.proton), &tools, &defaults)
                {
                    Ok(plan) => plan,
                    Err(_) => {
                        window.set_mode(outcome.previous_mode);
                        window.set_notice(NOTICE_START);
                        return;
                    }
                };
                begin_launch(&ui_done, &state_done, &window, id_done, &game_done, plan);
            },
        );
        return;
    }
    let (defaults, tools) = {
        let app = state.lock().expect("library");
        (crate::launch_defaults(&app.settings), app.tools.clone())
    };
    let plan = match plan_game_with(&game, None, &tools, &defaults) {
        Ok(plan) => plan,
        Err(_) => {
            window.set_notice(NOTICE_START);
            return;
        }
    };
    begin_launch(ui, state, &window, id, &game, plan);
}

fn begin_launch(
    ui: &slint::Weak<MainWindow>,
    state: &Arc<Mutex<AppState>>,
    window: &MainWindow,
    id: String,
    game: &arcana::model::Game,
    plan: arcana::launch::CommandPlan,
) {
    let tracks = plan.tracks_session;
    let is_steam = game.kind == GameKind::Steam;
    match spawn(&plan) {
        Ok(mut spawned) => {
            window.set_notice(0);
            let shown_at = Instant::now();
            let overlay = LaunchOverlay {
                id: id.clone(),
                is_steam,
                shown_at,
                prefix: game.prefix.clone(),
                exe_path: game.path.clone(),
            };
            {
                let mut app = state.lock().expect("library");
                let prev_last_played = game.last_played.clone();
                touch_last_played(&mut app.library, &id);
                if tracks {
                    app.live.insert(
                        id.clone(),
                        LiveSession {
                            started: Instant::now(),
                            pgid: spawned.pgid,
                            pre_pgid: spawned.pre_pgid,
                            prev_last_played,
                            cancelled: false,
                        },
                    );
                }
                app.launching = Some(overlay.clone());
                if app.settings.auto_close_on_launch {
                    app.hide_on_launch = true;
                }
                let _ = save_library(&app.library_path, &app.library);
            }
            window.set_launching_title(game.title.clone().into());
            window.set_mode(MODE_LAUNCHING);
            {
                let app = state.lock().expect("library");
                refresh_card_running(&window, &app, &id);
                let _ = sync_detail_meta(&window, &app);
            }
            spawn_launch_watcher(overlay, ui.clone(), state.clone());
            if tracks && is_steam {
                let app_id = game.path.clone();
                let adopt = !steam_client_is_running();
                let pid = spawned.child.id();
                if adopt {
                    state.lock().expect("library").steam_client = Some(pid);
                }
                let state_reap = state.clone();
                std::thread::spawn(move || {
                    let _ = spawned.child.wait();
                    let mut app = state_reap.lock().expect("library");
                    if app.steam_client == Some(pid) {
                        app.steam_client = None;
                    }
                });
                watch_steam_game(app_id, id, ui.clone(), state.clone());
            } else if tracks {
                watch_game(spawned.child, id, ui.clone(), state.clone());
            } else {
                std::thread::spawn(move || {
                    let _ = spawned.child.wait();
                });
            }
        }
        Err(_) => window.set_notice(NOTICE_START),
    }
}

fn cancel_launch(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let fetch_mode = crate::fetch::cancel_fetch();
    let install_mode = crate::install_client::cancel_install(state);
    let taken = {
        let mut app = state.lock().expect("library");
        let Some(overlay) = app.launching.take() else {
            drop(app);
            if let Some(window) = ui.upgrade() {
                window.set_launch_fetch(false);
                window.set_launch_install(false);
                window.set_launch_note(slint::SharedString::new());
                if let Some(mode) = fetch_mode.or(install_mode) {
                    window.set_mode(mode);
                }
            }
            return;
        };
        let mut kill_targets = None;
        let mut restore_last = None;
        let steam_app = overlay.is_steam.then(|| overlay.exe_path.clone());
        if let Some(session) = app.live.get_mut(&overlay.id) {
            session.cancelled = true;
            kill_targets = Some((session.pgid, session.pre_pgid));
            restore_last = Some(session.prev_last_played.clone());
        }
        if let Some(prev) = restore_last {
            if let Some(game) = app.library.games.iter_mut().find(|g| g.id == overlay.id) {
                game.last_played = prev;
            }
            let _ = save_library(&app.library_path, &app.library);
        }
        Some((overlay.id, steam_app, kill_targets))
    };

    let Some((id, steam_app, kill_targets)) = taken else {
        return;
    };
    if let Some(app_id) = steam_app {
        stop_steam_game(&app_id);
    } else {
        if let Some((pgid, pre_pgid)) = kill_targets {
            stop_process_group(pgid, pre_pgid);
        }
        kill_marked_processes(&id);
    }
    if let Some(window) = ui.upgrade() {
        if window.get_mode() == MODE_LAUNCHING {
            window.set_mode(MODE_SHELF);
        }
        let app = state.lock().expect("library");
        refresh_card_running(&window, &app, &id);
        let _ = sync_detail_meta(&window, &app);
    }
}

fn spawn_launch_watcher(
    overlay: LaunchOverlay,
    ui: slint::Weak<MainWindow>,
    state: Arc<Mutex<AppState>>,
) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(300));
        let status = {
            let app = state.lock().expect("library");
            let still_active = app
                .launching
                .as_ref()
                .map(|cur| cur.id == overlay.id && cur.shown_at == overlay.shown_at)
                .unwrap_or(false);
            if !still_active {
                return;
            }
            let exited_early = !overlay.is_steam && !app.live.contains_key(&overlay.id);
            exited_early
        };

        let elapsed = overlay.shown_at.elapsed();
        let child_ready = !status && overlay.is_steam && steam_game_is_showing(&overlay.exe_path);
        if !status && !child_ready && elapsed < Duration::from_millis(1000) {
            continue;
        }

        let exe_ready =
            !status && !overlay.is_steam && is_umu_exe_running(&overlay.prefix, &overlay.exe_path);
        let max_wait = if overlay.is_steam {
            // The game process exists through Proton boot and shader replay,
            // before its window is on screen. Cancel still closes immediately.
            Duration::from_secs(600)
        } else {
            Duration::from_secs(20)
        };
        let timed_out = elapsed >= max_wait;
        let close_without_focus = status || exe_ready || child_ready || timed_out;

        let ui_handle = ui.clone();
        let state_handle = state.clone();
        let ov_id = overlay.id.clone();
        let ov_shown = overlay.shown_at;
        let steam = overlay.is_steam;
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_handle.upgrade() else {
                return;
            };
            let focus_lost = !steam && !window.get_window_focused();
            if !(close_without_focus || focus_lost) {
                return;
            }
            let should_close = {
                let mut app = state_handle.lock().expect("library");
                if app
                    .launching
                    .as_ref()
                    .map(|cur| cur.id == ov_id && cur.shown_at == ov_shown)
                    .unwrap_or(false)
                {
                    app.launching = None;
                    true
                } else {
                    false
                }
            };
            if should_close {
                if window.get_mode() == MODE_LAUNCHING {
                    window.set_mode(MODE_SHELF);
                }
                {
                    let app = state_handle.lock().expect("library");
                    refresh_card_running(&window, &app, &ov_id);
                    let _ = sync_detail_meta(&window, &app);
                }
                hide_after_launch_overlay(&window, &state_handle, &ov_id);
            }
        });
        if close_without_focus {
            return;
        }
    });
}

fn watch_game(
    mut child: std::process::Child,
    id: String,
    ui: slint::Weak<MainWindow>,
    state: Arc<Mutex<AppState>>,
) {
    std::thread::spawn(move || {
        let _ = child.wait();
        finish_session(id, ui, state);
    });
}

fn watch_steam_game(
    app_id: String,
    id: String,
    ui: slint::Weak<MainWindow>,
    state: Arc<Mutex<AppState>>,
) {
    std::thread::spawn(move || {
        let started = Instant::now();
        let mut seen = false;
        let mut absent_since: Option<Instant> = None;
        loop {
            std::thread::sleep(STEAM_SESSION_POLL);
            let stop = {
                let app = state.lock().expect("library");
                match app.live.get(&id) {
                    None => return,
                    Some(session) => session.cancelled,
                }
            };
            if stop {
                if steam_game_is_running(&app_id) {
                    continue;
                }
                finish_session(id, ui, state);
                return;
            }
            let (seen_now, running) = steam_session_poll(&app_id, seen);
            seen = seen_now;
            if running {
                absent_since = None;
            } else if seen {
                absent_since.get_or_insert_with(Instant::now);
            }
            let absent_for = absent_since
                .map(|since| since.elapsed())
                .unwrap_or_default();
            if steam_session_should_finish(seen, running, absent_for, started.elapsed()) {
                finish_session(id, ui, state);
                return;
            }
        }
    });
}

fn finish_session(id: String, ui: slint::Weak<MainWindow>, state: Arc<Mutex<AppState>>) {
    let _ = slint::invoke_from_event_loop(move || {
        let mut close_launch_screen = false;
        let steam_shutdown = {
            let mut app = state.lock().expect("library");
            if app
                .confirm_stop_for
                .as_ref()
                .map(|(cid, _)| cid == &id)
                .unwrap_or(false)
            {
                app.confirm_stop_for = None;
            }
            if app
                .launching
                .as_ref()
                .map(|cur| cur.id == id)
                .unwrap_or(false)
            {
                app.launching = None;
                close_launch_screen = true;
            }
            let Some(session) = app.live.remove(&id) else {
                return;
            };
            if !session.cancelled {
                let elapsed = session.started.elapsed().as_secs();
                if let Some(game) = app.library.games.iter_mut().find(|game| game.id == id) {
                    note_session(game, elapsed);
                }
                let _ = save_library(&app.library_path, &app.library);
            }
            owned_steam_shutdown(&mut app)
        };
        if let Some(steam) = steam_shutdown {
            shutdown_steam(&steam);
        }
        if let Some(window) = ui.upgrade() {
            window.set_confirm_stop(false);
            if close_launch_screen && window.get_mode() == MODE_LAUNCHING {
                window.set_mode(MODE_SHELF);
            }
            {
                let app = state.lock().expect("library");
                refresh_card_running(&window, &app, &id);
                let _ = sync_detail_meta(&window, &app);
            }
            let action = {
                let app = state.lock().expect("library");
                if !app.live.is_empty() {
                    AfterHide::Nothing
                } else {
                    after_hide_on_launch(
                        app.hide_on_launch,
                        app.settings.system_tray,
                        window.window().is_visible(),
                    )
                }
            };
            match action {
                AfterHide::Reveal => reveal_window(&window, &state),
                AfterHide::Quit => {
                    let _ = slint::quit_event_loop();
                }
                AfterHide::Nothing => {}
            }
        }
    });
}

fn owned_steam_shutdown(app: &mut AppState) -> Option<std::path::PathBuf> {
    if !app.settings.quit_steam_on_close || app.steam_client.is_none() {
        return None;
    }
    let steam_left = app.live.keys().any(|id| {
        app.library
            .games
            .iter()
            .any(|game| game.id == *id && game.kind == GameKind::Steam)
    });
    if steam_left || any_steam_game_running() {
        return None;
    }
    app.steam_client = None;
    Some(app.tools.steam.clone())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterHide {
    Reveal,
    Quit,
    Nothing,
}

fn after_hide_on_launch(hide_on_launch: bool, tray: bool, visible: bool) -> AfterHide {
    if !hide_on_launch || visible {
        AfterHide::Nothing
    } else if tray {
        AfterHide::Reveal
    } else {
        AfterHide::Quit
    }
}

fn hide_after_launch_overlay(window: &MainWindow, state: &Arc<Mutex<AppState>>, id: &str) {
    let hide = {
        let app = state.lock().expect("library");
        app.hide_on_launch && app.live.contains_key(id)
    };
    if hide {
        let _ = window.window().hide();
    }
}

pub(crate) fn reveal_window(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    state.lock().expect("library").hide_on_launch = false;
    let _ = ui.window().show();
    consume_start_fullscreen(ui, state);
    if state.lock().expect("library").fullscreen {
        ui.window().set_fullscreen(true);
    }
}

pub(crate) fn consume_start_fullscreen(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let apply = {
        let mut app = state.lock().expect("library");
        if !app.fullscreen_pending {
            false
        } else {
            app.fullscreen_pending = false;
            app.fullscreen = true;
            true
        }
    };
    if apply {
        ui.window().set_fullscreen(true);
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_play(move || play_selected(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_cancel_launch(move || cancel_launch(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_cancel_confirm_stop(move || {
        ui_state.lock().expect("library").confirm_stop_for = None;
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_confirm_stop(false);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_toggle_fullscreen(move || {
        let mut state = ui_state.lock().expect("library");
        state.fullscreen = !state.fullscreen;
        let enabled = state.fullscreen;
        drop(state);
        if let Some(ui) = ui_weak.upgrade() {
            ui.window().set_fullscreen(enabled);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{after_hide_on_launch, AfterHide};

    #[test]
    fn after_hide_on_launch_reveals_when_tray_and_still_hidden() {
        assert_eq!(after_hide_on_launch(true, true, false), AfterHide::Reveal);
    }

    #[test]
    fn after_hide_on_launch_quits_when_hidden_without_tray() {
        assert_eq!(after_hide_on_launch(true, false, false), AfterHide::Quit);
    }

    #[test]
    fn after_hide_on_launch_does_nothing_when_already_shown() {
        assert_eq!(after_hide_on_launch(true, true, true), AfterHide::Nothing);
        assert_eq!(after_hide_on_launch(true, false, true), AfterHide::Nothing);
    }

    #[test]
    fn after_hide_on_launch_does_nothing_when_flag_was_cleared() {
        assert_eq!(after_hide_on_launch(false, true, false), AfterHide::Nothing);
        assert_eq!(
            after_hide_on_launch(false, false, false),
            AfterHide::Nothing
        );
    }
}
