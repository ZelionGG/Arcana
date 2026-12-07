use slint::{ComponentHandle, SharedString};

use arcana::paths;

use crate::app_state::AppState;
use crate::{MainWindow, OnboardingBridge};

use super::lists::{faugus_labels, filtered_choices, shown_all_checked, steam_labels};
use super::visible_steps;

pub(super) fn publish(ui: &MainWindow, state: &AppState) {
    let steam_ok = paths::which("steam").is_some();
    let umu_ok = paths::umu_bin().is_file() || paths::which("umu-run").is_some();

    let (lang_index, proton_count) = {
        let app = state.shared();
        (
            if app.lang == "fr" { 1 } else { 0 },
            app.protons.len() as i32,
        )
    };
    let (
        open,
        step,
        dot_index,
        dot_count,
        can_go_back,
        faugus_count,
        faugus_selected,
        faugus_mode,
        faugus_query,
        faugus_filtering,
        faugus_shown_all,
        faugus_items,
        steam_count,
        steam_selected,
        steam_query,
        steam_filtering,
        steam_shown_all,
        steam_items,
    ) = {
        let ui_st = state.ui();
        let steps = visible_steps(&ui_st.onboarding);
        let dot_index = steps
            .iter()
            .position(|candidate| *candidate == ui_st.onboarding.step)
            .unwrap_or(0) as i32;
        let dot_count = steps.len() as i32;
        let can_go_back = dot_index > 0;
        let faugus_count = ui_st.onboarding.faugus_entries.len() as i32;
        let faugus_selected = ui_st
            .onboarding
            .faugus_checked
            .iter()
            .filter(|checked| **checked)
            .count() as i32;
        let steam_count = ui_st.onboarding.steam_candidates.len() as i32;
        let steam_selected = ui_st
            .onboarding
            .steam_checked
            .iter()
            .filter(|checked| **checked)
            .count() as i32;
        let (faugus_titles, faugus_details) = faugus_labels(&ui_st.onboarding.faugus_entries);
        let (steam_titles, steam_details) = steam_labels(&ui_st.onboarding.steam_candidates);
        let faugus_query = ui_st.onboarding.faugus_query.clone();
        let steam_query = ui_st.onboarding.steam_query.clone();
        (
            ui_st.onboarding.active,
            ui_st.onboarding.step,
            dot_index,
            dot_count,
            can_go_back,
            faugus_count,
            faugus_selected,
            ui_st.onboarding.faugus_mode,
            faugus_query.clone(),
            !faugus_query.trim().is_empty(),
            shown_all_checked(
                &ui_st.onboarding.faugus_checked,
                &faugus_query,
                &faugus_titles,
                &faugus_details,
            ),
            filtered_choices(
                &faugus_query,
                &faugus_titles,
                &faugus_details,
                &ui_st.onboarding.faugus_checked,
            ),
            steam_count,
            steam_selected,
            steam_query.clone(),
            !steam_query.trim().is_empty(),
            shown_all_checked(
                &ui_st.onboarding.steam_checked,
                &steam_query,
                &steam_titles,
                &steam_details,
            ),
            filtered_choices(
                &steam_query,
                &steam_titles,
                &steam_details,
                &ui_st.onboarding.steam_checked,
            ),
        )
    };

    ui.global::<OnboardingBridge>().set_open(open);
    ui.global::<OnboardingBridge>().set_step(step);
    ui.global::<OnboardingBridge>().set_dot_index(dot_index);
    ui.global::<OnboardingBridge>().set_dot_count(dot_count);
    ui.global::<OnboardingBridge>().set_can_go_back(can_go_back);
    ui.global::<OnboardingBridge>().set_lang_index(lang_index);
    ui.global::<OnboardingBridge>()
        .set_faugus_count(faugus_count);
    ui.global::<OnboardingBridge>()
        .set_faugus_selected_count(faugus_selected);
    ui.global::<OnboardingBridge>().set_faugus_mode(faugus_mode);
    ui.global::<OnboardingBridge>()
        .set_faugus_query(SharedString::from(faugus_query));
    ui.global::<OnboardingBridge>()
        .set_faugus_filtering(faugus_filtering);
    ui.global::<OnboardingBridge>()
        .set_faugus_shown_all(faugus_shown_all);
    ui.global::<OnboardingBridge>()
        .set_faugus_items(faugus_items);
    ui.global::<OnboardingBridge>().set_steam_count(steam_count);
    ui.global::<OnboardingBridge>()
        .set_steam_selected_count(steam_selected);
    ui.global::<OnboardingBridge>()
        .set_steam_query(SharedString::from(steam_query));
    ui.global::<OnboardingBridge>()
        .set_steam_filtering(steam_filtering);
    ui.global::<OnboardingBridge>()
        .set_steam_shown_all(steam_shown_all);
    ui.global::<OnboardingBridge>().set_steam_items(steam_items);
    ui.global::<OnboardingBridge>().set_env_steam_ok(steam_ok);
    ui.global::<OnboardingBridge>().set_env_umu_ok(umu_ok);
    ui.global::<OnboardingBridge>()
        .set_env_proton_count(proton_count);
}
