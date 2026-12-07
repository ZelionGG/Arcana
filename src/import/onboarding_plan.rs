use std::collections::HashSet;

use crate::model::{Game, GameKind, Library};
use crate::steam_library::InstalledGame;

use super::game_factory::{new_steam_game, steam_taken};

pub const ONBOARDING_STEP_WELCOME: i32 = 0;
pub const ONBOARDING_STEP_FAUGUS: i32 = 1;
pub const ONBOARDING_STEP_STEAM: i32 = 2;
pub const ONBOARDING_STEP_ENV: i32 = 3;

pub fn onboarding_steps(has_faugus: bool, has_steam: bool) -> Vec<i32> {
    let mut steps = Vec::with_capacity(4);
    steps.push(ONBOARDING_STEP_WELCOME);
    if has_faugus {
        steps.push(ONBOARDING_STEP_FAUGUS);
    }
    if has_steam {
        steps.push(ONBOARDING_STEP_STEAM);
    }
    steps.push(ONBOARDING_STEP_ENV);
    steps
}

pub fn filter_steam_candidates(
    installed: &[InstalledGame],
    existing_games: &[Game],
    selected_faugus_steam_ids: &HashSet<String>,
) -> Vec<InstalledGame> {
    installed
        .iter()
        .filter(|game| {
            !steam_taken(existing_games, &game.app_id)
                && !selected_faugus_steam_ids.contains(&game.app_id)
        })
        .cloned()
        .collect()
}

pub fn merge_onboarding_games(
    library: &mut Library,
    faugus_selected: Vec<Game>,
    steam_selected: &[InstalledGame],
) -> usize {
    let mut added = 0;
    for game in faugus_selected {
        if library.games.iter().any(|existing| existing.id == game.id) {
            continue;
        }
        if game.kind == GameKind::Steam && steam_taken(&library.games, &game.path) {
            continue;
        }
        library.games.push(game);
        added += 1;
    }
    for game in steam_selected {
        if steam_taken(&library.games, &game.app_id) {
            continue;
        }
        let ids = library.ids();
        library
            .games
            .push(new_steam_game(&game.name, &game.app_id, &ids));
        added += 1;
    }
    added
}
