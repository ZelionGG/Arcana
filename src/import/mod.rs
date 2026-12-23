mod desktop;
mod faugus;
mod game_factory;
mod onboarding_plan;
pub(crate) mod storage;
#[cfg(test)]
mod tests;

pub use desktop::{
    forget_game_files, install_app_launcher, prefix_shared, rewrite_shortcut_if_present,
    shortcut_path, sync_autostart, write_shortcut,
};
pub use faugus::{import_faugus, import_faugus_selected, peek_faugus_games, FaugusEntry};
pub use game_factory::{
    epic_taken, new_client_game, new_epic_game, new_game, new_linux_game, new_steam_game,
    steam_taken,
};
pub use onboarding_plan::{
    filter_steam_candidates, merge_onboarding_games, onboarding_steps, ONBOARDING_STEP_ENV,
    ONBOARDING_STEP_FAUGUS, ONBOARDING_STEP_STEAM, ONBOARDING_STEP_WELCOME,
};
pub use storage::{
    commit_categories, commit_library, load_library, load_or_import, load_settings, save_library,
    save_settings, update_library,
};
