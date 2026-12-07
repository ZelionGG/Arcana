use std::path::{Path, PathBuf};

use arcana::model::{ArtMode, Game, GameKind};
use arcana::wallpaper::{save_prepared_art, ArtCandidate, ArtSlot, CurrentArtPaths, PreparedArt};

use crate::app_state::{with_ui_caches, LoadedCandUi, SlotDecision, VisualsSession};
use crate::{ArtChoiceMode, ArtTab};

pub(crate) fn slot_from_tab(tab: usize) -> ArtSlot {
    match tab {
        1 => ArtSlot::Banner,
        2 => ArtSlot::Logo,
        _ => ArtSlot::Tile,
    }
}

pub(crate) fn art_tab_from_index(tab: usize) -> ArtTab {
    match tab {
        1 => ArtTab::Banner,
        2 => ArtTab::Logo,
        _ => ArtTab::Tile,
    }
}

pub(crate) fn art_tab_index(tab: ArtTab) -> usize {
    match tab {
        ArtTab::Tile => 0,
        ArtTab::Banner => 1,
        ArtTab::Logo => 2,
    }
}

pub(crate) fn choice_mode_code(dec: &SlotDecision) -> (ArtChoiceMode, String) {
    match dec {
        SlotDecision::KeepOriginal(ArtMode::Auto) => (ArtChoiceMode::Auto, String::new()),
        SlotDecision::KeepOriginal(ArtMode::Custom) => (ArtChoiceMode::Custom, String::new()),
        SlotDecision::KeepOriginal(ArtMode::None) | SlotDecision::None => {
            (ArtChoiceMode::None, String::new())
        }
        SlotDecision::Auto(cand) => (
            ArtChoiceMode::Auto,
            cand.as_ref().map(|c| c.key.clone()).unwrap_or_default(),
        ),
        SlotDecision::Custom(cand) => (ArtChoiceMode::Custom, cand.key.clone()),
    }
}

pub(crate) fn filtered_thumbs_for(tab: usize, source_filter: i32) -> Vec<LoadedCandUi> {
    with_ui_caches(|c| {
        let Some(list) = c.visuals_thumbs.get(tab) else {
            return Vec::new();
        };
        list.iter()
            .filter(|entry| source_filter == 0 || entry.cand.source.filter_code() == source_filter)
            .cloned()
            .collect()
    })
}

pub(crate) fn visuals_session_for_game(game: &Game) -> VisualsSession {
    let app_id_hint = if game.kind == GameKind::Steam
        && !game.path.is_empty()
        && game.path.chars().all(|c| c.is_ascii_digit())
    {
        Some(game.path.clone())
    } else {
        None
    };
    let dec = |m: ArtMode| match m {
        ArtMode::None => SlotDecision::None,
        other => SlotDecision::KeepOriginal(other),
    };
    VisualsSession {
        is_add: false,
        target_game_id: Some(game.id.clone()),
        app_id_hint,
        original_title: game.title.clone(),
        current_paths: CurrentArtPaths {
            tile: game.cover.clone(),
            banner: game.banner.clone(),
            logo: game.logo.clone(),
            local_icon: game.icon.clone(),
        },
        tab: 0,
        source_filter: 0,
        decisions: [
            dec(game.cover_mode),
            dec(game.banner_mode),
            dec(game.logo_mode),
        ],
        manual_locked: [
            game.cover_mode != ArtMode::Auto,
            game.banner_mode != ArtMode::Auto,
            game.logo_mode != ArtMode::Auto,
        ],
        settled_hd: [None, None, None],
        art_query_linked: false,
        art_query_searched: String::new(),
        art_query_mirroring: false,
    }
}

pub(crate) fn commit_slot_decisions(
    game: &mut Game,
    decisions: [SlotDecision; 3],
    settled_hd: [Option<(String, PreparedArt)>; 3],
    artwork_dir: &Path,
) -> Vec<(ArtSlot, ArtMode, ArtCandidate)> {
    let mut deferred = Vec::new();
    for slot in 0..3 {
        let target_slot = slot_from_tab(slot);
        match (&decisions[slot], &settled_hd[slot]) {
            (SlotDecision::KeepOriginal(_), _) => {}
            (SlotDecision::None, _) => match target_slot {
                ArtSlot::Tile => {
                    game.cover.clear();
                    game.cover_mode = ArtMode::None;
                }
                ArtSlot::Banner => {
                    game.banner.clear();
                    game.banner_mode = ArtMode::None;
                }
                ArtSlot::Logo => {
                    game.logo.clear();
                    game.logo_mode = ArtMode::None;
                }
            },
            (SlotDecision::Auto(cand_opt), hd_opt) => {
                match target_slot {
                    ArtSlot::Tile => game.cover_mode = ArtMode::Auto,
                    ArtSlot::Banner => game.banner_mode = ArtMode::Auto,
                    ArtSlot::Logo => game.logo_mode = ArtMode::Auto,
                }
                if let Some(cand) = cand_opt {
                    let saved = hd_opt
                        .as_ref()
                        .filter(|(k, _)| k == &cand.key)
                        .and_then(|(_, prep)| save_prepared_art(&game.id, prep, artwork_dir));
                    if let Some(path) = saved {
                        apply_saved_path(game, target_slot, path);
                    } else {
                        deferred.push((target_slot, ArtMode::Auto, cand.clone()));
                    }
                }
            }
            (SlotDecision::Custom(cand), hd_opt) => {
                match target_slot {
                    ArtSlot::Tile => game.cover_mode = ArtMode::Custom,
                    ArtSlot::Banner => game.banner_mode = ArtMode::Custom,
                    ArtSlot::Logo => game.logo_mode = ArtMode::Custom,
                }
                let saved = hd_opt
                    .as_ref()
                    .filter(|(k, _)| k == &cand.key)
                    .and_then(|(_, prep)| save_prepared_art(&game.id, prep, artwork_dir));
                if let Some(path) = saved {
                    apply_saved_path(game, target_slot, path);
                } else {
                    deferred.push((target_slot, ArtMode::Custom, cand.clone()));
                }
            }
        }
    }
    deferred
}

pub(crate) fn apply_saved_path(game: &mut Game, slot: ArtSlot, path: PathBuf) {
    let path_str = path.to_string_lossy().into_owned();
    match slot {
        ArtSlot::Tile => {
            game.cover = path_str.clone();
            if !arcana::wallpaper::tile_art_is_ready(&game.icon) {
                game.icon = path_str;
            }
        }
        ArtSlot::Banner => game.banner = path_str,
        ArtSlot::Logo => game.logo = path_str,
    }
}
