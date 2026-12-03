use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use arcana::import::{
    filter_steam_candidates, import_faugus_selected, merge_onboarding_games, onboarding_steps,
    peek_faugus_games, save_library, save_settings, FaugusEntry, ONBOARDING_STEP_FAUGUS,
    ONBOARDING_STEP_STEAM, ONBOARDING_STEP_WELCOME,
};
use arcana::model::{category_names, row_games, GameKind};
use arcana::paths;
use arcana::proton::{compatibility_dirs, list_proton_names, system_proton};
use arcana::steam_library::{installed_games, steam_roots, InstalledGame};
use arcana::wallpaper::{extract_icon_accent, load_cover_thumb_rgba_scaled};

use crate::app_state::{now_unix, string_model, AppState, OnboardingState, SendPixelBuf};
use crate::stage::{cover_edge_for_scale, window_viewport_bucket};
use crate::stage_cache::{
    build_cached_detail, decode_detail_assets, detail_lru_put, fingerprint_of, remember_cover,
};
use crate::{MainWindow, OnboardingChoice};

const FAUGUS_MODE_ALL: i32 = 0;
const FAUGUS_MODE_SELECT: i32 = 1;
const FAUGUS_MODE_FRESH: i32 = 2;

pub(crate) fn start(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let faugus_entries = peek_faugus_games(&paths::faugus_games_json());
    let faugus_checked = vec![true; faugus_entries.len()];
    let roots = steam_roots();
    let steam_installed = installed_games(&roots);
    {
        let mut app = state.lock().expect("library");
        app.onboarding = OnboardingState {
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
        recompute_steam_candidates(&mut app);
    }
    ui.set_onboarding_finishing(false);
    ui.set_onboarding_skip_confirm(false);
    ui.set_onboarding_intro_stage(0);
    ui.set_onboarding_slide_anim(false);
    ui.set_onboarding_slide_dir(1);
    ui.set_onboarding_slide_t(1.0);
    ui.set_onboarding_proton_busy(false);
    ui.set_onboarding_proton_phase(0);
    ui.set_onboarding_proton_known(false);
    ui.set_onboarding_proton_progress(0.0);
    ui.set_onboarding_proton_amount(SharedString::new());
    ui.set_onboarding_proton_status(SharedString::new());
    ui.set_onboarding_search_focused(false);
    publish(ui, state);

    for (delay_ms, stage) in [(550u64, 1i32), (1350, 2), (2100, 3)] {
        let weak = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(delay_ms), move || {
            if let Some(window) = weak.upgrade() {
                if window.get_onboarding_open() && window.get_onboarding_intro_stage() < stage {
                    window.set_onboarding_intro_stage(stage);
                }
            }
        });
    }
}

pub(crate) fn attach(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_pick_lang(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            pick_lang(&ui, &ui_state, index);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_next_step(move || {
        if let Some(ui) = ui_weak.upgrade() {
            move_step(&ui, &ui_state, 1);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_prev_step(move || {
        if let Some(ui) = ui_weak.upgrade() {
            move_step(&ui, &ui_state, -1);
        }
    });

    let ui_weak = ui.as_weak();
    ui.on_onboarding_request_skip(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_onboarding_skip_confirm(true);
        }
    });

    let ui_weak = ui.as_weak();
    ui.on_onboarding_cancel_skip(move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_onboarding_skip_confirm(false);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_confirm_skip(move || {
        if let Some(ui) = ui_weak.upgrade() {
            confirm_skip(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_pick_faugus_mode(move |mode| {
        if let Some(ui) = ui_weak.upgrade() {
            let leave_select = {
                let mut app = ui_state.lock().expect("library");
                app.onboarding.faugus_mode = mode.clamp(FAUGUS_MODE_ALL, FAUGUS_MODE_FRESH);
                let leave_select = app.onboarding.faugus_mode != FAUGUS_MODE_SELECT;
                if leave_select {
                    app.onboarding.faugus_query.clear();
                }
                recompute_steam_candidates(&mut app);
                leave_select
            };
            if leave_select {
                ui.set_onboarding_search_focused(false);
            }
            publish(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_toggle_faugus_item(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            {
                let mut app = ui_state.lock().expect("library");
                if let Some(slot) = app.onboarding.faugus_checked.get_mut(index as usize) {
                    *slot = !*slot;
                }
                recompute_steam_candidates(&mut app);
            }
            publish(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_toggle_faugus_all(move || {
        if let Some(ui) = ui_weak.upgrade() {
            {
                let mut app = ui_state.lock().expect("library");
                let (titles, details) = faugus_labels(&app.onboarding.faugus_entries);
                let query = app.onboarding.faugus_query.clone();
                toggle_shown(
                    &mut app.onboarding.faugus_checked,
                    &query,
                    &titles,
                    &details,
                );
                recompute_steam_candidates(&mut app);
            }
            publish(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_toggle_steam_item(move |index| {
        if let Some(ui) = ui_weak.upgrade() {
            {
                let mut app = ui_state.lock().expect("library");
                if let Some(slot) = app.onboarding.steam_checked.get_mut(index as usize) {
                    *slot = !*slot;
                }
            }
            publish(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_toggle_steam_all(move || {
        if let Some(ui) = ui_weak.upgrade() {
            {
                let mut app = ui_state.lock().expect("library");
                let (titles, details) = steam_labels(&app.onboarding.steam_candidates);
                let query = app.onboarding.steam_query.clone();
                toggle_shown(&mut app.onboarding.steam_checked, &query, &titles, &details);
            }
            publish(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_edit_faugus_query(move |text| {
        if let Some(ui) = ui_weak.upgrade() {
            {
                let mut app = ui_state.lock().expect("library");
                app.onboarding.faugus_query = text.to_string();
            }
            publish(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_edit_steam_query(move |text| {
        if let Some(ui) = ui_weak.upgrade() {
            {
                let mut app = ui_state.lock().expect("library");
                app.onboarding.steam_query = text.to_string();
            }
            publish(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_clear_search(move || {
        if let Some(ui) = ui_weak.upgrade() {
            {
                let mut app = ui_state.lock().expect("library");
                match app.onboarding.step {
                    ONBOARDING_STEP_FAUGUS => app.onboarding.faugus_query.clear(),
                    ONBOARDING_STEP_STEAM => app.onboarding.steam_query.clear(),
                    _ => {}
                }
            }
            publish(&ui, &ui_state);
        }
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_install_proton(move || {
        install_default_proton(&ui_weak, &ui_state);
    });

    let ui_weak = ui.as_weak();
    let ui_state = state.clone();
    ui.on_onboarding_finish(move || {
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

fn recompute_steam_candidates(app: &mut AppState) {
    let previous: HashMap<String, bool> = app
        .onboarding
        .steam_candidates
        .iter()
        .zip(app.onboarding.steam_checked.iter())
        .map(|(game, checked)| (game.app_id.clone(), *checked))
        .collect();
    let taken_faugus = selected_faugus_steam_ids(&app.onboarding);
    let candidates = filter_steam_candidates(
        &app.onboarding.steam_installed,
        &app.library.games,
        &taken_faugus,
    );
    let checked = candidates
        .iter()
        .map(|game| previous.get(&game.app_id).copied().unwrap_or(true))
        .collect();
    app.onboarding.steam_candidates = candidates;
    app.onboarding.steam_checked = checked;
}

fn visible_steps(onboarding: &OnboardingState) -> Vec<i32> {
    onboarding_steps(
        !onboarding.faugus_entries.is_empty(),
        !onboarding.steam_candidates.is_empty(),
    )
}

fn move_step(ui: &MainWindow, state: &Arc<Mutex<AppState>>, delta: i32) {
    let changed = {
        let mut app = state.lock().expect("library");
        recompute_steam_candidates(&mut app);
        let steps = visible_steps(&app.onboarding);
        let pos = steps
            .iter()
            .position(|step| *step == app.onboarding.step)
            .unwrap_or(0) as i32;
        let next_pos = (pos + delta).clamp(0, (steps.len().saturating_sub(1)) as i32) as usize;
        let next_step = steps[next_pos];
        let changed = next_step != app.onboarding.step;
        app.onboarding.step = next_step;
        if changed {
            app.onboarding.faugus_query.clear();
            app.onboarding.steam_query.clear();
        }
        changed
    };
    if changed {
        ui.set_onboarding_search_focused(false);
    }
    if changed {
        ui.set_onboarding_intro_stage(3);
        ui.set_onboarding_slide_anim(false);
        ui.set_onboarding_slide_dir(if delta >= 0 { 1 } else { -1 });
        ui.set_onboarding_slide_t(0.0);
    }
    publish(ui, state);
    if changed {
        let weak = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(16), move || {
            if let Some(window) = weak.upgrade() {
                window.set_onboarding_slide_anim(true);
                window.set_onboarding_slide_t(1.0);
            }
        });
    }
}

fn pick_lang(ui: &MainWindow, state: &Arc<Mutex<AppState>>, index: i32) {
    let code = if index == 1 { "fr" } else { "en" };
    let _ = slint::select_bundled_translation(code);
    {
        let mut app = state.lock().expect("library");
        app.lang = code;
        app.settings.language = code.to_string();
        let _ = save_settings(&app.settings_path, &app.settings);
    }
    publish(ui, state);
}

fn kind_label(kind: GameKind) -> &'static str {
    match kind {
        GameKind::Steam => "Steam",
        GameKind::Umu => "Windows",
        GameKind::Native => "Linux",
    }
}

fn list_query_matches(query: &str, title: &str, detail: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    let needle = query.to_lowercase();
    title.to_lowercase().contains(&needle)
        || (!detail.is_empty() && detail.to_lowercase().contains(&needle))
}

fn toggle_shown(checked: &mut [bool], query: &str, titles: &[String], details: &[String]) {
    let shown: Vec<usize> = titles
        .iter()
        .zip(details.iter())
        .enumerate()
        .filter(|(_, (title, detail))| list_query_matches(query, title, detail))
        .map(|(index, _)| index)
        .collect();
    if shown.is_empty() {
        return;
    }
    let all_checked = shown
        .iter()
        .all(|index| checked.get(*index).copied().unwrap_or(false));
    for index in shown {
        if let Some(slot) = checked.get_mut(index) {
            *slot = !all_checked;
        }
    }
}

fn shown_all_checked(checked: &[bool], query: &str, titles: &[String], details: &[String]) -> bool {
    let mut any = false;
    for (index, (title, detail)) in titles.iter().zip(details.iter()).enumerate() {
        if !list_query_matches(query, title, detail) {
            continue;
        }
        any = true;
        if !checked.get(index).copied().unwrap_or(false) {
            return false;
        }
    }
    any
}

fn faugus_labels(entries: &[FaugusEntry]) -> (Vec<String>, Vec<String>) {
    let titles = entries.iter().map(|entry| entry.title.clone()).collect();
    let details = entries
        .iter()
        .map(|entry| kind_label(entry.kind).to_string())
        .collect();
    (titles, details)
}

fn steam_labels(entries: &[InstalledGame]) -> (Vec<String>, Vec<String>) {
    let titles = entries.iter().map(|entry| entry.name.clone()).collect();
    let details = vec![String::new(); entries.len()];
    (titles, details)
}

fn filtered_choices(
    query: &str,
    titles: &[String],
    details: &[String],
    checked: &[bool],
) -> ModelRc<OnboardingChoice> {
    ModelRc::new(VecModel::from(
        titles
            .iter()
            .zip(details.iter())
            .zip(checked.iter())
            .enumerate()
            .filter(|(_, ((title, detail), _))| list_query_matches(query, title, detail))
            .map(|(index, ((title, detail), is_checked))| OnboardingChoice {
                title: SharedString::from(title.as_str()),
                detail: SharedString::from(detail.as_str()),
                checked: *is_checked,
                source_index: index as i32,
            })
            .collect::<Vec<_>>(),
    ))
}

fn publish(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let steam_ok = paths::which("steam").is_some();
    let umu_ok = paths::umu_bin().is_file() || paths::which("umu-run").is_some();

    let (
        open,
        step,
        dot_index,
        dot_count,
        can_go_back,
        lang_index,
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
        proton_count,
    ) = {
        let app = state.lock().expect("library");
        let steps = visible_steps(&app.onboarding);
        let dot_index = steps
            .iter()
            .position(|candidate| *candidate == app.onboarding.step)
            .unwrap_or(0) as i32;
        let dot_count = steps.len() as i32;
        let can_go_back = dot_index > 0;
        let lang_index = if app.lang == "fr" { 1 } else { 0 };
        let faugus_count = app.onboarding.faugus_entries.len() as i32;
        let faugus_selected = app
            .onboarding
            .faugus_checked
            .iter()
            .filter(|checked| **checked)
            .count() as i32;
        let steam_count = app.onboarding.steam_candidates.len() as i32;
        let steam_selected = app
            .onboarding
            .steam_checked
            .iter()
            .filter(|checked| **checked)
            .count() as i32;
        let (faugus_titles, faugus_details) = faugus_labels(&app.onboarding.faugus_entries);
        let (steam_titles, steam_details) = steam_labels(&app.onboarding.steam_candidates);
        let faugus_query = app.onboarding.faugus_query.clone();
        let steam_query = app.onboarding.steam_query.clone();
        (
            app.onboarding.active,
            app.onboarding.step,
            dot_index,
            dot_count,
            can_go_back,
            lang_index,
            faugus_count,
            faugus_selected,
            app.onboarding.faugus_mode,
            faugus_query.clone(),
            !faugus_query.trim().is_empty(),
            shown_all_checked(
                &app.onboarding.faugus_checked,
                &faugus_query,
                &faugus_titles,
                &faugus_details,
            ),
            filtered_choices(
                &faugus_query,
                &faugus_titles,
                &faugus_details,
                &app.onboarding.faugus_checked,
            ),
            steam_count,
            steam_selected,
            steam_query.clone(),
            !steam_query.trim().is_empty(),
            shown_all_checked(
                &app.onboarding.steam_checked,
                &steam_query,
                &steam_titles,
                &steam_details,
            ),
            filtered_choices(
                &steam_query,
                &steam_titles,
                &steam_details,
                &app.onboarding.steam_checked,
            ),
            app.protons.len() as i32,
        )
    };

    ui.set_onboarding_open(open);
    ui.set_onboarding_step(step);
    ui.set_onboarding_dot_index(dot_index);
    ui.set_onboarding_dot_count(dot_count);
    ui.set_onboarding_can_go_back(can_go_back);
    ui.set_onboarding_lang_index(lang_index);
    ui.set_onboarding_faugus_count(faugus_count);
    ui.set_onboarding_faugus_selected_count(faugus_selected);
    ui.set_onboarding_faugus_mode(faugus_mode);
    ui.set_onboarding_faugus_query(SharedString::from(faugus_query));
    ui.set_onboarding_faugus_filtering(faugus_filtering);
    ui.set_onboarding_faugus_shown_all(faugus_shown_all);
    ui.set_onboarding_faugus_items(faugus_items);
    ui.set_onboarding_steam_count(steam_count);
    ui.set_onboarding_steam_selected_count(steam_selected);
    ui.set_onboarding_steam_query(SharedString::from(steam_query));
    ui.set_onboarding_steam_filtering(steam_filtering);
    ui.set_onboarding_steam_shown_all(steam_shown_all);
    ui.set_onboarding_steam_items(steam_items);
    ui.set_onboarding_env_steam_ok(steam_ok);
    ui.set_onboarding_env_umu_ok(umu_ok);
    ui.set_onboarding_env_proton_count(proton_count);
}

fn show_proton_progress(ui: &slint::Weak<MainWindow>, event: arcana::proton_manager::InstallEvent) {
    let ui = ui.clone();
    let _ = slint::invoke_from_event_loop(move || {
        let Some(window) = ui.upgrade() else {
            return;
        };
        match event {
            arcana::proton_manager::InstallEvent::Download { received, total } => {
                window.set_onboarding_proton_phase(1);
                if let Some(total) = total.filter(|total| *total > 0) {
                    let fraction = (received as f32 / total as f32).clamp(0.0, 1.0);
                    window.set_onboarding_proton_known(true);
                    window.set_onboarding_proton_progress(fraction);
                    window.set_onboarding_proton_amount(
                        format!("{}%", (fraction * 100.0) as u32).into(),
                    );
                } else {
                    window.set_onboarding_proton_known(false);
                    window.set_onboarding_proton_amount(
                        crate::settings::format_bytes(received).into(),
                    );
                }
            }
            arcana::proton_manager::InstallEvent::Extract => {
                window.set_onboarding_proton_phase(2);
                window.set_onboarding_proton_known(true);
                window.set_onboarding_proton_progress(1.0);
            }
        }
    });
}

fn install_default_proton(ui: &slint::Weak<MainWindow>, state: &Arc<Mutex<AppState>>) {
    let Some(window) = ui.upgrade() else {
        return;
    };
    if window.get_onboarding_proton_busy() {
        return;
    }
    let cancel = arcana::proton_manager::cancel_flag();
    state.lock().expect("library").onboarding.proton_cancel = Some(cancel.clone());
    window.set_onboarding_proton_busy(true);
    window.set_onboarding_proton_phase(1);
    window.set_onboarding_proton_known(false);
    window.set_onboarding_proton_progress(0.0);
    window.set_onboarding_proton_amount(SharedString::new());
    window.set_onboarding_proton_status(SharedString::new());

    let ui_progress = ui.clone();
    let ui_done = ui.clone();
    let state = state.clone();
    std::thread::spawn(move || {
        let result = arcana::proton_manager::ensure_alias(
            arcana::DEFAULT_PROTON,
            true,
            &cancel,
            |event| show_proton_progress(&ui_progress, event),
        );
        let _ = slint::invoke_from_event_loop(move || {
            let Some(window) = ui_done.upgrade() else {
                return;
            };
            window.set_onboarding_proton_busy(false);
            window.set_onboarding_proton_phase(0);
            let system = system_proton();
            let dirs = compatibility_dirs();
            let protons = list_proton_names(&dirs, system.as_deref());
            let (count, lang) = {
                let mut app = state.lock().expect("library");
                app.onboarding.proton_cancel = None;
                app.protons = protons.clone();
                (app.protons.len() as i32, app.lang)
            };
            window.set_protons(string_model(&protons));
            window.set_onboarding_env_proton_count(count);
            if let Err(stop) = result {
                let message = match (stop, lang == "fr") {
                    (arcana::proton_manager::AliasStop::Cancelled, true) => "Installation annulée.",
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
                window.set_onboarding_proton_status(message.into());
            }
        });
    });
}

fn confirm_skip(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    {
        let mut app = state.lock().expect("library");
        app.settings.onboarding_done = true;
        let _ = save_settings(&app.settings_path, &app.settings);
        if !app.library_path.is_file() {
            let _ = save_library(&app.library_path, &app.library);
        }
        app.onboarding.active = false;
    }
    ui.set_onboarding_skip_confirm(false);
    ui.set_onboarding_open(false);
    crate::shelf::publish(ui, state);
}

fn finish(ui: &MainWindow, state: &Arc<Mutex<AppState>>) {
    let scale = ui.window().scale_factor();
    let (bw, bh, pct) = window_viewport_bucket(ui);
    let (selected_faugus_ids, selected_steam, has_existing_games) = {
        let mut app = state.lock().expect("library");
        if app.onboarding.finishing {
            return;
        }
        app.loader.set_viewport(bw, bh, pct);
        recompute_steam_candidates(&mut app);
        let faugus_ids: HashSet<String> = match app.onboarding.faugus_mode {
            FAUGUS_MODE_ALL => app
                .onboarding
                .faugus_entries
                .iter()
                .map(|entry| entry.id.clone())
                .collect(),
            FAUGUS_MODE_SELECT => app
                .onboarding
                .faugus_entries
                .iter()
                .zip(app.onboarding.faugus_checked.iter())
                .filter(|(_, checked)| **checked)
                .map(|(entry, _)| entry.id.clone())
                .collect(),
            _ => HashSet::new(),
        };
        let steam_games: Vec<InstalledGame> = app
            .onboarding
            .steam_candidates
            .iter()
            .zip(app.onboarding.steam_checked.iter())
            .filter(|(_, checked)| **checked)
            .map(|(game, _)| game.clone())
            .collect();
        let has_existing = !app.library.games.is_empty();
        if !faugus_ids.is_empty() || !steam_games.is_empty() || has_existing {
            app.onboarding.finishing = true;
        } else {
            app.settings.onboarding_done = true;
            let _ = save_library(&app.library_path, &app.library);
            let _ = save_settings(&app.settings_path, &app.settings);
            app.onboarding.active = false;
        }
        (faugus_ids, steam_games, has_existing)
    };

    if selected_faugus_ids.is_empty() && selected_steam.is_empty() && !has_existing_games {
        ui.set_onboarding_skip_confirm(false);
        ui.set_onboarding_open(false);
        crate::shelf::publish(ui, state);
        return;
    }

    ui.set_onboarding_skip_confirm(false);
    ui.set_onboarding_finishing(true);

    let weak = ui.as_weak();
    let state = state.clone();
    let viewport = (bw, bh, scale);
    let target_edge = cover_edge_for_scale(scale);

    std::thread::spawn(move || {
        let artwork = paths::artwork_dir();
        let faugus_games = if selected_faugus_ids.is_empty() {
            Vec::new()
        } else {
            import_faugus_selected(&paths::faugus_games_json(), &artwork, &selected_faugus_ids)
                .unwrap_or_default()
        };

        let (protons_after, cover_paths, first_fp, pending_art_ids) = {
            let mut app = state.lock().expect("library");
            let _ = merge_onboarding_games(&mut app.library, faugus_games, &selected_steam);
            let _ = arcana::wallpaper::upgrade_local_tiles(&mut app.library, &artwork);
            let _ = arcana::steam_library::apply_steam_playtime(&mut app.library);
            app.categories = category_names(&app.library.games);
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
            app.settings.onboarding_done = true;
            let _ = save_library(&app.library_path, &app.library);
            let _ = save_settings(&app.settings_path, &app.settings);

            let visible: Vec<_> =
                row_games(&app.library.games, &app.filter, &app.search, now_unix())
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
                .get(app.selected)
                .or_else(|| visible.first())
                .map(fingerprint_of);
            let pending_art_ids: HashSet<String> = arcana::wallpaper::jobs(&app.library)
                .into_iter()
                .filter(|job| job.need_tile || job.need_banner)
                .map(|job| job.id)
                .collect();
            (app.protons.clone(), cover_paths, first_fp, pending_art_ids)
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
            for (path, buf, accent) in decoded_covers {
                remember_cover(path, buf.into_image(), accent);
            }
            if let Some(decoded) = decoded_detail {
                detail_lru_put(build_cached_detail(decoded));
            }
            let has_pending = !pending_art_ids.is_empty();
            {
                let mut app = state.lock().expect("library");
                app.loading_art = pending_art_ids;
                app.onboarding.active = false;
                app.onboarding.finishing = false;
            }
            window.set_protons(string_model(&protons_after));
            crate::shelf::publish(&window, &state);
            crate::stage::spawn_wallpapers(window.as_weak(), state.clone());
            if has_pending {
                let timeout_ui = window.as_weak();
                let timeout_state = state.clone();
                slint::Timer::single_shot(Duration::from_secs(5), move || {
                    let Some(window) = timeout_ui.upgrade() else {
                        return;
                    };
                    let had_remaining = {
                        let mut app = timeout_state.lock().expect("library");
                        let had = !app.loading_art.is_empty();
                        app.loading_art.clear();
                        had
                    };
                    if had_remaining {
                        crate::shelf::publish(&window, &timeout_state);
                    }
                });
            }
            window.set_onboarding_open(false);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::{list_query_matches, shown_all_checked, toggle_shown};

    #[test]
    fn query_matches_title_and_detail_ignoring_case() {
        assert!(list_query_matches("", "AION 2", "Steam"));
        assert!(list_query_matches("   ", "AION 2", "Steam"));
        assert!(list_query_matches("aion", "AION 2", "Steam"));
        assert!(list_query_matches("WINDOWS", "True Bond", "Windows"));
        assert!(!list_query_matches("portal", "AION 2", "Steam"));
        assert!(!list_query_matches("linux", "Portal 2", ""));
    }

    #[test]
    fn select_shown_only_toggles_visible_rows() {
        let titles = vec!["AION 2".into(), "Portal 2".into(), "Bond".into()];
        let details = vec!["Steam".into(), "Windows".into(), "Linux".into()];
        let mut checked = vec![true, false, true];

        toggle_shown(&mut checked, "windows", &titles, &details);
        assert_eq!(checked, vec![true, true, true]);
        assert!(shown_all_checked(&checked, "windows", &titles, &details));

        toggle_shown(&mut checked, "windows", &titles, &details);
        assert_eq!(checked, vec![true, false, true]);
        assert!(!shown_all_checked(&checked, "windows", &titles, &details));

        toggle_shown(&mut checked, "missing", &titles, &details);
        assert_eq!(checked, vec![true, false, true]);
        assert!(!shown_all_checked(&checked, "missing", &titles, &details));

        toggle_shown(&mut checked, "", &titles, &details);
        assert_eq!(checked, vec![true, true, true]);
        toggle_shown(&mut checked, "", &titles, &details);
        assert_eq!(checked, vec![false, false, false]);
    }
}
