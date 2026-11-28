use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use slint::SharedString;

use arcana::paths;

use crate::app_state::*;
use crate::MainWindow;

pub(crate) fn cancel_install(state: &Arc<Mutex<AppState>>) -> Option<i32> {
    let slot = state.lock().expect("library").install.as_ref().map(|slot| {
        (
            slot.cancel.clone(),
            slot.pgid.clone(),
            slot.previous_mode,
        )
    });
    let Some((cancel, pgid, previous_mode)) = slot else {
        return None;
    };
    cancel.store(true, Ordering::SeqCst);
    let id = pgid.lock().expect("pgid").clone();
    arcana::launch::stop_process_group(id, None);
    Some(previous_mode)
}


fn clear_install(state: &Arc<Mutex<AppState>>, cancel: &Arc<AtomicBool>) {
    let mut app = state.lock().expect("library");
    let install = &mut app.install;
    if install
        .as_ref()
        .is_some_and(|slot| Arc::ptr_eq(&slot.cancel, cancel))
    {
        *install = None;
    }
}


pub(crate) fn confirm_client(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>, source: i32) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(client) = arcana::stores::client_at((source - 3) as usize) else {
        return;
    };
    let title = window.get_new_title().to_string();
    let setup = {
        let app = state.lock().expect("library");
        if arcana::stores::client_taken(&app.library.games, client) {
            window.set_notice(NOTICE_DUPLICATE);
            return;
        }
        let id =
            arcana::model::unique_id(&arcana::model::slugify(client.title), &app.library.ids());
        (
            paths::effective_prefix_root(&app.settings.default_prefix).join(id),
            arcana::proton::proton_name("", &app.settings.default_proton),
            app.settings.umu_auto_update,
        )
    };
    let (prefix, proton_name, refresh) = setup;
    let previous_mode = window.get_mode();
    let cancel = Arc::new(AtomicBool::new(false));
    let pgid = Arc::new(Mutex::new(None));
    {
        let mut app = state.lock().expect("library");
        let slot = &mut app.install;
        if slot.is_some() {
            return;
        }
        *slot = Some(InstallSlot {
            cancel: cancel.clone(),
            pgid: pgid.clone(),
            source,
            previous_mode,
        });
    }
    let note = if client.opens_window {
        client.title
    } else {
        ""
    };
    window.set_notice(0);
    window.set_launch_install(true);
    window.set_launch_note(note.into());
    window.set_launch_fetch(false);
    window.set_mode(MODE_LAUNCHING);

    let ui_worker = ui.clone();
    let state_worker = state.clone();
    std::thread::spawn(move || {
        let reveal = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let snap = Arc::new(Mutex::new((0u64, None)));
        let reveal_dl = reveal.clone();
        let done_dl = done.clone();
        let snap_dl = snap.clone();
        let cancel_dl = cancel.clone();
        let ui_dl = ui_worker.clone();
        let label = client.title.to_string();
        let download = std::thread::spawn(move || {
            let result =
                arcana::stores::fetch_installer(client, &cancel_dl, |received, total| {
                    *snap_dl.lock().expect("snap") = (received, total);
                    if !reveal_dl.load(Ordering::Relaxed) {
                        return;
                    }
                    let reveal_ui = reveal_dl.clone();
                    let ui_paint = ui_dl.clone();
                    let label = label.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if !reveal_ui.load(Ordering::Relaxed) {
                            return;
                        }
                        let Some(window) = ui_paint.upgrade() else {
                            return;
                        };
                        crate::fetch::paint_transfer(
                            &window,
                            &arcana::runtime::FetchEvent::Download {
                                label,
                                received,
                                total,
                            },
                        );
                    });
                });
            done_dl.store(true, Ordering::Relaxed);
            result
        });

        let show_prepare = Arc::new(AtomicBool::new(true));
        let ui_progress = ui_worker.clone();
        let show_progress = show_prepare.clone();
        let prepared = arcana::runtime::prepare(
            &proton_name,
            arcana::runtime::Prepare {
                refresh,
                runtimes: false,
                proton: true,
            },
            &cancel,
            |event| {
                let ui_progress = ui_progress.clone();
                let show_ui = show_progress.clone();
                let cancel_ui = cancel.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if cancel_ui.load(Ordering::Relaxed) || !show_ui.load(Ordering::Relaxed) {
                        return;
                    }
                    let Some(window) = ui_progress.upgrade() else {
                        return;
                    };
                    crate::fetch::paint_transfer(&window, &event);
                });
            },
        );
        show_prepare.store(false, Ordering::Relaxed);
        if prepared.is_err() {
            cancel.store(true, Ordering::SeqCst);
        }
        let still_fetching = prepared.is_ok() && !done.load(Ordering::Relaxed);
        reveal.store(still_fetching, Ordering::Relaxed);
        if still_fetching {
            let (received, total) = *snap.lock().expect("snap");
            if received > 0 {
                let ui_now = ui_worker.clone();
                let reveal_now = reveal.clone();
                let label = client.title.to_string();
                let _ = slint::invoke_from_event_loop(move || {
                    if !reveal_now.load(Ordering::Relaxed) {
                        return;
                    }
                    let Some(window) = ui_now.upgrade() else {
                        return;
                    };
                    crate::fetch::paint_transfer(
                        &window,
                        &arcana::runtime::FetchEvent::Download {
                            label,
                            received,
                            total,
                        },
                    );
                });
            }
        }
        let fetched = match download.join() {
            Ok(result) => result,
            Err(_) => Err(arcana::stores::InstallStop::Failed),
        };
        reveal.store(false, Ordering::Relaxed);
        let ui_hide = ui_worker.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(window) = ui_hide.upgrade() {
                window.set_launch_fetch(false);
            }
        });

        let outcome = match prepared {
            Err(arcana::runtime::PrepareStop::ProtonMissing) => ClientFinish::Proton,
            Err(arcana::runtime::PrepareStop::UmuMissing) => ClientFinish::Umu,
            Err(arcana::runtime::PrepareStop::Cancelled) => ClientFinish::Cancelled,
            Ok(ready) => {
                if cancel.load(Ordering::SeqCst) {
                    ClientFinish::Cancelled
                } else {
                    match fetched {
                        Err(arcana::stores::InstallStop::Cancelled) => ClientFinish::Cancelled,
                        Err(arcana::stores::InstallStop::Download) => ClientFinish::Download,
                        Err(arcana::stores::InstallStop::Failed) => ClientFinish::Failed,
                        Ok(installer) => {
                            if prefix.exists() {
                                arcana::stores::discard_prefix(&prefix);
                            }
                            if let Err(error) = std::fs::create_dir_all(&prefix) {
                                eprintln!("{error}");
                                ClientFinish::Prefix
                            } else {
                                match arcana::stores::launch_installer(
                                    client,
                                    &prefix,
                                    &ready.proton,
                                    &ready.umu,
                                    &installer,
                                    refresh,
                                    &cancel,
                                    pgid.as_ref(),
                                ) {
                                    Err(arcana::stores::InstallStop::Cancelled) => {
                                        ClientFinish::Cancelled
                                    }
                                    Err(arcana::stores::InstallStop::Download) => {
                                        ClientFinish::Download
                                    }
                                    Err(arcana::stores::InstallStop::Failed) => ClientFinish::Failed,
                                    Ok(()) => {
                                        let game = {
                                            let app = state_worker.lock().expect("library");
                                            arcana::stores::adopt_client(
                                                client,
                                                &title,
                                                &prefix,
                                                &app.library.ids(),
                                            )
                                        };
                                        match game {
                                            Some(game) => ClientFinish::Ready(game),
                                            None => ClientFinish::Failed,
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };
        if !matches!(outcome, ClientFinish::Ready(_)) {
            arcana::stores::discard_prefix(&prefix);
            arcana::stores::discard_installer(client);
        }
        clear_install(&state_worker, &cancel);
        let ui_done = ui_worker.clone();
        let state_done = state_worker.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_done.upgrade() else {
                return;
            };
            window.set_launch_fetch(false);
            window.set_launch_install(false);
            window.set_launch_note(SharedString::new());
            window.set_add_busy(false);
            window.set_add_status(SharedString::new());
            match outcome {
                ClientFinish::Ready(game) => crate::add_game::commit_new_game(&ui_done, &state_done, game),
                ClientFinish::Cancelled => {
                    if window.get_mode() == MODE_LAUNCHING {
                        window.set_mode(previous_mode);
                    }
                }
                ClientFinish::Download => {
                    window.set_notice(NOTICE_DOWNLOAD);
                    window.set_mode(previous_mode);
                }
                ClientFinish::Failed => {
                    window.set_notice(NOTICE_INSTALL);
                    window.set_mode(previous_mode);
                }
                ClientFinish::Proton => {
                    window.set_notice(NOTICE_PROTON);
                    window.set_mode(previous_mode);
                }
                ClientFinish::Umu => {
                    window.set_notice(NOTICE_UMU);
                    window.set_mode(previous_mode);
                }
                ClientFinish::Prefix => {
                    window.set_notice(NOTICE_PREFIX);
                    window.set_mode(previous_mode);
                }
            }
        });
    });
}


enum ClientFinish {
    Ready(arcana::model::Game),
    Cancelled,
    Download,
    Failed,
    Proton,
    Umu,
    Prefix,
}


