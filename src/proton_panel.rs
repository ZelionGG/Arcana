use std::sync::{Arc, Mutex};

use slint::ComponentHandle;

use arcana::import;

use crate::app_state::*;

use crate::{AppMode, MainWindow, NoticeKind, SettingsBridge, TransferPhase};

fn latest_row(variant: usize) -> Option<arcana::proton_manager::ReleaseRow> {
    let variant = arcana::proton_manager::variants().get(variant)?;
    let alias = arcana::proton::alias_by_id(variant.id)?;
    Some(arcana::proton_manager::ReleaseRow {
        name: alias.name.to_string(),
        tag: alias.name.to_string(),
        url: String::new(),
        installed: arcana::proton_manager::find_installed_alias(alias.name).is_some(),
        prerelease: false,
    })
}

fn proton_labels(rows: &[arcana::proton_manager::ReleaseRow], lang: &str) -> Vec<String> {
    let installed = arcana::i18n::label(lang, "installed", "installé");
    rows.iter()
        .map(|row| {
            if row.installed {
                format!("{}  ·  {installed}", row.name)
            } else {
                row.name.clone()
            }
        })
        .collect()
}

fn show_proton_progress(ui: &slint::Weak<MainWindow>, event: arcana::proton_manager::InstallEvent) {
    let ui = ui.clone();
    let _ = slint::invoke_from_event_loop(move || {
        let Some(window) = ui.upgrade() else {
            return;
        };
        let view = crate::fetch::TransferView::from_install_event(event);
        window
            .global::<SettingsBridge>()
            .set_proton_phase(view.phase);
        window
            .global::<SettingsBridge>()
            .set_proton_known(view.known);
        window
            .global::<SettingsBridge>()
            .set_proton_progress(view.progress);
        if !view.amount.is_empty() {
            window
                .global::<SettingsBridge>()
                .set_proton_amount(view.amount.into());
        }
    });
}

pub(crate) fn request_proton_list(
    ui: slint::Weak<MainWindow>,
    shared: Arc<Mutex<SharedState>>,
    variant: usize,
) {
    std::thread::spawn(move || {
        let result = match arcana::proton_manager::variants().get(variant) {
            Some(variant) => arcana::proton_manager::list_releases(variant),
            None => Err("variante inconnue".into()),
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = ui.upgrade() else {
                return;
            };
            let mut rows = match result {
                Ok(rows) => {
                    ui.global::<SettingsBridge>()
                        .set_proton_status(slint::SharedString::new());
                    rows
                }
                Err(error) => {
                    ui.global::<SettingsBridge>()
                        .set_proton_status(error.into());
                    Vec::new()
                }
            };
            if let Some(latest) = latest_row(variant) {
                rows.insert(0, latest);
            }
            let lang = shared.lock().expect("shared state").lang;
            let labels = proton_labels(&rows, lang);
            with_app_state(&shared, |state| {
                state.ui_mut().proton_rows = rows;
            });
            ui.global::<SettingsBridge>()
                .set_proton_names(string_model(&labels));
        });
    });
}

pub(crate) fn reload_protons(ui: &MainWindow, state: &AppState) {
    let system = arcana::proton::system_proton();
    let dirs = arcana::proton::compatibility_dirs();
    let protons = arcana::proton::list_proton_names(&dirs, system.as_deref());
    state.shared().protons = protons.clone();
    ui.set_protons(string_model(&protons));
}

pub(crate) fn install_proton(ui: &slint::Weak<MainWindow>, state: &AppState, index: i32) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let row = state.ui().proton_rows.get(index.max(0) as usize).cloned();
    let Some(row) = row else {
        return;
    };
    if row.installed {
        return;
    }
    let cancel = arcana::proton_manager::cancel_flag();
    state.shared().proton_cancel = Some(cancel.clone());
    window.global::<SettingsBridge>().set_proton_busy(true);
    window
        .global::<SettingsBridge>()
        .set_proton_phase(TransferPhase::Download);
    window.global::<SettingsBridge>().set_proton_known(false);
    window.global::<SettingsBridge>().set_proton_progress(0.0);
    window
        .global::<SettingsBridge>()
        .set_proton_amount(slint::SharedString::new());
    window
        .global::<SettingsBridge>()
        .set_proton_status(slint::SharedString::new());
    let variant = window
        .global::<SettingsBridge>()
        .get_proton_variant()
        .max(0) as usize;
    let ui_done = ui.clone();
    let ui_progress = ui.clone();
    let shared = state.shared.clone();
    std::thread::spawn(move || {
        let result = if row.url.is_empty() {
            arcana::proton_manager::ensure_alias(&row.name, true, &cancel, |event| {
                show_proton_progress(&ui_progress, event);
            })
            .map(|_| ())
            .map_err(|stop| match stop {
                arcana::proton_manager::AliasStop::Cancelled => "annulé".into(),
                arcana::proton_manager::AliasStop::Missing => "Proton introuvable".into(),
            })
        } else {
            arcana::proton_manager::install_release(&row.url, &row.name, &cancel, |event| {
                show_proton_progress(&ui_progress, event);
            })
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_done.upgrade() else {
                return;
            };
            window.global::<SettingsBridge>().set_proton_busy(false);
            window
                .global::<SettingsBridge>()
                .set_proton_phase(TransferPhase::Idle);
            shared.lock().expect("shared state").proton_cancel = None;
            if let Err(error) = &result {
                window
                    .global::<SettingsBridge>()
                    .set_proton_status(error.into());
            }
            with_app_state(&shared, |state| {
                reload_protons(&window, state);
            });
            request_proton_list(window.as_weak(), shared.clone(), variant);
        });
    });
}

pub(crate) fn remove_proton(ui: &slint::Weak<MainWindow>, state: &AppState, index: i32) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let row = state.ui().proton_rows.get(index.max(0) as usize).cloned();
    let Some(row) = row else {
        return;
    };
    let (default_proton, games) = {
        let app = state.shared();
        (
            app.settings.default_proton.clone(),
            app.library.games.clone(),
        )
    };
    if arcana::proton_manager::refuse_delete(&row.name, &default_proton, &games).is_some() {
        set_notice(&window, NoticeKind::ProtonKept, None);
        return;
    }
    if let Err(error) = arcana::proton_manager::delete_installed(&row.name, &row.tag) {
        window
            .global::<SettingsBridge>()
            .set_proton_status(error.into());
        return;
    }
    reload_protons(&window, state);
    request_proton_list(
        window.as_weak(),
        state.shared.clone(),
        window
            .global::<SettingsBridge>()
            .get_proton_variant()
            .max(0) as usize,
    );
}

pub(crate) fn backup_library(ui: &slint::Weak<MainWindow>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(dest) = rfd::FileDialog::new()
        .set_file_name("arcana-backup.tar.gz")
        .add_filter("tar.gz", &["gz", "tgz"])
        .save_file()
    else {
        return;
    };
    match arcana::backup::write_backup(&dest) {
        Ok(()) => set_notice(&window, NoticeKind::None, None),
        Err(error) => {
            eprintln!("{error}");
            set_notice(&window, NoticeKind::Backup, None);
        }
    }
}

pub(crate) fn restore_library(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    let Some(file) = rfd::FileDialog::new()
        .add_filter("tar.gz", &["gz", "tgz"])
        .pick_file()
    else {
        return;
    };
    {
        let app = state.shared();
        if !app.live.is_empty()
            || app.launching.is_some()
            || app.install.is_some()
            || state.ui().onboarding.active
        {
            set_notice(&window, NoticeKind::Running, None);
            return;
        }
    }
    let (library, settings) = match arcana::backup::restore_backup(&file) {
        Ok(data) => data,
        Err(error) => {
            eprintln!("{error}");
            set_notice(&window, NoticeKind::Restore, None);
            return;
        }
    };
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
    crate::apply_window_settings(&window, &settings);
    crate::gamepad::set_gamepad(settings.gamepad_navigation);
    let _ = import::sync_autostart(&settings);
    crate::tray::apply(&window, state);
    reload_protons(&window, state);
    window.set_mode(AppMode::Shelf);
    crate::shelf::apply_filter(&window, state, 0);
    crate::stage::spawn_wallpapers(ui.clone(), state.clone());
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    let sb = ui.global::<SettingsBridge>();
    let ui_weak = ui.as_weak();
    let shared = state.shared.clone();
    sb.on_open_proton_manager(move || {
        if let Some(ui) = ui_weak.upgrade() {
            let sb = ui.global::<SettingsBridge>();
            sb.set_proton_open(true);
            sb.set_proton_variant(0);
            request_proton_list(ui_weak.clone(), shared.clone(), 0);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_close_proton_manager(move || {
        if let Some(flag) = ui_state.shared().proton_cancel.take() {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(ui) = ui_weak.upgrade() {
            ui.global::<SettingsBridge>().set_proton_open(false);
        }
    });
    let ui_weak = ui.as_weak();
    let shared = state.shared.clone();
    sb.on_pick_proton_variant(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            ui.global::<SettingsBridge>().set_proton_variant(index);
            request_proton_list(ui.as_weak(), shared.clone(), index.max(0) as usize);
        }
    });
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_install_proton(move |index| install_proton(&ui_weak, &ui_state, index));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_remove_proton(move |index| remove_proton(&ui_weak, &ui_state, index));
    let ui_weak = ui.as_weak();
    sb.on_backup_library(move || backup_library(&ui_weak));
    let ui_state = state.clone();
    let ui_weak = ui.as_weak();
    sb.on_restore_library(move || restore_library(&ui_weak, &ui_state));
}
