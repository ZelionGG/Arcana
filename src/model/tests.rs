use std::collections::HashSet;

use super::*;

#[test]
fn slug_matches_faugus_titles() {
    assert_eq!(slugify("Battle.net"), "battlenet");
    assert_eq!(slugify("The Sims 4"), "the-sims-4");
    assert_eq!(slugify("  "), "game");
}

#[test]
fn unique_id_appends_a_number() {
    let existing = HashSet::from(["battlenet".into()]);
    assert_eq!(unique_id("battlenet", &existing), "battlenet-2");
    assert_eq!(unique_id("fresh", &existing), "fresh");
}

#[test]
fn umu_ids_match_faugus_crc32() {
    assert_eq!(umu_game_id("example-game"), "umu-faugus9f8d4bb1");
    assert_eq!(umu_game_id("battlenet"), "umu-faugus5dd8f7d6");
    assert_eq!(umu_game_id("amazon-games"), "umu-faugus58bb5459");
}

#[test]
fn explicit_gameid_in_arguments_wins() {
    assert_eq!(
        game_id_from_arguments("PROTON_LOG=1 GAMEID=umu-123 other"),
        Some("umu-123".into())
    );
    assert_eq!(game_id_from_arguments("PROTON_ENABLE_WAYLAND=0"), None);
}

#[test]
fn hidden_games_stay_out_of_the_main_row() {
    let games = vec![
        sample("a", false, vec![]),
        sample("b", true, vec!["Special".into()]),
    ];
    let all = visible_games(&games, &LibraryFilter::All, 0);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, "a");
    let hidden = visible_games(&games, &LibraryFilter::Hidden, 0);
    assert_eq!(hidden.len(), 1);
    assert_eq!(hidden[0].id, "b");
}

#[test]
fn favorites_keep_library_order_and_skip_hidden_games() {
    let mut games = vec![
        sample("a", false, vec![]),
        sample("b", true, vec!["Special".into()]),
        sample("c", false, vec!["RPG".into()]),
        sample("d", false, vec![]),
    ];
    games[0].favorite = true;
    games[1].favorite = true;
    games[3].favorite = true;

    let favorites = visible_games(&games, &LibraryFilter::Favorites, 0);
    assert_eq!(
        favorites
            .iter()
            .map(|game| game.id.as_str())
            .collect::<Vec<_>>(),
        vec!["a", "d"]
    );

    let all = visible_games(&games, &LibraryFilter::All, 0);
    assert_eq!(
        all.iter().map(|game| game.id.as_str()).collect::<Vec<_>>(),
        vec!["a", "c", "d"]
    );

    let hidden = visible_games(&games, &LibraryFilter::Hidden, 0);
    assert_eq!(hidden.len(), 1);
    assert_eq!(hidden[0].id, "b");
    assert!(hidden[0].favorite);

    let rpg = visible_games(&games, &LibraryFilter::Category("RPG".into()), 0);
    assert_eq!(rpg.len(), 1);
    assert!(!rpg[0].favorite);
}

#[test]
fn missing_favorite_field_defaults_to_false() {
    let mut game = sample("a", false, vec![]);
    game.favorite = true;
    let mut value = serde_json::to_value(&game).unwrap();
    value.as_object_mut().unwrap().remove("favorite");
    let loaded: Game = serde_json::from_value(value).unwrap();
    assert!(!loaded.favorite);
}

#[test]
fn recently_played_is_the_last_thirty_days_newest_first() {
    let now = 1_700_000_000;
    let mut games = vec![
        sample("older", false, vec![]),
        sample("hidden-new", true, vec![]),
        sample("newest", false, vec![]),
        sample("same", false, vec![]),
        sample("never", false, vec![]),
        sample("edge", false, vec![]),
    ];
    games[0].last_played = (now - 3 * 86_400).to_string();
    games[1].last_played = (now - 60).to_string();
    games[2].last_played = (now - 60).to_string();
    games[3].last_played = (now - 60).to_string();
    games[5].last_played = (now - 30 * 24 * 60 * 60).to_string();

    let recent = visible_games(&games, &LibraryFilter::RecentlyPlayed, now);
    assert_eq!(
        recent
            .iter()
            .map(|game| game.id.as_str())
            .collect::<Vec<_>>(),
        vec!["newest", "same", "older"]
    );
}

#[test]
fn search_folds_case_and_accents_and_skips_hidden_games() {
    let mut games = vec![
        sample("poke", false, vec![]),
        sample("hidden", true, vec![]),
        sample("doom", false, vec![]),
    ];
    games[0].title = "Pokémon".into();
    games[1].title = "Pokémon Snap".into();
    games[2].title = "DOOM".into();

    let found = search_games(&games, "  pokemon  ");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "poke");

    let doom = search_games(&games, "doom");
    assert_eq!(doom.len(), 1);
    assert_eq!(doom[0].id, "doom");
    assert!(search_games(&games, "   ").is_empty());
}

#[test]
fn last_played_formats_unix_and_iso_timestamps() {
    let now = 1_767_279_600; // 2026-01-01T15:00:00Z
    assert_eq!(format_last_played("", now, "fr"), "—");
    assert_eq!(format_last_played("False", now, "en"), "—");
    assert_eq!(
        format_last_played(&(now - 10).to_string(), now, "fr"),
        "À l'instant"
    );
    assert_eq!(
        format_last_played(&(now - 15 * 3600).to_string(), now, "en"),
        "15h ago"
    );
    assert_eq!(
        format_last_played(&(now - 15 * 3600).to_string(), now, "fr"),
        "Il y a 15 h"
    );
    assert_eq!(
        format_last_played("2026-01-01T00:00:00", now, "en"),
        "15h ago"
    );
    assert_eq!(
        format_last_played(&(now - 3 * 86_400).to_string(), now, "fr"),
        "Il y a 3 j"
    );
}

#[test]
fn monogram_builds_clean_one_to_three_char_abbreviations() {
    assert_eq!(game_monogram("Doom"), "D");
    assert_eq!(game_monogram("Bully"), "B");
    assert_eq!(game_monogram("EA"), "EA");
    assert_eq!(game_monogram("Battle.net"), "BN");
    assert_eq!(game_monogram("StarCraft"), "SC");
    assert_eq!(game_monogram("Elden Ring"), "ER");
    assert_eq!(game_monogram("Assassin's Creed"), "AC");
    assert_eq!(game_monogram("Baldur's Gate 3"), "BG3");
    assert_eq!(game_monogram("Dark Souls III"), "DS3");
    assert_eq!(game_monogram("Final Fantasy VII"), "FF7");
    assert_eq!(game_monogram("Counter-Strike 2"), "CS2");
    assert_eq!(game_monogram("The Witcher 3: Wild Hunt"), "W3");
    assert_eq!(game_monogram("Bully: Scholarship Edition"), "B");
    assert_eq!(game_monogram("Grand Theft Auto V"), "GTA");
    assert_eq!(game_monogram("   "), "?");
}

fn startup_settings(game: StartupGame, category: StartupCategory, id: &str) -> AppSettings {
    AppSettings {
        startup_game: game,
        startup_category: category,
        last_selected_id: id.into(),
        ..AppSettings::default()
    }
}

#[test]
fn missing_startup_fields_keep_the_first_tile_of_all() {
    let loaded: AppSettings = serde_json::from_str("{}").unwrap();
    assert_eq!(loaded.startup_game, StartupGame::First);
    assert_eq!(loaded.startup_category, StartupCategory::All);
    assert!(loaded.last_selected_id.is_empty());
    let saved = serde_json::to_value(StartupCategory::Category("RPG".into())).unwrap();
    assert_eq!(saved, serde_json::json!({"category": "RPG"}));
}

#[test]
fn startup_opens_on_the_chosen_hero_inside_the_category() {
    let now = 1_700_000_000;
    let mut games = vec![
        sample("first", false, vec![]),
        sample("tie-a", false, vec!["RPG".into()]),
        sample("tie-b", false, vec!["RPG".into()]),
        sample("old", false, vec![]),
        sample("hidden-new", true, vec![]),
        sample("never", false, vec![]),
    ];
    games[1].favorite = true;
    games[1].last_played = (now - 60).to_string();
    games[2].last_played = (now - 60).to_string();
    games[3].last_played = (now - 40 * 24 * 60 * 60).to_string();
    games[4].favorite = true;
    games[4].last_played = (now - 10).to_string();

    let first = startup_settings(StartupGame::First, StartupCategory::All, "");
    assert_eq!(startup_focus(&games, &first, now), (LibraryFilter::All, 0));

    let played = startup_settings(StartupGame::LastPlayed, StartupCategory::All, "");
    assert_eq!(
        startup_focus(&games, &played, now),
        (LibraryFilter::All, 1),
        "the earlier tie wins, and a hidden newer game stays out"
    );

    let old_only = {
        let mut quiet = games.clone();
        quiet[1].last_played.clear();
        quiet[2].last_played.clear();
        quiet
    };
    assert_eq!(
        startup_focus(&old_only, &played, now),
        (LibraryFilter::All, 3),
        "last played ignores the 30 day window"
    );

    let selected = startup_settings(StartupGame::LastSelected, StartupCategory::All, "never");
    assert_eq!(
        startup_focus(&games, &selected, now),
        (LibraryFilter::All, 4)
    );
    let missing = startup_settings(StartupGame::LastSelected, StartupCategory::All, "gone");
    assert_eq!(
        startup_focus(&games, &missing, now),
        (LibraryFilter::All, 0)
    );

    let favorite = startup_settings(StartupGame::LastPlayed, StartupCategory::Favorites, "");
    assert_eq!(
        startup_focus(&games, &favorite, now),
        (LibraryFilter::Favorites, 0)
    );
    let outside = startup_settings(StartupGame::LastSelected, StartupCategory::Favorites, "old");
    assert_eq!(
        startup_focus(&games, &outside, now),
        (LibraryFilter::Favorites, 0)
    );

    let recent = startup_settings(StartupGame::First, StartupCategory::RecentlyPlayed, "");
    assert_eq!(
        startup_focus(&games, &recent, now),
        (LibraryFilter::RecentlyPlayed, 0)
    );
    assert_eq!(
        row_games(
            &games,
            &LibraryFilter::RecentlyPlayed,
            "",
            now,
            GameSort::Library
        )[0]
        .id,
        "tie-a"
    );

    let rpg = startup_settings(
        StartupGame::LastSelected,
        StartupCategory::Category("RPG".into()),
        "tie-b",
    );
    assert_eq!(
        startup_focus(&games, &rpg, now),
        (LibraryFilter::Category("RPG".into()), 1)
    );

    let empty = startup_settings(
        StartupGame::LastSelected,
        StartupCategory::Category("Missing".into()),
        "old",
    );
    let no_favorites = vec![sample("only", false, vec![])];
    assert_eq!(
        startup_focus(
            &no_favorites,
            &startup_settings(StartupGame::LastPlayed, StartupCategory::Favorites, "only"),
            now,
        ),
        (LibraryFilter::Favorites, 0)
    );
    assert_eq!(
        startup_focus(&games, &empty, now),
        (LibraryFilter::All, 3),
        "a deleted category falls back to All, then the hero rule"
    );

    let names = category_names(&games);
    assert_eq!(
        filter_chip_index(&LibraryFilter::Category("RPG".into()), &names),
        5
    );
    assert_eq!(
        StartupCategory::Category("RPG".into()).as_combo_index(&names),
        4
    );
    assert_eq!(
        StartupCategory::from_combo_index(4, &names),
        StartupCategory::Category("RPG".into())
    );
    assert_eq!(
        StartupCategory::Category("Gone".into()).as_combo_index(&names),
        0
    );
}

fn sample(id: &str, hidden: bool, categories: Vec<String>) -> Game {
    Game {
        id: id.into(),
        title: id.into(),
        kind: GameKind::Umu,
        path: format!("/tmp/{id}.exe"),
        prefix: format!("/tmp/{id}"),
        proton: "Proton-CachyOS Latest".into(),
        umu_game_id: "umu-faugus00000000".into(),
        launch_arguments: String::new(),
        game_arguments: String::new(),
        pre_launch: String::new(),
        gamemode: false,
        mangohud: false,
        gamescope: false,
        hidden,
        favorite: false,
        categories,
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
        runtime: String::new(),
    }
}

#[test]
fn shot_row_puts_trailers_first_and_keeps_four() {
    let dir = std::env::temp_dir().join(format!("arcana-shot-row-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let poster = dir.join("poster.jpg");
    std::fs::write(&poster, b"poster").unwrap();
    let mut game = sample("id", false, Vec::new());
    game.trailers = vec![Trailer {
        poster: poster.to_string_lossy().into_owned(),
        url: "https://cdn.akamai.steamstatic.com/steam/apps/1/movie_max.mp4".into(),
    }];
    game.screenshots = vec!["a".into(), "b".into(), "c".into(), "d".into()];
    let row = shot_row(&game);
    assert_eq!(row.len(), 4);
    assert!(row[0].1);
    assert_eq!(row[0].0, poster.to_string_lossy());
    assert!(!row[1].1);
    assert_eq!(row[3].0, "c");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sort_visible_results_without_changing_library_or_recent_order() {
    let mut games = vec![
        sample("Zoo", false, vec![]),
        sample("Écho", false, vec![]),
        sample("Moon", false, vec![]),
    ];
    games[0].last_played = "101".into();
    games[1].last_played = "100".into();
    games[1].release_year = "1999".into();
    games[2].release_year = "2024".into();
    games[2].playtime_seconds = 20;
    let ids = |filter, query, sort| {
        row_games(&games, &filter, query, 110, sort)
            .into_iter()
            .map(|g| g.id.as_str())
            .collect::<Vec<_>>()
    };
    use GameSort::*;
    use LibraryFilter::{All, RecentlyPlayed};
    assert_eq!(ids(All, "", Title), ["Écho", "Moon", "Zoo"]);
    assert_eq!(ids(All, "", Year), ["Moon", "Écho", "Zoo"]);
    assert_eq!(ids(All, "", Playtime), ["Moon", "Zoo", "Écho"]);
    assert_eq!(ids(All, "", LastPlayed), ["Zoo", "Écho", "Moon"]);
    assert_eq!(ids(RecentlyPlayed, "", Title), ["Zoo", "Écho"]);
    assert_eq!(ids(RecentlyPlayed, "o", Title), ["Écho", "Moon", "Zoo"]);
    assert_eq!(ids(All, "", GameSort::Library), ["Zoo", "Écho", "Moon"]);
    let settings = AppSettings {
        game_sort: Title,
        startup_game: StartupGame::LastSelected,
        last_selected_id: "Zoo".into(),
        ..Default::default()
    };
    assert_eq!(startup_focus(&games, &settings, 110).1, 2);
}

#[test]
fn filter_visibility_defaults_to_all_and_preserves_the_startup_choice() {
    let mut settings: AppSettings = serde_json::from_str("{}").unwrap();
    for index in 0..FIXED_FILTER_COUNT {
        assert!(settings
            .filter_visibility
            .shows(&filter_from_chip_index(index, &[])));
    }
    settings.startup_category = StartupCategory::Favorites;
    settings.filter_visibility.favorites = false;
    assert_eq!(startup_focus(&[], &settings, 0).0, LibraryFilter::All);
    settings.filter_visibility.favorites = true;
    assert_eq!(startup_focus(&[], &settings, 0).0, LibraryFilter::Favorites);
}

#[test]
fn hiding_the_legacy_chip_never_reveals_games_on_upgrade() {
    let settings: AppSettings =
        serde_json::from_str(r#"{"filter_visibility":{"hidden":false}}"#).unwrap();
    assert!(settings.filter_visibility.hidden_enabled);
    let games = [sample("secret", true, vec![])];
    assert!(settings
        .library_row(&games, &LibraryFilter::All, "", 0)
        .is_empty());
}
