use crate::app_state::*;
use crate::{AppMode, ArchivePhase, MainWindow, NoticeKind, SettingsBridge};
use arcana::model::{AppSettings, Library};
use slint::ComponentHandle;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub(crate) fn busy(ui: &MainWindow) -> bool {
    matches!(
        ui.global::<SettingsBridge>().get_archive_phase(),
        ArchivePhase::Backup | ArchivePhase::Restore
    )
}

// Game exits and adopted shortcuts may arrive while the archive holds the data lock.
// Defer those UI writes without blocking Slint or holding the shared state mutex.
pub(crate) fn dispatch_write(
    ui: slint::Weak<MainWindow>,
    shared: Arc<Mutex<SharedState>>,
    write: impl FnOnce(MainWindow) + Send + 'static,
) {
    let _ = slint::invoke_from_event_loop(move || {
        let Some(window) = ui.upgrade() else { return };
        if busy(&window) {
            with_app_state(&shared, |state| {
                state
                    .ui_mut()
                    .after_archive
                    .push(Box::new(move || write(window)));
            });
        } else {
            write(window);
        }
    });
}

fn available(ui: &MainWindow) -> bool {
    ui.get_mode() == AppMode::Settings
        && ui.global::<SettingsBridge>().get_archive_phase() == ArchivePhase::Idle
}

fn can_restore(ui: &MainWindow, state: &AppState) -> bool {
    let app = state.shared();
    if !app.live.is_empty()
        || app.launching.is_some()
        || app.install.is_some()
        || state.ui().onboarding.active
    {
        set_notice(ui, NoticeKind::RestoreBlocked, None);
        return false;
    }
    true
}

pub(crate) fn ask_restore(ui: &MainWindow, state: &AppState, file: PathBuf) {
    if !available(ui) || !can_restore(ui, state) {
        return;
    }
    let sb = ui.global::<SettingsBridge>();
    set_notice(ui, NoticeKind::None, None);
    sb.set_archive_name(
        file.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .as_ref()
            .into(),
    );
    state.ui_mut().restore_archive = Some(file);
    sb.set_replace_selected(false);
    sb.set_archive_phase(ArchivePhase::Confirm);
}

fn finish_confirmation(ui: &MainWindow, state: &AppState, confirm: bool) {
    let Some(file) = state.ui_mut().restore_archive.take() else {
        return;
    };
    let sb = ui.global::<SettingsBridge>();
    sb.set_archive_phase(ArchivePhase::Idle);
    sb.set_archive_name("".into());
    if confirm && can_restore(ui, state) {
        start(ui, state, ArchiveJob::Restore(file));
    }
}

enum ArchiveJob {
    Backup(PathBuf),
    Restore(PathBuf),
}

pub(crate) fn backup(ui: &MainWindow, state: &AppState, path: PathBuf) {
    start(ui, state, ArchiveJob::Backup(path));
}

fn start(ui: &MainWindow, state: &AppState, job: ArchiveJob) {
    if !available(ui) {
        return;
    }
    set_notice(ui, NoticeKind::None, None);
    let phase = match job {
        ArchiveJob::Backup(_) => ArchivePhase::Backup,
        ArchiveJob::Restore(_) => ArchivePhase::Restore,
    };
    ui.global::<SettingsBridge>().set_archive_phase(phase);
    let weak = ui.as_weak();
    let shared = state.shared.clone();
    std::thread::spawn(move || {
        let result = match job {
            ArchiveJob::Backup(path) => arcana::backup::write_backup(&path).map(|_| None),
            ArchiveJob::Restore(path) => arcana::backup::restore_backup(&path).map(Some),
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            window
                .global::<SettingsBridge>()
                .set_archive_phase(ArchivePhase::Idle);
            let notice = match result {
                Ok(None) => NoticeKind::BackupDone,
                Ok(Some((library, settings))) => {
                    with_app_state(&shared, |state| {
                        apply_restore(&window, state, library, settings)
                    });
                    NoticeKind::RestoreDone
                }
                Err(error) => {
                    eprintln!("{error}");
                    if phase == ArchivePhase::Backup {
                        NoticeKind::Backup
                    } else {
                        NoticeKind::Restore
                    }
                }
            };
            set_notice(&window, notice, None);
            with_app_state(&shared, |state| {
                let pending = std::mem::take(&mut state.ui_mut().after_archive);
                for write in pending {
                    write();
                }
            });
        });
    });
}

fn apply_restore(window: &MainWindow, state: &AppState, library: Library, settings: AppSettings) {
    {
        let mut shared = state.shared();
        shared.saved_library = library.clone();
        shared.library = library;
        shared.settings = settings.clone();
        shared.attempted_auto.clear();
        shared.loading_art.clear();
        shared.loader.set_tasks(None, Vec::new());
        shared.vis_async.cancel_all();
    }
    {
        let mut ui = state.ui_mut();
        ui.selected = 0;
        ui.hidden_unlocked = false;
        ui.hidden_unlocked_at = None;
        ui.hidden_pin_tries = arcana::hidden_pin::PinTries::from_saved(
            settings.hidden_pin_fails,
            settings.hidden_pin_window,
        );
    }
    with_ui_caches(|c| {
        c.cover_cache.clear();
        c.detail_lru.clear();
        c.shown_hero_key = None;
    });
    crate::settings::apply_saved_language(window, state);
    crate::apply_window_settings(window, &settings);
    crate::gamepad::set_gamepad(window, settings.gamepad_navigation);
    let _ = arcana::import::sync_autostart(&settings);
    crate::tray::apply(window, state);
    crate::proton_panel::reload_protons(window, state);
    window.set_mode(AppMode::Shelf);
    crate::shelf::apply_filter(window, state, 0);
    crate::stage::spawn_wallpapers(window.as_weak(), state.clone());
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    let sb = ui.global::<SettingsBridge>();
    let weak = ui.as_weak();
    let app = state.clone();
    sb.on_backup_library(move || {
        let Some(window) = weak.upgrade() else { return };
        if !available(&window) {
            return;
        }
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name("arcana-backup.tar.gz")
            .add_filter("tar.gz", &["gz", "tgz"])
            .save_file()
        {
            backup(&window, &app, dest);
        }
    });
    let weak = ui.as_weak();
    let app = state.clone();
    sb.on_restore_library(move || {
        let Some(window) = weak.upgrade() else { return };
        if !available(&window) || !can_restore(&window, &app) {
            return;
        }
        if let Some(file) = rfd::FileDialog::new()
            .add_filter("tar.gz", &["gz", "tgz"])
            .pick_file()
        {
            ask_restore(&window, &app, file);
        }
    });
    let weak = ui.as_weak();
    let app = state.clone();
    sb.on_cancel_restore(move || {
        if let Some(window) = weak.upgrade() {
            finish_confirmation(&window, &app, false);
        }
    });
    let weak = ui.as_weak();
    let app = state.clone();
    sb.on_confirm_restore(move || {
        if let Some(window) = weak.upgrade() {
            finish_confirmation(&window, &app, true);
        }
    });
}
