use std::collections::HashSet;
use std::path::Path;

use crate::model::{slugify, umu_game_id, ArtMode, Game, GameKind};

pub fn new_game(title: &str, exe: &Path, prefix_root: &Path, existing: &HashSet<String>) -> Game {
    let title = {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            exe.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("Game")
                .to_string()
        } else {
            trimmed.to_string()
        }
    };
    let id = crate::model::unique_id(&slugify(&title), existing);
    let prefix = prefix_root.join(&id);
    fresh_game(
        id,
        title,
        GameKind::Umu,
        exe.to_string_lossy().into_owned(),
        prefix.to_string_lossy().into_owned(),
        String::new(),
        String::new(),
    )
}

pub fn new_epic_game(title: &str, identity: &str, existing: &HashSet<String>) -> Game {
    let title = {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            identity.to_string()
        } else {
            trimmed.to_string()
        }
    };
    let id = crate::model::unique_id(&slugify(&title), existing);
    fresh_game(
        id,
        title,
        GameKind::Epic,
        identity.to_string(),
        String::new(),
        String::new(),
        String::new(),
    )
}

pub fn new_steam_game(title: &str, app_id: &str, existing: &HashSet<String>) -> Game {
    let title = {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            app_id.to_string()
        } else {
            trimmed.to_string()
        }
    };
    let id = crate::model::unique_id(&slugify(&title), existing);
    fresh_game(
        id,
        title,
        GameKind::Steam,
        app_id.to_string(),
        String::new(),
        String::new(),
        String::new(),
    )
}

pub fn new_linux_game(
    title: &str,
    path: &Path,
    runtime: &str,
    game_arguments: &str,
    existing: &HashSet<String>,
) -> Game {
    let title = {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("Game")
                .to_string()
        } else {
            trimmed.to_string()
        }
    };
    let id = crate::model::unique_id(&slugify(&title), existing);
    let mut game = fresh_game(
        id,
        title,
        GameKind::Native,
        path.to_string_lossy().into_owned(),
        String::new(),
        String::new(),
        String::new(),
    );
    game.runtime = if runtime.is_empty() {
        "umu-steamrt4".to_string()
    } else {
        runtime.to_string()
    };
    game.game_arguments = game_arguments.trim().to_string();
    game
}

pub fn steam_taken(games: &[Game], app_id: &str) -> bool {
    games
        .iter()
        .any(|game| game.kind == GameKind::Steam && game.path == app_id)
}

pub fn epic_taken(games: &[Game], identity: &str) -> bool {
    games
        .iter()
        .any(|game| game.kind == GameKind::Epic && game.path == identity)
}

pub fn new_client_game(
    id_title: &str,
    title: &str,
    exe: &Path,
    prefix: &Path,
    launch_arguments: &str,
    existing: &HashSet<String>,
) -> Game {
    let title = {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            id_title.to_string()
        } else {
            trimmed.to_string()
        }
    };
    let id = crate::model::unique_id(&slugify(id_title), existing);
    fresh_game(
        id,
        title,
        GameKind::Umu,
        exe.to_string_lossy().into_owned(),
        prefix.to_string_lossy().into_owned(),
        String::new(),
        launch_arguments.to_string(),
    )
}

pub(super) fn fresh_game(
    id: String,
    title: String,
    kind: GameKind,
    path: String,
    prefix: String,
    proton: String,
    launch_arguments: String,
) -> Game {
    let umu = if kind == GameKind::Steam || kind == GameKind::Epic {
        String::new()
    } else {
        umu_game_id(&id)
    };
    Game {
        umu_game_id: umu,
        id,
        title,
        kind,
        path,
        prefix,
        proton,
        launch_arguments,
        game_arguments: String::new(),
        pre_launch: String::new(),
        gamemode: false,
        mangohud: false,
        gamescope: false,
        hidden: false,
        favorite: false,
        categories: Vec::new(),
        cover: String::new(),
        banner: String::new(),
        icon: String::new(),
        logo: String::new(),
        cover_mode: ArtMode::Auto,
        banner_mode: ArtMode::Auto,
        logo_mode: ArtMode::Auto,
        genres: Vec::new(),
        release_year: String::new(),
        screenshots: Vec::new(),
        trailers: Vec::new(),
        trailers_checked: false,
        playtime_seconds: 0,
        last_session_seconds: 0,
        last_played: String::new(),
        runtime: if kind == GameKind::Native {
            "umu-steamrt4".to_string()
        } else {
            String::new()
        },
    }
}
