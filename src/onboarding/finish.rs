use std::collections::HashSet;
use std::time::Duration;

use slint::{ComponentHandle, SharedString};

use arcana::import::{import_faugus_selected, merge_onboarding_games, save_settings};
use arcana::model::category_names;
use arcana::paths;
use arcana::proton::{compatibility_dirs, list_proton_names, system_proton};
use arcana::steam_library::InstalledGame;
use arcana::wallpaper::{extract_icon_accent, load_cover_thumb_rgba_scaled};

use crate::app_state::{
    now_unix, set_notice, string_model, with_app_state, AppState, SendPixelBuf, SharedState,
};
use crate::stage::{cover_edge_for_scale, window_viewport_bucket};
use crate::stage_cache::{
    build_cached_detail, decode_detail_assets, detail_lru_put, fingerprint_of, remember_cover,
};
use crate::{MainWindow, NoticeKind, OnboardingBridge, TransferPhase};

use super::{recompute_steam_candidates, FAUGUS_MODE_ALL, FAUGUS_MODE_SELECT};

pub(super) fn show_proton_progress(
    ui: &slint::Weak<MainWindow>,
    event: arcana::proton_manager::InstallEvent,
) {
    let ui = ui.clone();
    let _ = slint::invoke_from_event_loop(move || {
        let Some(window) = ui.upgrade() else {
            return;
        };
        let view = crate::fetch::TransferView::from_install_event(event);
        window
            .global::<OnboardingBridge>()
            .set_proton_phase(view.phase);
        window
            .global::<OnboardingBridge>()
            .set_proton_known(view.known);
        window
            .global::<OnboardingBridge>()
            .set_proton_progress(view.progress);
        if !view.amount.is_empty() {
            window
                .global::<OnboardingBridge>()
                .set_proton_amount(view.amount.into());
        }
    });
}

pub(super) fn install_default_proton(ui: &slint::Weak<MainWindow>, state: &AppState) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    if window.global::<OnboardingBridge>().get_proton_busy() {
        return;
    }
    let cancel = arcana::proton_manager::cancel_flag();
    state.ui_mut().onboarding.proton_cancel = Some(cancel.clone());
    window.global::<OnboardingBridge>().set_proton_busy(true);
    window
        .global::<OnboardingBridge>()
        .set_proton_phase(TransferPhase::Download);
    window.global::<OnboardingBridge>().set_proton_known(false);
    window.global::<OnboardingBridge>().set_proton_progress(0.0);
    window
        .global::<OnboardingBridge>()
        .set_proton_amount(SharedString::new());
    window
        .global::<OnboardingBridge>()
        .set_proton_status(SharedString::new());

    let ui_progress = ui.clone();
    let ui_done = ui.clone();
    let shared = state.shared.clone();
    std::thread::spawn(move || {
        let result =
            arcana::proton_manager::ensure_alias(arcana::DEFAULT_PROTON, true, &cancel, |event| {
                show_proton_progress(&ui_progress, event)
            });
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_done.upgrade() else {
                return;
            };
            window.global::<OnboardingBridge>().set_proton_busy(false);
            window
                .global::<OnboardingBridge>()
                .set_proton_phase(TransferPhase::Idle);
            let system = system_proton();
            let dirs = compatibility_dirs();
            let protons = list_proton_names(&dirs, system.as_deref());
            with_app_state(&shared, |state| {
                state.ui_mut().onboarding.proton_cancel = None;
                let (count, lang) = {
                    let mut app = state.shared();
                    app.protons = protons.clone();
                    (app.protons.len() as i32, app.lang)
                };
                window.set_protons(string_model(&protons));
                window
                    .global::<OnboardingBridge>()
                    .set_env_proton_count(count);
                if let Err(stop) = result {
                    let message = match (stop, lang == "fr") {
                        (arcana::proton_manager::AliasStop::Cancelled, true) => {
                            "Installation annulée."
                        }
                        (arcana::proton_manager::AliasStop::Cancelled, false) => {
                            "Installation cancelled."
                        }
                        (arcana::proton_manager::AliasStop::Missing, true) => {
                            "Impossible de télécharger Proton. Vous pourrez l'installer plus tard dans Réglages."
                        }
                        (arcana::proton_manager::AliasStop::Missing, false) => {
                            "Could not download Proton. You can install it later in Settings."
                        }
                    };
                    window
                        .global::<OnboardingBridge>()
                        .set_proton_status(message.into());
                }
            });
        });
    });
}

fn complete(app: &mut SharedState) -> Result<(), String> {
    let pending = paths::data_dir().join(".onboarding-pending");
    if let Err(error) = std::fs::create_dir_all(paths::data_dir())
        .and_then(|_| std::fs::write(&pending, b"pending"))
    {
        app.library = app.saved_library.clone();
        return Err(error.to_string());
    }
    app.save_library()?;
    let mut settings = app.settings.clone();
    settings.onboarding_done = true;
    save_settings(&app.settings_path, &settings)?;
    app.settings = settings;
    let _ = std::fs::remove_file(pending);
    Ok(())
}

pub(super) fn confirm_skip(ui: &MainWindow, state: &AppState) {
    if complete(&mut state.shared()).is_err() {
        set_notice(ui, NoticeKind::Save, None);
        return;
    }
    state.ui_mut().onboarding.active = false;
    ui.global::<OnboardingBridge>().set_skip_confirm(false);
    ui.global::<OnboardingBridge>().set_open(false);
    crate::shelf::publish(ui, state);
}

pub(super) fn finish(ui: &MainWindow, state: &AppState) {
    let scale = ui.window().scale_factor();
    let (bw, bh, pct) = window_viewport_bucket(ui);
    let (selected_faugus_ids, selected_steam, has_existing_games, filter, search, selected) = {
        let mut ui_st = state.ui_mut();
        if ui_st.onboarding.finishing {
            return;
        }
        let mut app = state.shared();
        app.loader.set_viewport(bw, bh, pct);
        recompute_steam_candidates(&mut ui_st, &app.library.games);
        let faugus_ids: HashSet<String> = match ui_st.onboarding.faugus_mode {
            FAUGUS_MODE_ALL => ui_st
                .onboarding
                .faugus_entries
                .iter()
                .map(|entry| entry.id.clone())
                .collect(),
            FAUGUS_MODE_SELECT => ui_st
                .onboarding
                .faugus_entries
                .iter()
                .zip(ui_st.onboarding.faugus_checked.iter())
                .filter(|(_, checked)| **checked)
                .map(|(entry, _)| entry.id.clone())
                .collect(),
            _ => HashSet::new(),
        };
        let steam_games: Vec<InstalledGame> = ui_st
            .onboarding
            .steam_candidates
            .iter()
            .zip(ui_st.onboarding.steam_checked.iter())
            .filter(|(_, checked)| **checked)
            .map(|(game, _)| game.clone())
            .collect();
        let has_existing = !app.library.games.is_empty();
        if !faugus_ids.is_empty() || !steam_games.is_empty() || has_existing {
            ui_st.onboarding.finishing = true;
        } else {
            if complete(&mut app).is_err() {
                set_notice(ui, NoticeKind::Save, None);
                return;
            }
            ui_st.onboarding.active = false;
        }
        (
            faugus_ids,
            steam_games,
            has_existing,
            ui_st.filter.clone(),
            ui_st.search.clone(),
            ui_st.selected,
        )
    };

    if selected_faugus_ids.is_empty() && selected_steam.is_empty() && !has_existing_games {
        ui.global::<OnboardingBridge>().set_skip_confirm(false);
        ui.global::<OnboardingBridge>().set_open(false);
        crate::shelf::publish(ui, state);
        return;
    }

    ui.global::<OnboardingBridge>().set_skip_confirm(false);
    ui.global::<OnboardingBridge>().set_finishing(true);

    let weak = ui.as_weak();
    let shared = state.shared.clone();
    let viewport = (bw, bh, scale);
    let target_edge = cover_edge_for_scale(scale);

    std::thread::spawn(move || {
        let artwork = paths::artwork_dir();
        let faugus_games = if selected_faugus_ids.is_empty() {
            Ok(Vec::new())
        } else {
            import_faugus_selected(&paths::faugus_games_json(), &artwork, &selected_faugus_ids)
        };

        let (protons_after, categories, cover_paths, first_fp, pending_art_ids, saved_ok) = {
            let mut app = shared.lock().expect("library");
            let saved_ok = faugus_games
                .and_then(|games| {
                    merge_onboarding_games(&mut app.library, games, &selected_steam);
                    let _ = arcana::wallpaper::upgrade_local_tiles(&mut app.library, &artwork);
                    let _ = arcana::steam_library::apply_steam_playtime(&mut app.library);
                    complete(&mut app)
                })
                .is_ok();
            let categories = category_names(&app.library.games);
            let extra_protons: Vec<String> = app
                .library
                .games
                .iter()
                .filter(|game| {
                    !game.proton.is_empty() && !app.protons.iter().any(|name| name == &game.proton)
                })
                .map(|game| game.proton.clone())
                .collect();
            for proton in extra_protons {
                if !app.protons.iter().any(|name| name == &proton) {
                    app.protons.push(proton);
                }
            }
            let visible: Vec<_> = app
                .settings
                .library_row(&app.library.games, &filter, &search, now_unix())
                .into_iter()
                .cloned()
                .collect();
            let mut cover_paths = Vec::new();
            for game in &visible {
                if !game.cover.is_empty() && !cover_paths.contains(&game.cover) {
                    cover_paths.push(game.cover.clone());
                }
            }
            let first_fp = visible
                .get(selected)
                .or_else(|| visible.first())
                .map(fingerprint_of);
            let pending_art_ids: HashSet<String> = arcana::wallpaper::jobs(&app.library)
                .into_iter()
                .filter(|job| job.need_tile || job.need_banner)
                .map(|job| job.id)
                .collect();
            (
                app.protons.clone(),
                categories,
                cover_paths,
                first_fp,
                pending_art_ids,
                saved_ok,
            )
        };

        let decoded_covers: Vec<_> = cover_paths
            .into_iter()
            .filter_map(|path| {
                load_cover_thumb_rgba_scaled(&path, target_edge).map(|raw| {
                    let accent = extract_icon_accent(&raw);
                    (path, SendPixelBuf::from_raw(raw), accent)
                })
            })
            .collect();
        let decoded_detail = first_fp.and_then(|fp| decode_detail_assets(fp, viewport, || false));

        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            with_app_state(&shared, |state| {
                if !saved_ok {
                    state.ui_mut().onboarding.finishing = false;
                    window.global::<OnboardingBridge>().set_finishing(false);
                    set_notice(&window, NoticeKind::Save, None);
                    return;
                }
                for (path, buf, accent) in decoded_covers {
                    remember_cover(path, buf.into_image(), accent);
                }
                if let Some(decoded) = decoded_detail {
                    detail_lru_put(build_cached_detail(decoded));
                }
                let has_pending = !pending_art_ids.is_empty();
                state.shared().loading_art = pending_art_ids;
                {
                    let mut ui_st = state.ui_mut();
                    ui_st.categories = categories;
                    ui_st.onboarding.active = false;
                    ui_st.onboarding.finishing = false;
                }
                window.set_protons(string_model(&protons_after));
                crate::shelf::publish(&window, state);
                crate::stage::spawn_wallpapers(window.as_weak(), state.clone());
                if has_pending {
                    let timeout_ui = window.as_weak();
                    let timeout_state = state.clone();
                    slint::Timer::single_shot(Duration::from_secs(5), move || {
                        let Some(window) = timeout_ui.upgrade() else {
                            return;
                        };
                        let had_remaining = {
                            let mut app = timeout_state.shared();
                            let had = !app.loading_art.is_empty();
                            app.loading_art.clear();
                            had
                        };
                        if had_remaining {
                            crate::shelf::publish(&window, &timeout_state);
                        }
                    });
                }
                window.global::<OnboardingBridge>().set_open(false);
                crate::updates::show_pending_changelog(&window, state);
            });
        });
    });
}
