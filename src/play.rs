use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use arcana::epic::{
    epic_game_is_running, stop_epic_game, wait_epic_session, EpicSessionEnd, EpicWaitControl,
};
use arcana::launch::{
    any_steam_game_running, is_umu_exe_running, kill_marked_processes, plan_game_with,
    shutdown_steam, spawn, steam_client_is_running, steam_game_is_showing, stop_process_group,
    stop_steam_game, wait_steam_session, SteamSessionEnd, SteamWaitControl,
};
use arcana::model::GameKind;
use arcana::runtime::{game_prepare, GamePrepare};
use arcana::session::{session_decision, SessionDecision, SessionEnd};
use arcana::steam_library::any_steam_update_running;

use crate::app_state::*;
use crate::shelf::{publish, refresh_card_running};
use crate::stage::sync_detail_meta;
use crate::{AppMode, LaunchBridge, MainWindow, NoticeKind};

fn play_selected(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    if window.get_mode() != AppMode::Shelf {
        return;
    }
    let Some(id) = selected_id(&state.ui()) else {
        return;
    };

    play_game(&window, state, id, false);
}

pub(crate) fn play_game(window: &MainWindow, state: &AppState, id: String, confirmed_stop: bool) {
    let ui = window.as_weak();
    // If this game is already running, handle 2-step Stop ("Arrêter" -> "Confirmer ?")
    let stop_action = {
        let shared = state.shared();
        let mut ui_st = state.ui_mut();
        if let Some(session) = shared.live.get(&id) {
            let (steam_app, epic_app) = shared
                .library
                .games
                .iter()
                .find(|game| game.id == id)
                .map(|game| {
                    (
                        (game.kind == GameKind::Steam).then(|| game.path.clone()),
                        (game.kind == GameKind::Epic).then(|| game.path.clone()),
                    )
                })
                .unwrap_or((None, None));
            let targets = (session.pgid, session.pre_pgid, steam_app, epic_app);
            let already_armed = ui_st
                .confirm_stop_for
                .as_ref()
                .map(|(cid, at)| cid == &id && at.elapsed() < STOP_CONFIRM_WINDOW)
                .unwrap_or(false);
            if confirmed_stop || already_armed {
                ui_st.confirm_stop_for = None;
                Some(Some(targets))
            } else {
                ui_st.confirm_stop_for = Some((id.clone(), Instant::now()));
                Some(None)
            }
        } else {
            ui_st.confirm_stop_for = None;
            None
        }
    };

    if let Some(action) = stop_action {
        match action {
            Some((pgid, pre_pgid, steam_app, epic_app)) => {
                window.set_confirm_stop(false);
                if let Some(app_id) = steam_app {
                    stop_steam_game(&app_id);
                } else if let Some(identity) = epic_app {
                    stop_epic_game(&identity);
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
                        let mut ui_st = state_clone.ui_mut();
                        if ui_st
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
                            ui_st.confirm_stop_for = None;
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
    if confirmed_stop {
        return;
    }
    window.set_confirm_stop(false);

    let game = {
        let app = state.shared();
        let Some(game) = app.library.games.iter().find(|game| game.id == id).cloned() else {
            return;
        };
        game
    };
    // A file can disappear or return between rendering and activation.
    if game.is_locked()
        || (selected_id(&state.ui()).as_ref() == Some(&id) && window.get_current_locked())
    {
        publish(window, state);
        crate::panels::open_game_options(window, state, id);
        return;
    }
    let (prep, refresh) = {
        let app = state.shared();
        (
            game_prepare(&game, &app.settings),
            app.settings.umu_auto_update,
        )
    };
    match prep {
        GamePrepare::Direct => {
            let (defaults, tools) = {
                let app = state.shared();
                (crate::launch_defaults(&app.settings), app.tools.clone())
            };
            let plan = match plan_game_with(&game, None, &tools, &defaults) {
                Ok(plan) => plan,
                Err(_) => {
                    set_notice(window, NoticeKind::Start, None);
                    return;
                }
            };
            begin_launch(&ui, state, window, id, &game, plan);
        }
        GamePrepare::LinuxRuntime | GamePrepare::Proton(_) => {
            let ui_done = ui.clone();
            let shared_done = state.shared.clone();
            let id_done = id.clone();
            let game_done = game.clone();
            let needs_proton = matches!(prep, GamePrepare::Proton(_));
            let finish = move |outcome: crate::fetch::FetchOutcome| {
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
                let (defaults, mut tools) = {
                    let app = shared_done.lock().expect("shared state");
                    (crate::launch_defaults(&app.settings), app.tools.clone())
                };
                tools.umu = ready.umu;
                let proton = needs_proton.then_some(ready.proton.as_path());
                let plan = match plan_game_with(&game_done, proton, &tools, &defaults) {
                    Ok(plan) => plan,
                    Err(_) => {
                        window.set_mode(outcome.previous_mode);
                        set_notice(&window, NoticeKind::Start, None);
                        return;
                    }
                };
                with_app_state(&shared_done, |state| {
                    begin_launch(&ui_done, state, &window, id_done, &game_done, plan);
                });
            };
            let proton = match prep {
                GamePrepare::LinuxRuntime => None,
                GamePrepare::Proton(name) => Some(name),
                GamePrepare::Direct => unreachable!(),
            };
            crate::fetch::start_game(ui, id, game.title, proton, refresh, finish);
        }
    }
}

pub(crate) fn show_game_launch(window: &MainWindow, id: &str, title: &str) {
    let launch = window.global::<LaunchBridge>();
    launch.set_launching_id(id.into());
    launch.set_launching_title(title.into());
    launch.set_launch_install(false);
    launch.set_launch_note(slint::SharedString::new());
    window.set_mode(AppMode::Launching);
}

fn begin_launch(
    ui: &slint::Weak<MainWindow>,
    state: &AppState,
    window: &MainWindow,
    id: String,
    game: &arcana::model::Game,
    plan: arcana::launch::CommandPlan,
) {
    let tracks = plan.tracks_session;
    let is_steam = game.kind == GameKind::Steam;
    let is_epic = game.kind == GameKind::Epic && !arcana::epic::is_launcher(&game.path);
    match spawn(&plan) {
        Ok(mut spawned) => {
            set_notice(window, NoticeKind::None, None);
            let shown_at = Instant::now();
            let overlay = LaunchOverlay {
                id: id.clone(),
                is_steam,
                is_epic,
                shown_at,
                prefix: game.prefix.clone(),
                exe_path: game.path.clone(),
                log_path: plan.log_path.clone(),
            };
            let hide_on_launch = {
                let mut app = state.shared();
                let prev_last_played = game.last_played.clone();
                touch_last_played(&mut app.library, &id);
                if tracks {
                    app.live.insert(
                        id.clone(),
                        LiveSession {
                            started: Instant::now(),
                            launched_at: now_unix(),
                            pgid: spawned.pgid,
                            pre_pgid: spawned.pre_pgid,
                            prev_last_played,
                            cancelled: false,
                        },
                    );
                }
                app.launching = Some(overlay.clone());
                yield_pad_to_game(&app);
                let auto_close = app.settings.auto_close_on_launch;
                save_library_noticing(window, &mut app);
                auto_close
            };
            if hide_on_launch {
                state.ui_mut().hide_on_launch = true;
            }
            if window.get_mode() != AppMode::Launching {
                show_game_launch(window, &id, &game.title);
            }
            crate::stage::sync_session_art(window, state);
            refresh_card_running(window, state, &id);
            let _ = sync_detail_meta(window, state);
            spawn_launch_watcher(overlay, ui.clone(), state.shared.clone());
            if tracks && is_steam {
                let app_id = game.path.clone();
                let adopt = !steam_client_is_running();
                let pid = spawned.child.id();
                if adopt {
                    state.shared().steam_client = Some(pid);
                }
                let shared_reap = state.shared.clone();
                std::thread::spawn(move || {
                    let _ = spawned.child.wait();
                    let mut app = shared_reap.lock().expect("shared state");
                    if app.steam_client == Some(pid) {
                        app.steam_client = None;
                    }
                });
                watch_steam_game(app_id, id, ui.clone(), state.shared.clone());
            } else if tracks && is_epic {
                let identity = game.path.clone();
                let mut child = spawned.child;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                watch_epic_game(identity, id, ui.clone(), state.shared.clone());
            } else if tracks {
                watch_game(spawned.child, id, ui.clone(), state.shared.clone());
            } else {
                std::thread::spawn(move || {
                    let _ = spawned.child.wait();
                });
            }
        }
        Err(_) => {
            window.set_mode(AppMode::Shelf);
            set_notice(window, NoticeKind::Start, plan.log_path.as_deref());
        }
    }
}

fn cancel_launch(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let fetch_mode = crate::fetch::cancel_fetch();
    let install_mode = crate::install_client::cancel_install(state);
    let Some(window) = ui.upgrade() else {
        return;
    };
    let taken = {
        let mut app = state.shared();
        let Some(overlay) = app.launching.take() else {
            drop(app);
            let launch = window.global::<LaunchBridge>();
            launch.set_launch_fetch(false);
            launch.set_launch_install(false);
            launch.set_launch_note(slint::SharedString::new());
            if let Some(mode) = fetch_mode.or(install_mode) {
                window.set_mode(mode);
            }
            return;
        };
        let mut kill_targets = None;
        let mut restore_last = None;
        let steam_app = overlay.is_steam.then(|| overlay.exe_path.clone());
        let epic_app = overlay.is_epic.then(|| overlay.exe_path.clone());
        if let Some(session) = app.live.get_mut(&overlay.id) {
            session.cancelled = true;
            kill_targets = Some((session.pgid, session.pre_pgid));
            restore_last = Some(session.prev_last_played.clone());
        }
        if let Some(prev) = restore_last {
            if let Some(game) = app.library.games.iter_mut().find(|g| g.id == overlay.id) {
                game.last_played = prev;
            }
            save_library_noticing(&window, &mut app);
        }
        yield_pad_to_game(&app);
        Some((overlay.id, steam_app, epic_app, kill_targets))
    };

    let Some((id, steam_app, epic_app, kill_targets)) = taken else {
        return;
    };
    if let Some(app_id) = steam_app {
        stop_steam_game(&app_id);
    } else if let Some(identity) = epic_app {
        stop_epic_game(&identity);
        if let Some((pgid, pre_pgid)) = kill_targets {
            stop_process_group(pgid, pre_pgid);
        }
    } else {
        if let Some((pgid, pre_pgid)) = kill_targets {
            stop_process_group(pgid, pre_pgid);
        }
        kill_marked_processes(&id);
    }
    if let Some(window) = ui.upgrade() {
        if window.get_mode() == AppMode::Launching {
            window.set_mode(AppMode::Shelf);
        }
        refresh_card_running(&window, state, &id);
        let _ = sync_detail_meta(&window, state);
    }
}

fn spawn_launch_watcher(
    overlay: LaunchOverlay,
    ui: slint::Weak<MainWindow>,
    shared: Arc<Mutex<SharedState>>,
) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(300));
        let status = {
            let app = shared.lock().expect("shared state");
            let still_active = app
                .launching
                .as_ref()
                .map(|cur| cur.id == overlay.id && cur.shown_at == overlay.shown_at)
                .unwrap_or(false);
            if !still_active {
                return;
            }
            let store_launch = overlay.is_steam || overlay.is_epic;
            !store_launch && !app.live.contains_key(&overlay.id)
        };

        let elapsed = overlay.shown_at.elapsed();
        let child_ready = !status
            && (overlay.is_steam && steam_game_is_showing(&overlay.exe_path)
                || overlay.is_epic && epic_game_is_running(&overlay.exe_path));
        if !status && !child_ready && elapsed < Duration::from_millis(1000) {
            continue;
        }

        let exe_ready = !status
            && !overlay.is_steam
            && !overlay.is_epic
            && is_umu_exe_running(&overlay.prefix, &overlay.exe_path);
        let max_wait = if overlay.is_steam || overlay.is_epic {
            // The game process exists through Proton boot and shader replay,
            // before its window is on screen. Cancel still closes immediately.
            Duration::from_secs(600)
        } else {
            Duration::from_secs(20)
        };
        let timed_out = elapsed >= max_wait;
        let close_without_focus = status || exe_ready || child_ready || timed_out;

        let ui_handle = ui.clone();
        let shared_handle = shared.clone();
        let ov_id = overlay.id.clone();
        let ov_shown = overlay.shown_at;
        let store_launch = overlay.is_steam || overlay.is_epic;
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_handle.upgrade() else {
                return;
            };
            let focus_lost = !store_launch && !crate::gamepad::window_active();
            if !(close_without_focus || focus_lost) {
                return;
            }
            let should_close = {
                let mut app = shared_handle.lock().expect("shared state");
                if app
                    .launching
                    .as_ref()
                    .map(|cur| cur.id == ov_id && cur.shown_at == ov_shown)
                    .unwrap_or(false)
                {
                    app.launching = None;
                    yield_pad_to_game(&app);
                    true
                } else {
                    false
                }
            };
            if should_close {
                if window.get_mode() == AppMode::Launching {
                    window.set_mode(AppMode::Shelf);
                }
                with_app_state(&shared_handle, |state| {
                    refresh_card_running(&window, state, &ov_id);
                    let _ = sync_detail_meta(&window, state);
                    hide_after_launch_overlay(&window, state, &ov_id);
                });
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
    shared: Arc<Mutex<SharedState>>,
) {
    std::thread::spawn(move || {
        let _ = child.wait();
        finish_session(id, ui, shared, None, None);
    });
}

fn watch_epic_game(
    identity: String,
    id: String,
    ui: slint::Weak<MainWindow>,
    shared: Arc<Mutex<SharedState>>,
) {
    std::thread::spawn(move || {
        let end = wait_epic_session(&identity, || {
            let app = shared.lock().expect("shared state");
            match app.live.get(&id) {
                None => EpicWaitControl::Abort,
                Some(session) if session.cancelled => EpicWaitControl::Cancelled,
                Some(_) => EpicWaitControl::Continue,
            }
        });
        if end != EpicSessionEnd::Aborted {
            finish_session(id, ui, shared, None, Some(end));
        }
    });
}

fn watch_steam_game(
    app_id: String,
    id: String,
    ui: slint::Weak<MainWindow>,
    shared: Arc<Mutex<SharedState>>,
) {
    std::thread::spawn(move || {
        let end = wait_steam_session(&app_id, || {
            let app = shared.lock().expect("shared state");
            match app.live.get(&id) {
                None => SteamWaitControl::Abort,
                Some(session) if session.cancelled => SteamWaitControl::Cancelled,
                Some(_) => SteamWaitControl::Continue,
            }
        });
        if end != SteamSessionEnd::Aborted {
            finish_session(id, ui, shared, Some(end), None);
        }
    });
}

fn classify_session(
    failed_start: bool,
    cancelled: bool,
    steam_end: Option<SteamSessionEnd>,
    epic_end: Option<EpicSessionEnd>,
) -> SessionEnd {
    if failed_start {
        SessionEnd::FailedBeforeStart
    } else if matches!(steam_end, Some(SteamSessionEnd::TimedOut)) {
        SessionEnd::SteamTimedOut
    } else if let Some(end) = epic_end {
        SessionEnd::Epic(end)
    } else if cancelled || matches!(steam_end, Some(SteamSessionEnd::Cancelled { .. })) {
        SessionEnd::Cancelled
    } else {
        SessionEnd::Exited
    }
}

fn session_failed_to_start(
    overlay: Option<&LaunchOverlay>,
    cancelled: bool,
    exe_running: bool,
) -> bool {
    matches!(overlay, Some(cur) if !cur.is_steam && !cur.is_epic) && !cancelled && !exe_running
}

fn allow_steam_shutdown_for(steam_end: Option<SteamSessionEnd>) -> bool {
    match steam_end {
        None | Some(SteamSessionEnd::Exited) => true,
        Some(SteamSessionEnd::Cancelled { seen_game }) => seen_game,
        Some(SteamSessionEnd::TimedOut | SteamSessionEnd::Aborted) => false,
    }
}

fn finish_session(
    id: String,
    ui: slint::Weak<MainWindow>,
    shared: Arc<Mutex<SharedState>>,
    steam_end: Option<SteamSessionEnd>,
    epic_end: Option<EpicSessionEnd>,
) {
    let ended = Instant::now();
    crate::archive_panel::dispatch_write(ui, shared.clone(), move |window| {
        with_app_state(&shared, |state| {
            let mut close_launch_screen = false;
            {
                let mut ui_st = state.ui_mut();
                if ui_st
                    .confirm_stop_for
                    .as_ref()
                    .map(|(cid, _)| cid == &id)
                    .unwrap_or(false)
                {
                    ui_st.confirm_stop_for = None;
                }
            }
            let (steam_shutdown, failed_start, start_log) = {
                let mut app = state.shared();
                let overlay = if app
                    .launching
                    .as_ref()
                    .map(|cur| cur.id == id)
                    .unwrap_or(false)
                {
                    close_launch_screen = true;
                    app.launching.take()
                } else {
                    None
                };
                let Some(session) = app.live.remove(&id) else {
                    yield_pad_to_game(&app);
                    return;
                };
                let exe_running = overlay
                    .as_ref()
                    .map(|cur| is_umu_exe_running(&cur.prefix, &cur.exe_path))
                    .unwrap_or(false);
                let log_path = overlay.as_ref().and_then(|cur| cur.log_path.clone());
                let failed_start =
                    session_failed_to_start(overlay.as_ref(), session.cancelled, exe_running);
                let decision = session_decision(classify_session(
                    failed_start,
                    session.cancelled,
                    steam_end,
                    epic_end,
                ));
                if decision == SessionDecision::RestoreDate {
                    if let Some(game) = app.library.games.iter_mut().find(|game| game.id == id) {
                        game.last_played = session.prev_last_played;
                    }
                    save_library_noticing(&window, &mut app);
                } else if !session.cancelled && decision == SessionDecision::Record {
                    let elapsed = ended.duration_since(session.started).as_secs();
                    match save_session(&app.library_path, &id, elapsed, session.launched_at) {
                        Ok(saved) => {
                            app.saved_library = saved.clone();
                            app.library = saved;
                        }
                        Err(error) => {
                            eprintln!("{error}");
                            set_notice(&window, NoticeKind::Save, None);
                        }
                    }
                }
                let shutdown = if epic_end.is_none() && allow_steam_shutdown_for(steam_end) {
                    owned_steam_shutdown(&mut app)
                } else {
                    None
                };
                yield_pad_to_game(&app);
                (shutdown, failed_start, log_path)
            };
            if let Some(steam) = steam_shutdown {
                shutdown_steam(&steam);
            }
            {
                window.set_confirm_stop(false);
                if failed_start {
                    state.ui_mut().hide_on_launch = false;
                }
                if close_launch_screen && window.get_mode() == AppMode::Launching {
                    window.set_mode(AppMode::Shelf);
                }
                if failed_start {
                    set_notice(&window, NoticeKind::Start, start_log.as_deref());
                }
                crate::stage::sync_session_art(&window, state);
                refresh_card_running(&window, state, &id);
                let _ = sync_detail_meta(&window, state);
                let (remaining, tray) = {
                    let app = state.shared();
                    (app.live.len(), app.settings.system_tray)
                };
                let hidden = state.ui().hide_on_launch;
                let visible = window.window().is_visible();
                let minimized = window.window().is_minimized();
                let action = after_hide_on_launch(hidden, tray, visible, minimized, remaining);
                if std::env::var_os("ARCANA_TRACE_SESSION").is_some() {
                    eprintln!("arcana {} session end: steam={steam_end:?} remaining={remaining} auto_hidden={hidden} visible={visible} minimized={minimized} action={action:?}",now_unix());
                }
                match action {
                    AfterHide::Reveal => reveal_window(&window, state),
                    AfterHide::Quit => {
                        let _ = slint::quit_event_loop();
                    }
                    AfterHide::Nothing => {}
                }
            }
        });
    });
}

fn owned_steam_shutdown(app: &mut SharedState) -> Option<std::path::PathBuf> {
    if !app.settings.quit_steam_on_close || app.steam_client.is_none() {
        return None;
    }
    let steam_left = app.live.keys().any(|id| {
        app.library
            .games
            .iter()
            .any(|game| game.id == *id && game.kind == GameKind::Steam)
    });
    if steam_left || any_steam_game_running() || any_steam_update_running() {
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

fn game_in_front(launching: bool, live_active: bool) -> bool {
    !launching && live_active
}

fn yield_pad_to_game(app: &SharedState) {
    let live_active = app.live.values().any(|session| !session.cancelled);
    crate::gamepad::set_game_running(game_in_front(app.launching.is_some(), live_active));
}

fn after_hide_on_launch(
    hide_on_launch: bool,
    tray: bool,
    visible: bool,
    minimized: bool,
    remaining: usize,
) -> AfterHide {
    if remaining > 0 || !hide_on_launch || (visible && (!tray || !minimized)) {
        AfterHide::Nothing
    } else if tray {
        AfterHide::Reveal
    } else {
        AfterHide::Quit
    }
}

fn hide_after_launch_overlay(window: &MainWindow, state: &AppState, id: &str) {
    let hide = state.ui().hide_on_launch && state.shared().live.contains_key(id);
    if hide {
        crate::gamepad::set_window_active(false);
        if let Err(error) = window.window().hide() {
            eprintln!("arcana {} could not hide the window: {error}", now_unix());
        }
    }
}

pub(crate) fn reveal_window(ui: &MainWindow, state: &AppState) {
    use slint::winit_030::WinitWindowAccessor;
    let window = ui.window();
    window.set_minimized(false);
    if let Err(error) = window.show() {
        eprintln!("arcana {} could not show the window: {error}", now_unix());
        return;
    }
    state.ui_mut().hide_on_launch = false;
    window.with_winit_window(|native| {
        native.set_minimized(false);
        native.focus_window();
    });
    window.request_redraw();
    if std::env::var_os("ARCANA_TRACE_SESSION").is_some() {
        eprintln!(
            "arcana {} show requested: visible={} minimized={}",
            now_unix(),
            window.is_visible(),
            window.is_minimized()
        );
    }
    crate::gamepad::sync_window_active(ui);
    consume_start_fullscreen(ui, state);
    crate::updates::show_pending_changelog(ui, state);
    if state.ui().fullscreen {
        ui.window().set_fullscreen(true);
    }
}

pub(crate) fn consume_start_fullscreen(ui: &MainWindow, state: &AppState) {
    let apply = {
        let mut ui_st = state.ui_mut();
        if !ui_st.fullscreen_pending {
            false
        } else {
            ui_st.fullscreen_pending = false;
            ui_st.fullscreen = true;
            true
        }
    };
    if apply {
        ui.window().set_fullscreen(true);
    }
}

pub(crate) fn toggle_fullscreen(ui: &MainWindow, state: &AppState) {
    let enabled = {
        let mut ui_st = state.ui_mut();
        ui_st.fullscreen = !ui_st.fullscreen;
        ui_st.fullscreen
    };
    ui.window().set_fullscreen(enabled);
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_play(move || play_selected(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.global::<LaunchBridge>().on_sync_launch_art(move || {
        if let Some(window) = ui_weak.upgrade() {
            crate::stage::sync_selection(&window, &ui_state, false);
        }
    });

    ui.on_open_notice_log(|path| open_external(path.as_str()));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.global::<LaunchBridge>()
        .on_cancel_launch(move || cancel_launch(&ui_weak, &ui_state));

    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_cancel_confirm_stop(move || {
        ui_state.ui_mut().confirm_stop_for = None;
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_confirm_stop(false);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    ui.on_toggle_fullscreen(move || {
        if let Some(ui) = ui_weak.upgrade() {
            toggle_fullscreen(&ui, &ui_state);
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::{
        after_hide_on_launch, allow_steam_shutdown_for, game_in_front, session_failed_to_start,
        AfterHide,
    };
    use crate::app_state::LaunchOverlay;
    use arcana::launch::SteamSessionEnd;

    fn overlay(is_steam: bool) -> LaunchOverlay {
        LaunchOverlay {
            id: "example".into(),
            is_steam,
            is_epic: false,
            shown_at: Instant::now(),
            prefix: String::new(),
            exe_path: String::new(),
            log_path: None,
        }
    }

    #[test]
    fn game_in_front_waits_until_the_overlay_closes() {
        assert!(!game_in_front(true, true));
        assert!(game_in_front(false, true));
        assert!(!game_in_front(false, false));
        assert!(!game_in_front(true, false));
    }

    #[test]
    fn session_failed_to_start_when_overlay_is_still_up() {
        let overlay = overlay(false);
        assert!(session_failed_to_start(Some(&overlay), false, false));
    }

    #[test]
    fn session_failed_to_start_skips_steam() {
        let overlay = overlay(true);
        assert!(!session_failed_to_start(Some(&overlay), false, false));
    }

    #[test]
    fn session_failed_to_start_skips_cancel() {
        let overlay = overlay(false);
        assert!(!session_failed_to_start(Some(&overlay), true, false));
    }

    #[test]
    fn session_failed_to_start_skips_when_exe_still_runs() {
        let overlay = overlay(false);
        assert!(!session_failed_to_start(Some(&overlay), false, true));
    }

    #[test]
    fn session_failed_to_start_skips_without_overlay() {
        assert!(!session_failed_to_start(None, false, false));
    }

    #[test]
    fn only_restore_an_auto_hidden_window_after_the_last_session() {
        assert_eq!(
            after_hide_on_launch(true, true, false, false, 1),
            AfterHide::Nothing
        );
        assert_eq!(
            after_hide_on_launch(true, true, true, true, 0),
            AfterHide::Reveal
        );
        assert_eq!(
            after_hide_on_launch(false, true, true, true, 0),
            AfterHide::Nothing
        );
        assert_eq!(
            after_hide_on_launch(true, false, true, true, 0),
            AfterHide::Nothing
        );
    }

    #[test]
    fn after_hide_on_launch_reveals_when_tray_and_still_hidden() {
        assert_eq!(
            after_hide_on_launch(true, true, false, false, 0),
            AfterHide::Reveal
        );
    }

    #[test]
    fn after_hide_on_launch_quits_when_hidden_without_tray() {
        assert_eq!(
            after_hide_on_launch(true, false, false, false, 0),
            AfterHide::Quit
        );
    }

    #[test]
    fn after_hide_on_launch_does_nothing_when_already_shown() {
        assert_eq!(
            after_hide_on_launch(true, true, true, false, 0),
            AfterHide::Nothing
        );
        assert_eq!(
            after_hide_on_launch(true, false, true, false, 0),
            AfterHide::Nothing
        );
    }

    #[test]
    fn after_hide_on_launch_does_nothing_when_flag_was_cleared() {
        assert_eq!(
            after_hide_on_launch(false, true, false, false, 0),
            AfterHide::Nothing
        );
        assert_eq!(
            after_hide_on_launch(false, false, false, false, 0),
            AfterHide::Nothing
        );
    }

    #[test]
    fn steam_shutdown_only_runs_when_a_game_actually_ran() {
        assert!(allow_steam_shutdown_for(None));
        assert!(allow_steam_shutdown_for(Some(SteamSessionEnd::Exited)));
        assert!(allow_steam_shutdown_for(Some(SteamSessionEnd::Cancelled {
            seen_game: true
        })));
        assert!(!allow_steam_shutdown_for(Some(
            SteamSessionEnd::Cancelled { seen_game: false }
        )));
        assert!(!allow_steam_shutdown_for(Some(SteamSessionEnd::TimedOut)));
        assert!(!allow_steam_shutdown_for(Some(SteamSessionEnd::Aborted)));
    }
}
