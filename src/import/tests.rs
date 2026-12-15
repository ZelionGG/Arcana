use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::model::{AppSettings, Game, GameKind, Library};
use crate::steam_library::InstalledGame;
use crate::DEFAULT_PROTON;

use super::desktop::{quote_desktop, APP_ICON_PNG, APP_ICON_SVG};
use super::game_factory::fresh_game;
use super::*;

#[test]
fn install_app_launcher_writes_desktop_and_icons() {
    let root = std::env::temp_dir().join(format!(
        "arcana-launcher-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = fs::remove_dir_all(&root);
    let exe = root.join("bin/arcana");
    install_app_launcher(&root, &exe).unwrap();
    let desktop = fs::read_to_string(root.join("applications/arcana.desktop")).unwrap();
    assert!(desktop.contains("Name=Arcana\n"));
    assert!(desktop.contains("Icon=arcana\n"));
    assert!(desktop.contains("StartupWMClass=arcana\n"));
    assert!(desktop.contains(&format!(
        "Exec={} %f\n",
        quote_desktop(&exe.to_string_lossy())
    )));
    assert_eq!(
        fs::read(root.join("icons/hicolor/scalable/apps/arcana.svg")).unwrap(),
        APP_ICON_SVG
    );
    assert_eq!(
        fs::read(root.join("icons/hicolor/256x256/apps/arcana.png")).unwrap(),
        APP_ICON_PNG
    );
    let before = fs::metadata(root.join("applications/arcana.desktop"))
        .unwrap()
        .modified()
        .unwrap();
    install_app_launcher(&root, &exe).unwrap();
    let after = fs::metadata(root.join("applications/arcana.desktop"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(before, after);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn import_keeps_prefixes_and_resolves_default() {
    let root = std::env::temp_dir().join(format!("arcana-import-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let covers = root.join("covers");
    fs::create_dir_all(&covers).unwrap();
    fs::write(covers.join("sample.png"), b"png").unwrap();
    let games = root.join("games.json");
    let cover = covers.join("sample.png");
    let body = format!(
        r#"[
            {{
                "gameid": "sample",
                "title": "Sample",
                "runner": "Default",
                "path": "/games/Sample.exe",
                "prefix": "/home/player/Faugus/sample",
                "launch_arguments": "GAMEID=umu-explicit",
                "game_arguments": "",
                "pre_launch": "echo go",
                "gamemode": true,
                "mangohud": "",
                "hidden": false,
                "category": ["Special"],
                "cover": "{}",
                "playtime": 120,
                "last_played": "2026-01-01T00:00:00"
            }},
            {{
                "gameid": "store",
                "title": "Store",
                "runner": "Steam",
                "path": "12200",
                "prefix": "/home/player/Faugus/store",
                "category": "Launchers",
                "playtime": 5
            }}
        ]"#,
        cover.display()
    );
    fs::write(&games, body).unwrap();
    let artwork = root.join("artwork");
    let library = import_faugus(&games, &artwork).unwrap();
    assert_eq!(library.games.len(), 2);

    let sample = &library.games[0];
    assert_eq!(sample.proton, DEFAULT_PROTON);
    assert_eq!(sample.prefix, "/home/player/Faugus/sample");
    assert_eq!(sample.umu_game_id, "umu-explicit");
    assert!(sample.gamemode);
    assert!(!sample.mangohud);
    assert_eq!(sample.categories, vec!["Special".to_string()]);
    assert!(sample.cover.contains("sample-cover"));
    assert!(
        cover.is_file(),
        "le fichier Faugus d'origine reste en place"
    );
    assert_eq!(sample.pre_launch, "echo go");
    assert_eq!(sample.playtime_seconds, 120);

    let store = &library.games[1];
    assert_eq!(store.kind, GameKind::Steam);
    assert!(store.proton.is_empty());
    assert_eq!(store.categories, vec!["Launchers".to_string()]);

    let faugus_bytes = fs::read(&games).unwrap();
    assert!(!faugus_bytes.is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn existing_library_is_not_imported_again() {
    let root = std::env::temp_dir().join(format!("arcana-keep-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let library_path = root.join("library.json");
    let library = Library {
        version: 1,
        games: vec![new_game(
            "Kept",
            Path::new("/tmp/Kept.exe"),
            &root.join("prefixes"),
            &Default::default(),
        )],
    };
    save_library(&library_path, &library).unwrap();
    let faugus = root.join("games.json");
    fs::write(&faugus, "[]").unwrap();
    let loaded = load_or_import(&library_path, &faugus, &root.join("art")).unwrap();
    assert_eq!(loaded.games[0].title, "Kept");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn settings_default_when_missing_and_roundtrip_cleanly() {
    let root = std::env::temp_dir().join(format!("arcana-settings-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let path = root.join("settings.json");
    assert_eq!(load_settings(&path).unwrap(), AppSettings::default());

    let saved = AppSettings {
        steamgriddb_api_key: "token-123".into(),
        steamgriddb_nsfw: true,
        hidden_pin_fails: 3,
        hidden_pin_window: 1_700_000_000,
        ..AppSettings::default()
    };
    save_settings(&path, &saved).unwrap();
    assert_eq!(load_settings(&path).unwrap(), saved);
    fs::write(&path, r#"{"steamgriddb_api_key":"old"}"#).unwrap();
    let legacy = load_settings(&path).unwrap();
    assert!(legacy.umu_auto_update);
    assert!(legacy.gamepad_navigation);
    assert!(legacy.show_store_badges);
    assert!(legacy.quit_steam_on_close);
    assert!(!legacy.start_fullscreen);
    assert!(!legacy.onboarding_done);
    assert!(legacy.hidden_pin.is_empty());
    assert_eq!(legacy.hidden_pin_fails, 0);
    assert_eq!(legacy.hidden_pin_window, 0);
    assert_eq!(
        legacy.hidden_relock,
        crate::model::HiddenRelock::LeaveHidden
    );
    assert_eq!(legacy.default_proton, crate::DEFAULT_PROTON);
    assert!(!legacy.wayland_driver);
    assert_eq!(legacy.startup_game, crate::model::StartupGame::First);
    assert_eq!(legacy.startup_category, crate::model::StartupCategory::All);
    assert!(legacy.last_selected_id.is_empty());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn settings_reject_unreadable_json() {
    let root = std::env::temp_dir().join(format!("arcana-settings-bad-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let path = root.join("settings.json");
    fs::write(&path, "{").unwrap();
    assert!(load_settings(&path).is_err());
    let _ = fs::remove_dir_all(&root);
}

fn sample(id: &str, prefix: &str) -> Game {
    fresh_game(
        id.into(),
        id.into(),
        GameKind::Umu,
        format!("{id}.exe"),
        prefix.into(),
        "Proton".into(),
        String::new(),
    )
}

#[test]
fn prefix_shared_matches_another_game_and_ignores_itself() {
    let games = [
        sample("a", "/home/user/Games/Arcana/same/"),
        sample("b", "/home/user/Games/Arcana/same"),
        sample("c", "/home/user/Games/Arcana/other"),
    ];
    assert!(prefix_shared(&games, "/home/user/Games/Arcana/same", "a"));
    assert!(!prefix_shared(&games, "/home/user/Games/Arcana/other", "c"));
    assert!(!prefix_shared(&games, "", "a"));
    assert!(!prefix_shared(&games, "   ", "b"));
}

#[test]
fn forget_game_files_drops_artwork_and_the_shortcut() {
    let root = std::env::temp_dir().join(format!("arcana-forget-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let art = root.join("art");
    let apps = root.join("apps");
    fs::create_dir_all(&art).unwrap();
    fs::create_dir_all(&apps).unwrap();
    fs::write(art.join("dota-tile.png"), b"t").unwrap();
    fs::write(art.join("dota-logo.png"), b"l").unwrap();
    fs::write(art.join("dota-background.jpg"), b"b").unwrap();
    fs::write(art.join("dota-background.png"), b"b").unwrap();
    fs::write(art.join("keep-tile.png"), b"k").unwrap();
    let game = sample("dota", "/tmp/unused");
    write_shortcut(&game, &apps, &root.join("arcana")).unwrap();
    let prefix = root.join("Games").join("Arcana").join("dota");
    fs::create_dir_all(&prefix).unwrap();
    fs::write(prefix.join("keep.txt"), b"p").unwrap();

    assert!(forget_game_files("dota", &art, &apps, None));
    assert!(!art.join("dota-tile.png").exists());
    assert!(!art.join("dota-logo.png").exists());
    assert!(!art.join("dota-background.jpg").exists());
    assert!(!art.join("dota-background.png").exists());
    assert!(art.join("keep-tile.png").exists());
    assert!(!apps.join("arcana-dota.desktop").exists());
    assert!(prefix.join("keep.txt").exists());

    assert!(forget_game_files("dota", &art, &apps, Some(&prefix)));
    assert!(!prefix.exists());

    let short = Path::new("/");
    assert!(short.exists());
    assert!(short.components().count() < 3);
    assert!(!forget_game_files("dota", &art, &apps, Some(short)));
    assert!(short.exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn typed_title_wins_and_an_empty_title_uses_the_source_name() {
    let ids = HashSet::new();
    let typed = new_game(
        "  Hades II  ",
        Path::new("/games/setup.exe"),
        Path::new("/pfx"),
        &ids,
    );
    assert_eq!(typed.title, "Hades II");
    assert_eq!(typed.id, "hades-ii");
    let from_file = new_game(" ", Path::new("/games/setup.exe"), Path::new("/pfx"), &ids);
    assert_eq!(from_file.title, "setup");
    assert_eq!(from_file.id, "setup");
    let steam = new_steam_game(" ", "570", &ids);
    assert_eq!(steam.title, "570");
    let named = new_steam_game("Dota 2", "570", &ids);
    assert_eq!(named.title, "Dota 2");
    let linux = new_linux_game(" ", Path::new("/opt/celeste"), "", "", &ids);
    assert_eq!(linux.title, "celeste");
    let linux_args = new_linux_game(
        "Example",
        Path::new("/opt/game-launcher"),
        "disable-runtime",
        " play ",
        &ids,
    );
    assert_eq!(linux_args.game_arguments, "play");
    assert_eq!(linux_args.runtime, "disable-runtime");
    let client = new_client_game(
        "Battle.net",
        "  ",
        Path::new("/bnet.exe"),
        Path::new("/pfx"),
        "",
        &ids,
    );
    assert_eq!(client.title, "Battle.net");
    let client_named = new_client_game(
        "Battle.net",
        "Shop",
        Path::new("/bnet.exe"),
        Path::new("/pfx"),
        "",
        &ids,
    );
    assert_eq!(client_named.title, "Shop");
    assert_eq!(client_named.id, "battlenet");
}

#[test]
fn rewrite_shortcut_updates_an_existing_name_and_skips_a_missing_file() {
    let root = std::env::temp_dir().join(format!("arcana-rename-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let apps = root.join("apps");
    fs::create_dir_all(&apps).unwrap();
    let mut game = sample("dota", "/tmp/unused");
    game.title = "Dota".into();
    let exe = root.join("arcana");
    assert!(!rewrite_shortcut_if_present(&game, &apps, &exe).unwrap());
    assert!(!shortcut_path(&apps, "dota").exists());
    write_shortcut(&game, &apps, &exe).unwrap();
    game.title = "Dota 2".into();
    assert!(rewrite_shortcut_if_present(&game, &apps, &exe).unwrap());
    let path = shortcut_path(&apps, "dota");
    let body = fs::read_to_string(&path).unwrap();
    assert!(body.contains("Name=Dota 2\n"));
    assert!(path.ends_with("arcana-dota.desktop"));
    assert_eq!(
        shortcut_path(Path::new("/apps"), "a b")
            .file_name()
            .and_then(|name| name.to_str()),
        Some("arcana-a-b.desktop")
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn onboarding_steps_adapt_to_faugus_and_steam_availability() {
    assert_eq!(
        onboarding_steps(false, false),
        vec![ONBOARDING_STEP_WELCOME, ONBOARDING_STEP_ENV]
    );
    assert_eq!(
        onboarding_steps(true, false),
        vec![
            ONBOARDING_STEP_WELCOME,
            ONBOARDING_STEP_FAUGUS,
            ONBOARDING_STEP_ENV
        ]
    );
    assert_eq!(
        onboarding_steps(false, true),
        vec![
            ONBOARDING_STEP_WELCOME,
            ONBOARDING_STEP_STEAM,
            ONBOARDING_STEP_ENV
        ]
    );
    assert_eq!(
        onboarding_steps(true, true),
        vec![
            ONBOARDING_STEP_WELCOME,
            ONBOARDING_STEP_FAUGUS,
            ONBOARDING_STEP_STEAM,
            ONBOARDING_STEP_ENV
        ]
    );
}

#[test]
fn onboarding_filters_and_merges_faugus_subset_and_steam_without_duplicates() {
    let root = std::env::temp_dir().join(format!("arcana-onboard-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let faugus_json = root.join("games.json");
    let artwork = root.join("artwork");
    fs::write(
        &faugus_json,
        r#"[
            {"gameid":"cyberpunk","title":"Cyberpunk 2077","runner":"Proton","path":"/games/cp.exe","prefix":"/p/cp"},
            {"gameid":"portal-2","title":"Portal 2","runner":"Steam","path":"620"}
        ]"#,
    )
    .unwrap();

    let entries = peek_faugus_games(&faugus_json);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].id, "cyberpunk");
    assert_eq!(entries[0].steam_app_id, None);
    assert_eq!(entries[1].id, "portal-2");
    assert_eq!(entries[1].steam_app_id.as_deref(), Some("620"));
    assert!(!artwork.exists());

    let installed = vec![
        InstalledGame {
            app_id: "620".into(),
            name: "Portal 2".into(),
        },
        InstalledGame {
            app_id: "553850".into(),
            name: "Helldivers 2".into(),
        },
    ];

    // When only Cyberpunk is selected from Faugus, Portal 2 stays available in Steam.
    let faugus_steam: HashSet<String> = HashSet::new();
    let candidates = filter_steam_candidates(&installed, &[], &faugus_steam);
    assert_eq!(candidates.len(), 2);

    // When Portal 2 is selected from Faugus, only Helldivers 2 remains for Steam.
    let faugus_steam: HashSet<String> = ["620".to_string()].into_iter().collect();
    let candidates = filter_steam_candidates(&installed, &[], &faugus_steam);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].app_id, "553850");

    let selected_ids: HashSet<String> = ["portal-2".to_string()].into_iter().collect();
    let faugus_selected = import_faugus_selected(&faugus_json, &artwork, &selected_ids).unwrap();
    assert_eq!(faugus_selected.len(), 1);
    assert_eq!(faugus_selected[0].id, "portal-2");

    let mut library = Library::empty();
    let added = merge_onboarding_games(&mut library, faugus_selected, &installed);
    assert_eq!(added, 2);
    assert_eq!(library.games.len(), 2);
    assert!(steam_taken(&library.games, "620"));
    assert!(steam_taken(&library.games, "553850"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn cleanup_reports_remaining_art_even_without_prefix_removal() {
    let root = std::env::temp_dir().join(format!("arcana-left-{}", std::process::id()));
    fs::create_dir_all(root.join("amber-logo.png")).unwrap();
    let cleared = forget_game_files("amber", &root, &root, None);
    fs::remove_dir_all(root).unwrap();
    assert!(!cleared);
}

#[test]
fn shared_prefix_includes_aliases() {
    let root = std::env::temp_dir().join(format!("arcana-alias-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let prefix = root.join("real");
    fs::create_dir(&prefix).unwrap();
    let link = root.join("alias");
    std::os::unix::fs::symlink(&prefix, &link).unwrap();
    let mut other = sample("other", "/tmp/unused");
    other.prefix = link.display().to_string();
    let shared = prefix_shared(&[other], prefix.to_str().unwrap(), "amber");
    fs::remove_dir_all(root).unwrap();
    assert!(shared);
}

#[test]
fn conflicting_title_and_unreadable_library_are_never_overwritten() {
    let dir = std::env::temp_dir().join(format!("arcana-conflict-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("library.json");
    let mut base = Library::empty();
    base.games.push(sample("amber", ""));
    let mut draft = base.clone();
    draft.games[0].title = "Draft".into();
    let mut external = base.clone();
    external.games[0].title = "Saved".into();
    save_library(&path, &external).unwrap();
    assert!(commit_library(&path, &base, &draft).is_err());
    assert_eq!(load_library(&path).unwrap(), external);
    fs::write(&path, "{").unwrap();
    assert!(commit_library(&path, &base, &draft).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "{");
    fs::remove_dir_all(dir).unwrap();
}
