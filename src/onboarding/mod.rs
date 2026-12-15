use std::collections::{HashMap, HashSet};
use std::time::Duration;

use slint::{ComponentHandle, SharedString};

use arcana::import::{
    filter_steam_candidates, onboarding_steps, peek_faugus_games, ONBOARDING_STEP_FAUGUS,
    ONBOARDING_STEP_STEAM, ONBOARDING_STEP_WELCOME,
};
use arcana::model::Game;
use arcana::paths;
use arcana::steam_library::{installed_games, steam_roots};

use crate::app_state::{save_settings_noticing, AppState, OnboardingState, UiState};
use crate::{MainWindow, OnboardingBridge, TransferPhase};

mod finish;
mod lists;
mod publish;

use finish::{confirm_skip, finish, install_default_proton};
use lists::{faugus_labels, steam_labels, toggle_shown};
use publish::publish;

pub(super) const FAUGUS_MODE_ALL: i32 = 0;
pub(super) const FAUGUS_MODE_SELECT: i32 = 1;
pub(super) const FAUGUS_MODE_FRESH: i32 = 2;

pub(crate) fn needs_setup(settings: &arcana::model::AppSettings) -> bool {
    !settings.onboarding_done
        && (!paths::library_path().is_file()
            || paths::data_dir().join(".onboarding-pending").is_file())
}

pub(crate) fn start(ui: &MainWindow, state: &AppState) {
    let faugus_entries = peek_faugus_games(&paths::faugus_games_json());
    let faugus_checked = vec![true; faugus_entries.len()];
    let roots = steam_roots();
    let steam_installed = installed_games(&roots);
    {
        let mut ui_st = state.ui_mut();
        ui_st.onboarding = OnboardingState {
            active: true,
            finishing: false,
            step: ONBOARDING_STEP_WELCOME,
            faugus_entries,
            faugus_checked,
            faugus_mode: FAUGUS_MODE_ALL,
            faugus_query: String::new(),
            steam_installed,
            steam_candidates: Vec::new(),
            steam_checked: Vec::new(),
            steam_query: String::new(),
            proton_cancel: None,
        };
        let app = state.shared();
        recompute_steam_candidates(&mut ui_st, &app.library.games);
    }
    ui.global::<OnboardingBridge>().set_finishing(false);
    ui.global::<OnboardingBridge>().set_skip_confirm(false);
    ui.global::<OnboardingBridge>().set_intro_stage(0);
    ui.global::<OnboardingBridge>().set_slide_anim(false);
    ui.global::<OnboardingBridge>().set_slide_dir(1);
    ui.global::<OnboardingBridge>().set_slide_t(1.0);
    ui.global::<OnboardingBridge>().set_proton_busy(false);
    ui.global::<OnboardingBridge>()
        .set_proton_phase(TransferPhase::Idle);
    ui.global::<OnboardingBridge>().set_proton_known(false);
    ui.global::<OnboardingBridge>().set_proton_progress(0.0);
    ui.global::<OnboardingBridge>()
        .set_proton_amount(SharedString::new());
    ui.global::<OnboardingBridge>()
        .set_proton_status(SharedString::new());
    ui.global::<OnboardingBridge>().set_search_focused(false);
    publish(ui, state);

    for (delay_ms, stage) in [(550u64, 1i32), (1350, 2), (2100, 3)] {
        let weak = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(delay_ms), move || {
            if let Some(window) = weak.upgrade() {
                if window.global::<OnboardingBridge>().get_open()
                    && window.global::<OnboardingBridge>().get_intro_stage() < stage
                {
                    window.global::<OnboardingBridge>().set_intro_stage(stage);
                }
            }
        });
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &AppState) {
    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>().on_pick_lang(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            pick_lang(&ui, &ui_state, index);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>().on_next_step(move || {
        if let Some(ui) = ui_weak.upgrade() {
            move_step(&ui, &ui_state, 1);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>().on_prev_step(move || {
        if let Some(ui) = ui_weak.upgrade() {
            move_step(&ui, &ui_state, -1);
        }
    });

    let ui_weak = ui.as_weak();
    ui.global::<OnboardingBridge>().on_request_skip(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.global::<OnboardingBridge>().set_skip_confirm(true);
        }
    });

    let ui_weak = ui.as_weak();
    ui.global::<OnboardingBridge>().on_cancel_skip(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.global::<OnboardingBridge>().set_skip_confirm(false);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>().on_confirm_skip(move || {
        if let Some(ui) = ui_weak.upgrade() {
            confirm_skip(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>()
        .on_pick_faugus_mode(move |mode| {
            if let Some(ui) = ui_weak.upgrade() {
                let leave_select = {
                    let mut ui_st = ui_state.ui_mut();
                    ui_st.onboarding.faugus_mode = mode.clamp(FAUGUS_MODE_ALL, FAUGUS_MODE_FRESH);
                    let leave_select = ui_st.onboarding.faugus_mode != FAUGUS_MODE_SELECT;
                    if leave_select {
                        ui_st.onboarding.faugus_query.clear();
                    }
                    let app = ui_state.shared();
                    recompute_steam_candidates(&mut ui_st, &app.library.games);
                    leave_select
                };
                if leave_select {
                    ui.global::<OnboardingBridge>().set_search_focused(false);
                }
                publish(&ui, &ui_state);
            }
        });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>()
        .on_toggle_faugus_item(move |index| {
            if let Some(ui) = ui_weak.upgrade() {
                {
                    let mut ui_st = ui_state.ui_mut();
                    if let Some(slot) = ui_st.onboarding.faugus_checked.get_mut(index as usize) {
                        *slot = !*slot;
                    }
                    let app = ui_state.shared();
                    recompute_steam_candidates(&mut ui_st, &app.library.games);
                }
                publish(&ui, &ui_state);
            }
        });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>()
        .on_toggle_faugus_all(move || {
            if let Some(ui) = ui_weak.upgrade() {
                {
                    let mut ui_st = ui_state.ui_mut();
                    let (titles, details) = faugus_labels(&ui_st.onboarding.faugus_entries);
                    let query = ui_st.onboarding.faugus_query.clone();
                    toggle_shown(
                        &mut ui_st.onboarding.faugus_checked,
                        &query,
                        &titles,
                        &details,
                    );
                    let app = ui_state.shared();
                    recompute_steam_candidates(&mut ui_st, &app.library.games);
                }
                publish(&ui, &ui_state);
            }
        });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>()
        .on_toggle_steam_item(move |index| {
            if let Some(ui) = ui_weak.upgrade() {
                if let Some(slot) = ui_state
                    .ui_mut()
                    .onboarding
                    .steam_checked
                    .get_mut(index as usize)
                {
                    *slot = !*slot;
                }
                publish(&ui, &ui_state);
            }
        });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>()
        .on_toggle_steam_all(move || {
            if let Some(ui) = ui_weak.upgrade() {
                {
                    let mut ui_st = ui_state.ui_mut();
                    let (titles, details) = steam_labels(&ui_st.onboarding.steam_candidates);
                    let query = ui_st.onboarding.steam_query.clone();
                    toggle_shown(
                        &mut ui_st.onboarding.steam_checked,
                        &query,
                        &titles,
                        &details,
                    );
                }
                publish(&ui, &ui_state);
            }
        });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>()
        .on_edit_faugus_query(move |text| {
            if let Some(ui) = ui_weak.upgrade() {
                ui_state.ui_mut().onboarding.faugus_query = text.to_string();
                publish(&ui, &ui_state);
            }
        });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>()
        .on_edit_steam_query(move |text| {
            if let Some(ui) = ui_weak.upgrade() {
                ui_state.ui_mut().onboarding.steam_query = text.to_string();
                publish(&ui, &ui_state);
            }
        });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>().on_clear_search(move || {
        if let Some(ui) = ui_weak.upgrade() {
            {
                let mut ui_st = ui_state.ui_mut();
                match ui_st.onboarding.step {
                    ONBOARDING_STEP_FAUGUS => ui_st.onboarding.faugus_query.clear(),
                    ONBOARDING_STEP_STEAM => ui_st.onboarding.steam_query.clear(),
                    _ => {}
                }
            }
            publish(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>().on_install_proton(move || {
        install_default_proton(&ui_weak, &ui_state);
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.global::<OnboardingBridge>().on_finish(move || {
        if let Some(ui) = ui_weak.upgrade() {
            finish(&ui, &ui_state);
        }
    });
}

fn selected_faugus_steam_ids(onboarding: &OnboardingState) -> HashSet<String> {
    match onboarding.faugus_mode {
        FAUGUS_MODE_ALL => onboarding
            .faugus_entries
            .iter()
            .filter_map(|entry| entry.steam_app_id.clone())
            .collect(),
        FAUGUS_MODE_SELECT => onboarding
            .faugus_entries
            .iter()
            .zip(onboarding.faugus_checked.iter())
            .filter(|(_, checked)| **checked)
            .filter_map(|(entry, _)| entry.steam_app_id.clone())
            .collect(),
        _ => HashSet::new(),
    }
}

pub(super) fn recompute_steam_candidates(ui_st: &mut UiState, existing_games: &[Game]) {
    let previous: HashMap<String, bool> = ui_st
        .onboarding
        .steam_candidates
        .iter()
        .zip(ui_st.onboarding.steam_checked.iter())
        .map(|(game, checked)| (game.app_id.clone(), *checked))
        .collect();
    let taken_faugus = selected_faugus_steam_ids(&ui_st.onboarding);
    let candidates = filter_steam_candidates(
        &ui_st.onboarding.steam_installed,
        existing_games,
        &taken_faugus,
    );
    let checked = candidates
        .iter()
        .map(|game| previous.get(&game.app_id).copied().unwrap_or(true))
        .collect();
    ui_st.onboarding.steam_candidates = candidates;
    ui_st.onboarding.steam_checked = checked;
}

pub(super) fn visible_steps(onboarding: &OnboardingState) -> Vec<i32> {
    onboarding_steps(
        !onboarding.faugus_entries.is_empty(),
        !onboarding.steam_candidates.is_empty(),
    )
}

fn move_step(ui: &MainWindow, state: &AppState, delta: i32) {
    let changed = {
        let mut ui_st = state.ui_mut();
        {
            let app = state.shared();
            recompute_steam_candidates(&mut ui_st, &app.library.games);
        }
        let steps = visible_steps(&ui_st.onboarding);
        let pos = steps
            .iter()
            .position(|step| *step == ui_st.onboarding.step)
            .unwrap_or(0) as i32;
        let next_pos = (pos + delta).clamp(0, (steps.len().saturating_sub(1)) as i32) as usize;
        let next_step = steps[next_pos];
        let changed = next_step != ui_st.onboarding.step;
        ui_st.onboarding.step = next_step;
        if changed {
            ui_st.onboarding.faugus_query.clear();
            ui_st.onboarding.steam_query.clear();
        }
        changed
    };
    if changed {
        ui.global::<OnboardingBridge>().set_search_focused(false);
    }
    if changed {
        ui.global::<OnboardingBridge>().set_intro_stage(3);
        ui.global::<OnboardingBridge>().set_slide_anim(false);
        ui.global::<OnboardingBridge>()
            .set_slide_dir(if delta >= 0 { 1 } else { -1 });
        ui.global::<OnboardingBridge>().set_slide_t(0.0);
    }
    publish(ui, state);
    if changed {
        let weak = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(16), move || {
            if let Some(window) = weak.upgrade() {
                window.global::<OnboardingBridge>().set_slide_anim(true);
                window.global::<OnboardingBridge>().set_slide_t(1.0);
            }
        });
    }
}

fn pick_lang(ui: &MainWindow, state: &AppState, index: i32) {
    let code = if index == 1 { "fr" } else { "en" };
    let _ = slint::select_bundled_translation(code);
    {
        let mut app = state.shared();
        app.lang = code;
        app.settings.language = code.to_string();
        save_settings_noticing(ui, &app.settings_path, &app.settings);
    }
    publish(ui, state);
}
