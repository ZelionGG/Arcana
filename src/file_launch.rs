use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use arcana::import;
use arcana::launch::{plan_game_with, spawn, ToolPaths};
use arcana::model::{AppSettings, GameKind};
use arcana::paths;

pub(crate) struct AdoptedShortcut {
    pub(crate) prefix: PathBuf,
    pub(crate) title: String,
    pub(crate) exe: PathBuf,
}

pub(crate) fn default_game(
    settings: &AppSettings,
    path: &str,
    arguments: &str,
) -> arcana::model::Game {
    let prefix = paths::effective_prefix_root(&settings.default_prefix).join("default");
    arcana::model::Game {
        id: "default".into(),
        title: "Default".into(),
        kind: GameKind::Umu,
        path: path.into(),
        prefix: prefix.to_string_lossy().into_owned(),
        proton: String::new(),
        umu_game_id: "umu-arcana-default".into(),
        launch_arguments: String::new(),
        game_arguments: arguments.into(),
        pre_launch: String::new(),
        gamemode: settings.default_gamemode,
        mangohud: settings.default_mangohud,
        gamescope: settings.default_gamescope,
        hidden: false,
        favorite: false,
        categories: Vec::new(),
        cover: String::new(),
        banner: String::new(),
        icon: String::new(),
        logo: String::new(),
        cover_mode: arcana::model::ArtMode::Auto,
        banner_mode: arcana::model::ArtMode::Auto,
        logo_mode: arcana::model::ArtMode::Auto,
        genres: Vec::new(),
        release_year: String::new(),
        screenshots: Vec::new(),
        trailers: Vec::new(),
        trailers_checked: false,
        playtime_seconds: 0,
        last_session_seconds: 0,
        last_played: String::new(),
        runtime: String::new(),
    }
}

pub(crate) fn launch_windows_file(path: &Path) -> Result<(), String> {
    let _session = arcana::backup::active_session()?;
    let settings = import::load_settings(&paths::settings_path())?;
    let (library_path, _) = crate::open_library()?;
    let name = arcana::proton::proton_name("", &settings.default_proton);
    let cancel = AtomicBool::new(false);
    let prepared = arcana::runtime::prepare(
        &name,
        arcana::runtime::Prepare {
            refresh: settings.umu_auto_update,
            runtimes: true,
            proton: true,
        },
        &cancel,
        crate::report_fetch,
    )
    .map_err(|stop| crate::prepare_error(stop, &name))?;
    let mut tools = crate::discover_tools();
    tools.umu = prepared.umu;
    if let Some(adopted) = run_default_file(&settings, &tools, path, &prepared.proton)? {
        import::update_library(&library_path, |latest| {
            adopt_shortcut(latest, &settings, &adopted)
        })?;
    }
    Ok(())
}

pub(crate) fn run_default_file(
    settings: &AppSettings,
    tools: &ToolPaths,
    path: &Path,
    proton: &Path,
) -> Result<Option<AdoptedShortcut>, String> {
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (exe, args) = if ext == "reg" {
        ("regedit".to_string(), path.to_string_lossy().into_owned())
    } else {
        (path.to_string_lossy().into_owned(), String::new())
    };
    let game = default_game(settings, &exe, &args);
    let _ = std::fs::create_dir_all(&game.prefix);
    let defaults = crate::launch_defaults(settings);
    let plan = plan_game_with(&game, Some(proton), tools, &defaults)?;
    let prefix = PathBuf::from(&game.prefix);
    let before = if settings.auto_create_shortcuts && ext != "reg" {
        arcana::lnk::list_prefix_shortcuts(&prefix)
    } else {
        Vec::new()
    };
    let mut spawned = spawn(&plan)?;
    let _ = spawned.child.wait();
    if settings.auto_create_shortcuts {
        if let Some(found) = arcana::lnk::newest_game_exe(&prefix, &before) {
            return Ok(Some(AdoptedShortcut {
                prefix,
                title: found.name,
                exe: found.target,
            }));
        }
    }
    Ok(None)
}

pub(crate) fn adopt_shortcut(
    library: &mut arcana::model::Library,
    settings: &AppSettings,
    adopted: &AdoptedShortcut,
) -> Result<(), String> {
    let game = make_adopted_game(library, settings, adopted);
    let exe_path = std::env::current_exe().map_err(|error| error.to_string())?;
    let _ = import::write_shortcut(&game, &paths::applications_dir(), &exe_path);
    library.games.push(game);
    Ok(())
}

fn make_adopted_game(
    library: &arcana::model::Library,
    settings: &AppSettings,
    adopted: &AdoptedShortcut,
) -> arcana::model::Game {
    let id = arcana::model::unique_id(&arcana::model::slugify(&adopted.title), &library.ids());
    let mut game = default_game(settings, &adopted.exe.to_string_lossy(), "");
    game.id = id.clone();
    game.title = adopted.title.clone();
    game.prefix = adopted.prefix.to_string_lossy().into_owned();
    game.proton = String::new();
    game.umu_game_id = format!("umu-arcana-{id}");
    game
}

#[cfg(test)]
mod tests {
    use super::{adopt_shortcut, AdoptedShortcut};
    use arcana::import::{self, commit_library};
    use arcana::model::{AppSettings, Library};
    use std::path::PathBuf;

    use crate::test_home::isolated;

    #[test]
    fn concurrent_adoption_keeps_the_other_favorite() {
        if !isolated() {
            return;
        }
        let path = arcana::paths::library_path();
        let mut base = Library::empty();
        let mut existing = import::new_game(
            "Hades",
            std::path::Path::new("/games/hades.exe"),
            std::path::Path::new("/pfx"),
            &base.ids(),
        );
        existing.favorite = false;
        base.games.push(existing);
        import::save_library(&path, &base).unwrap();

        let mut edited = base.clone();
        let adopted = AdoptedShortcut {
            prefix: PathBuf::from("/pfx/default"),
            title: "Installer".into(),
            exe: PathBuf::from("/pfx/default/drive_c/game.exe"),
        };
        adopt_shortcut(&mut edited, &AppSettings::default(), &adopted).unwrap();

        let mut disk = base.clone();
        disk.games[0].favorite = true;
        import::save_library(&path, &disk).unwrap();

        let merged = commit_library(&path, &base, &edited).unwrap();
        assert!(merged.games[0].favorite);
        assert_eq!(merged.games.len(), 2);
        assert_eq!(merged.games[1].id, "installer");
    }
}
