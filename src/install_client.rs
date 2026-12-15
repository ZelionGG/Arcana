use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use slint::{ComponentHandle, SharedString};

use arcana::model::Game;
use arcana::paths;
use arcana::runtime::{FetchEvent, Prepare, PrepareStop};
use arcana::stores::{InstallStop, StoreClient};

use crate::app_state::*;
use crate::{AppMode, LaunchBridge, MainWindow, NoticeKind, SheetBridge};

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ProgressOwner {
    Prepare = 0,
    Download = 1,
    Hidden = 2,
}

struct ProgressGate(AtomicU8);

impl ProgressGate {
    fn new(initial: ProgressOwner) -> Self {
        Self(AtomicU8::new(initial as u8))
    }

    fn set(&self, owner: ProgressOwner) {
        self.0.store(owner as u8, Ordering::Relaxed);
    }

    fn is(&self, owner: ProgressOwner) -> bool {
        self.0.load(Ordering::Relaxed) == owner as u8
    }
}

enum ClientError {
    Cancelled,
    Download,
    Failed,
    Proton,
    Umu,
    Prefix,
}

impl From<PrepareStop> for ClientError {
    fn from(stop: PrepareStop) -> Self {
        match stop {
            PrepareStop::ProtonMissing => Self::Proton,
            PrepareStop::UmuMissing => Self::Umu,
            PrepareStop::Cancelled => Self::Cancelled,
        }
    }
}

impl From<InstallStop> for ClientError {
    fn from(stop: InstallStop) -> Self {
        match stop {
            InstallStop::Cancelled => Self::Cancelled,
            InstallStop::Download => Self::Download,
            InstallStop::Failed => Self::Failed,
        }
    }
}

pub(crate) fn cancel_install(state: &AppState) -> Option<AppMode> {
    let slot = state
        .shared()
        .install
        .as_ref()
        .map(|slot| (slot.cancel.clone(), slot.pgid.clone(), slot.previous_mode));
    let Some((cancel, pgid, previous_mode)) = slot else {
        return None;
    };
    cancel.store(true, Ordering::SeqCst);
    let id = pgid.lock().expect("pgid").clone();
    arcana::launch::stop_process_group(id, None);
    Some(previous_mode)
}

fn clear_install(shared: &Arc<Mutex<SharedState>>, cancel: &Arc<AtomicBool>) {
    let mut app = shared.lock().expect("shared state");
    let install = &mut app.install;
    if install
        .as_ref()
        .is_some_and(|slot| Arc::ptr_eq(&slot.cancel, cancel))
    {
        *install = None;
    }
}

fn paint_if_owner(
    ui: &slint::Weak<MainWindow>,
    gate: &Arc<ProgressGate>,
    owner: ProgressOwner,
    cancel: &Arc<AtomicBool>,
    event: FetchEvent,
) {
    let ui = ui.clone();
    let gate = gate.clone();
    let cancel = cancel.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if cancel.load(Ordering::Relaxed) || !gate.is(owner) {
            return;
        }
        if let Some(window) = ui.upgrade() {
            crate::fetch::paint_transfer(&window, &event);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn run_client_install(
    ui: &slint::Weak<MainWindow>,
    shared: &Arc<Mutex<SharedState>>,
    client: &'static StoreClient,
    title: &str,
    prefix: &Path,
    proton_name: &str,
    refresh: bool,
    cancel: &Arc<AtomicBool>,
    pgid: &Arc<Mutex<Option<i32>>>,
) -> Result<Game, ClientError> {
    let gate = Arc::new(ProgressGate::new(ProgressOwner::Prepare));
    let download_done = Arc::new(AtomicBool::new(false));
    let download_snap = Arc::new(Mutex::new((0u64, None)));

    let gate_dl = gate.clone();
    let done_dl = download_done.clone();
    let snap_dl = download_snap.clone();
    let cancel_dl = cancel.clone();
    let ui_dl = ui.clone();
    let download = std::thread::spawn(move || {
        let result = arcana::stores::fetch_installer(client, &cancel_dl, |received, total| {
            *snap_dl.lock().expect("snap") = (received, total);
            if !gate_dl.is(ProgressOwner::Download) {
                return;
            }
            paint_if_owner(
                &ui_dl,
                &gate_dl,
                ProgressOwner::Download,
                &cancel_dl,
                FetchEvent::Download {
                    label: client.title.to_string(),
                    received,
                    total,
                },
            );
        });
        done_dl.store(true, Ordering::Relaxed);
        result
    });

    let prepared = arcana::runtime::prepare(
        proton_name,
        Prepare {
            refresh,
            runtimes: false,
            proton: true,
        },
        cancel,
        |event| paint_if_owner(ui, &gate, ProgressOwner::Prepare, cancel, event),
    );
    if prepared.is_err() {
        cancel.store(true, Ordering::SeqCst);
    }

    let still_fetching = prepared.is_ok() && !download_done.load(Ordering::Relaxed);
    gate.set(if still_fetching {
        ProgressOwner::Download
    } else {
        ProgressOwner::Hidden
    });
    if still_fetching {
        let (received, total) = *download_snap.lock().expect("snap");
        if received > 0 {
            paint_if_owner(
                ui,
                &gate,
                ProgressOwner::Download,
                cancel,
                FetchEvent::Download {
                    label: client.title.to_string(),
                    received,
                    total,
                },
            );
        }
    }

    let fetched = download.join().unwrap_or(Err(InstallStop::Failed));
    gate.set(ProgressOwner::Hidden);
    let ui_hide = ui.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(window) = ui_hide.upgrade() {
            window.global::<LaunchBridge>().set_launch_fetch(false);
        }
    });

    let ready = prepared?;
    if cancel.load(Ordering::SeqCst) {
        return Err(ClientError::Cancelled);
    }
    let installer = fetched?;
    with_new_prefix(prefix, || {
        arcana::stores::launch_installer(
            client,
            prefix,
            &ready.proton,
            &ready.umu,
            &installer,
            refresh,
            cancel,
            pgid.as_ref(),
        )?;
        let existing = shared.lock().expect("shared state").library.ids();
        arcana::stores::adopt_client(client, title, prefix, &existing).ok_or(ClientError::Failed)
    })
}

fn with_new_prefix(
    prefix: &Path,
    install: impl FnOnce() -> Result<Game, ClientError>,
) -> Result<Game, ClientError> {
    let parent = prefix.parent().ok_or(ClientError::Prefix)?;
    if let Err(error) = std::fs::create_dir_all(parent).and_then(|_| std::fs::create_dir(prefix)) {
        eprintln!("{error}");
        return Err(ClientError::Prefix);
    }
    let result = install();
    if result.is_err() {
        arcana::stores::discard_prefix(prefix);
    }
    result
}

pub(crate) fn confirm_epic_preview(ui: &slint::Weak<MainWindow>, state: &AppState, source: i32) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let step = arcana::epic::preview_step(
        arcana::epic::handler_present(),
        arcana::epic::appimage_path().is_file(),
    );
    if step == arcana::epic::PreviewStep::Add {
        crate::add_game::add_epic_launcher(ui, state);
        return;
    }
    let previous_mode = window.get_mode();
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut app = state.shared();
        if app.install.is_some() {
            return;
        }
        app.install = Some(InstallSlot {
            cancel: cancel.clone(),
            pgid: Arc::new(Mutex::new(None)),
            source,
            previous_mode,
        });
    }
    set_notice(&window, NoticeKind::None, None);
    let launch = window.global::<LaunchBridge>();
    launch.set_launch_install(true);
    launch.set_launch_note("Epic Games".into());
    launch.set_launch_fetch(false);
    window.set_mode(AppMode::Launching);

    let ui_worker = ui.clone();
    let shared_worker = state.shared.clone();
    std::thread::spawn(move || {
        let gate = Arc::new(ProgressGate::new(ProgressOwner::Download));
        let outcome = arcana::epic::install_preview(&cancel, |received, total| {
            paint_if_owner(
                &ui_worker,
                &gate,
                ProgressOwner::Download,
                &cancel,
                arcana::runtime::FetchEvent::Download {
                    label: "Epic Games Launcher".into(),
                    received,
                    total,
                },
            );
        });
        clear_install(&shared_worker, &cancel);
        let ui_done = ui_worker.clone();
        let shared_done = shared_worker.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_done.upgrade() else {
                return;
            };
            let launch = window.global::<LaunchBridge>();
            launch.set_launch_fetch(false);
            launch.set_launch_install(false);
            launch.set_launch_note(SharedString::new());
            let sheet = window.global::<SheetBridge>();
            sheet.set_add_busy(false);
            sheet.set_add_status(SharedString::new());
            match outcome {
                Ok(()) => {
                    let mut added = false;
                    with_app_state(&shared_done, |state| {
                        added = crate::add_game::add_epic_launcher(&ui_done, state);
                    });
                    if !added && window.get_mode() == AppMode::Launching {
                        window.set_mode(previous_mode);
                    }
                }
                Err(InstallStop::Cancelled) => {
                    if window.get_mode() == AppMode::Launching {
                        window.set_mode(previous_mode);
                    }
                }
                Err(InstallStop::Download) => {
                    set_notice(&window, NoticeKind::Download, None);
                    window.set_mode(previous_mode);
                }
                Err(InstallStop::Failed) => {
                    set_notice(&window, NoticeKind::Install, None);
                    window.set_mode(previous_mode);
                }
            }
        });
    });
}

pub(crate) fn confirm_client(ui: &slint::Weak<MainWindow>, state: &AppState, source: i32) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(client) =
        arcana::stores::client_at((source - crate::add_game::SOURCE_FIRST_CLIENT) as usize)
    else {
        return;
    };
    let title = window.global::<SheetBridge>().get_new_title().to_string();
    let (prefix, proton_name, refresh) = {
        let app = state.shared();
        if arcana::stores::client_taken(&app.library.games, client) {
            set_notice(&window, NoticeKind::Duplicate, None);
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
    let previous_mode = window.get_mode();
    let cancel = Arc::new(AtomicBool::new(false));
    let pgid = Arc::new(Mutex::new(None));
    {
        let mut app = state.shared();
        if app.install.is_some() {
            return;
        }
        app.install = Some(InstallSlot {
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
    set_notice(&window, NoticeKind::None, None);
    let launch = window.global::<LaunchBridge>();
    launch.set_launch_install(true);
    launch.set_launch_note(note.into());
    launch.set_launch_fetch(false);
    window.set_mode(AppMode::Launching);

    let ui_worker = ui.clone();
    let shared_worker = state.shared.clone();
    std::thread::spawn(move || {
        let outcome = run_client_install(
            &ui_worker,
            &shared_worker,
            client,
            &title,
            &prefix,
            &proton_name,
            refresh,
            &cancel,
            &pgid,
        );
        if outcome.is_err() {
            arcana::stores::discard_installer(client);
        }
        clear_install(&shared_worker, &cancel);
        let ui_done = ui_worker.clone();
        let shared_done = shared_worker.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_done.upgrade() else {
                return;
            };
            let launch = window.global::<LaunchBridge>();
            launch.set_launch_fetch(false);
            launch.set_launch_install(false);
            launch.set_launch_note(SharedString::new());
            let sheet = window.global::<SheetBridge>();
            sheet.set_add_busy(false);
            sheet.set_add_status(SharedString::new());
            match outcome {
                Ok(game) => with_app_state(&shared_done, |state| {
                    crate::add_game::commit_new_game(&ui_done, state, game)
                }),
                Err(ClientError::Cancelled) => {
                    if window.get_mode() == AppMode::Launching {
                        window.set_mode(previous_mode);
                    }
                }
                Err(error) => {
                    let notice = match error {
                        ClientError::Download => NoticeKind::Download,
                        ClientError::Failed => NoticeKind::Install,
                        ClientError::Proton => NoticeKind::Proton,
                        ClientError::Umu => NoticeKind::Umu,
                        ClientError::Prefix => NoticeKind::Prefix,
                        ClientError::Cancelled => NoticeKind::None,
                    };
                    set_notice(&window, notice, None);
                    window.set_mode(previous_mode);
                }
            }
        });
    });
}

#[test]
fn cancelled_install_only_cleans_a_new_prefix() {
    let root = std::env::temp_dir().join(format!("arcana-install-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let prefix = root.join("client");
    let cancel = || Err(ClientError::Cancelled);
    assert!(matches!(
        with_new_prefix(&prefix, cancel),
        Err(ClientError::Cancelled)
    ));
    assert!(!prefix.exists());
    std::fs::create_dir(&prefix).unwrap();
    let save = prefix.join("save");
    std::fs::write(&save, b"player").unwrap();
    assert!(with_new_prefix(&prefix, cancel).is_err());
    assert_eq!(std::fs::read(save).unwrap(), b"player");
    std::fs::remove_dir_all(root).unwrap();
}
