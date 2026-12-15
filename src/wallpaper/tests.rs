use std::fs;
use std::io::Cursor;

use crate::model::{ArtMode, Game, GameKind, Library};

use super::pixels::tile_dimensions;
use super::ready::{banner_dimensions, banner_is_ready};
use super::shape::art_is_usable;
use super::sources::{
    collect_xbox, collect_xbox_tiles, extract_sgdb_asset_urls, extract_sgdb_game_id,
    extract_sgdb_heroes, extract_steam_meta, extract_steamcmd_clienticon,
    extract_steamcmd_logo_rels, find_product, sgdb_nsfw_param,
};
use super::*;

#[test]
fn portrait_cover_is_not_a_wallpaper() {
    assert!(!is_wallpaper(460, 690));
    assert!(!is_wallpaper(460, 215));
    assert!(is_wallpaper(1438, 810));
    assert!(is_wallpaper(1920, 1080));
    assert!(is_wallpaper(3840, 2160));
    assert!(!is_wallpaper(3840, 1240));
    assert!(art_is_usable(3840, 1240, true));
    assert!(!art_is_usable(3840, 1240, false));
}

#[test]
fn title_match_ignores_case_and_punctuation() {
    assert!(titles_match("AION 2", "AION 2"));
    assert!(titles_match("The Sims 4", "the sims 4"));
    assert!(!titles_match("Battle.net", "Hearthstone"));
}

#[test]
fn xbox_hero_comes_before_a_screenshot() {
    let value = serde_json::json!({
        "Images": [
            {"ImagePurpose": "Screenshot", "Uri": "https://example.test/shot.jpg", "Width": 1920, "Height": 2160},
            {"ImagePurpose": "Screenshot", "Uri": "https://example.test/wide.jpg", "Width": 1920, "Height": 1080},
            {"ImagePurpose": "SuperHeroArt", "Uri": "//example.test/hero.jpg", "Width": 3840, "Height": 2160},
            {"ImagePurpose": "Poster", "Uri": "https://example.test/poster.jpg", "Width": 1440, "Height": 2160}
        ]
    });
    let mut heroes = Vec::new();
    let mut shots = Vec::new();
    collect_xbox(&value, &mut heroes, &mut shots);
    heroes.extend(shots);
    heroes.sort_by_key(|candidate| candidate.rank);
    assert_eq!(heroes.len(), 2);
    assert_eq!(heroes[0].url, "https://example.test/hero.jpg");
    assert_eq!(heroes[1].rank, 2);
}

#[test]
fn xbox_search_keeps_the_exact_title() {
    let value = serde_json::json!([
        {"Title": "Hades II", "ProductId": "wrong"},
        {"Payload": {"SearchResults": [{"Title": "Hades", "ProductId": "right"}]}}
    ]);
    let mut found = None;
    find_product(&value, "Hades", &mut found);
    assert_eq!(found.as_deref(), Some("right"));
}

#[test]
fn saved_page_background_is_fetched_again() {
    let dir = std::env::temp_dir().join(format!("arcana-art-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let bytes = png_header_with_color(1920, 1080, 6);
    let old = dir.join("game-wallpaper.png");
    let fresh = dir.join("game-background.png");
    fs::write(&old, &bytes).unwrap();
    fs::write(&fresh, &bytes).unwrap();
    assert!(!banner_is_ready(&old.to_string_lossy()));
    assert!(banner_is_ready(&fresh.to_string_lossy()));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn png_alpha_accepts_rgba_and_rejects_opaque_or_jpeg() {
    let rgba = png_header_with_color(640, 240, 6);
    let rgb = png_header_with_color(640, 240, 2);
    let tiny = png_header_with_color(32, 32, 6);
    let jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
    assert!(png_has_alpha(&rgba));
    assert!(!png_has_alpha(&rgb));
    assert!(!png_has_alpha(&tiny));
    assert!(!png_has_alpha(&jpeg));
}

#[test]
fn steam_and_steamcmd_metadata_extract_cleanly() {
    let app = serde_json::json!({
        "genres": [
            {"description": "Action"},
            {"description": "Aventure"},
            {"description": "RPG"}
        ],
        "release_date": {"date": "17 sept. 2020"}
    });
    let (genres, year) = extract_steam_meta(&app);
    assert_eq!(genres, vec!["Action", "Aventure", "RPG"]);
    assert_eq!(year, "2020");

    let cmd = serde_json::json!({
        "data": {
            "3393110": {
                "common": {
                    "library_assets_full": {
                        "library_logo": {
                            "image": {"english": "hash/logo.png"},
                            "image2x": {"english": "hash/logo_2x.png"}
                        }
                    }
                }
            }
        }
    });
    assert_eq!(
        extract_steamcmd_logo_rels(&cmd, "3393110", "fr"),
        vec!["hash/logo_2x.png", "hash/logo.png"]
    );
}

#[test]
fn png_size_reads_the_header() {
    assert_eq!(
        image_size(&png_header_with_color(1920, 1080, 6)),
        Some((1920, 1080))
    );
}

#[test]
fn screenshot_inlay_keeps_top_sharp_and_dissolves_bottom() {
    let (w, h) = (160u32, 90u32);
    let mut raw = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let v = if ((x / 2) + (y / 2)) % 2 == 0 {
                240u8
            } else {
                20u8
            };
            let i = ((y * w + x) * 4) as usize;
            raw[i..i + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    let (out, ow, oh) = inlay_screenshot_rgba(&raw, w, h).expect("inlay");
    assert_eq!((ow, oh), (160, 90));

    // Top-center stays opaque and sharp
    let top_mid = ((10 * ow + ow / 2) * 4) as usize;
    let top_next = ((10 * ow + ow / 2 + 2) * 4) as usize;
    assert_eq!(out[top_mid + 3], 255);
    let top_contrast = (out[top_mid] as i32 - out[top_next] as i32).abs();
    assert!(top_contrast > 180);

    // Lower-quarter checkerboard is strongly smoothed by progressive blur
    let low_y = oh * 3 / 4;
    let low_mid = ((low_y * ow + ow / 2) * 4) as usize;
    let low_next = ((low_y * ow + ow / 2 + 2) * 4) as usize;
    let low_contrast = (out[low_mid] as i32 - out[low_next] as i32).abs();
    assert!(low_contrast < 40);
    assert!(out[low_mid + 3] > 0 && out[low_mid + 3] < 120);

    // Bottom row dissolves completely to transparent (zero hard seam)
    for x in 0..ow {
        let bot = (((oh - 1) * ow + x) * 4) as usize;
        assert_eq!(out[bot + 3], 0);
    }
}

#[test]
fn hero_capping_logo_trimming_and_cover_thumb_work() {
    let big = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        3840,
        2160,
        image::Rgb([40, 80, 120]),
    ));
    let hero = cap_hero_rgb(big, 1920, 1080);
    assert_eq!((hero.width, hero.height, hero.rgba), (1920, 1080, false));
    assert_eq!(hero.bytes.len(), 1920 * 1080 * 3);

    let mut logo = vec![0u8; 40 * 20 * 4];
    for y in 4..14 {
        for x in 10..30 {
            let idx = (y * 40 + x) * 4;
            logo[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }
    let trimmed = trim_logo_rgba(&logo, 40, 20).expect("trimmed logo");
    assert_eq!(
        (trimmed.width, trimmed.height, trimmed.rgba),
        (20, 10, true)
    );

    let portrait = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        460,
        690,
        image::Rgb([180, 90, 30]),
    ));
    let cover = square_cover_thumb(portrait, 256);
    assert_eq!((cover.width, cover.height, cover.rgba), (256, 256, false));
}

#[test]
fn ico_decoder_prefers_256px_zero_bpp_png_over_32px_32bpp_layer() {
    let small = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        32,
        32,
        image::Rgba([200, 10, 10, 255]),
    ));
    let large = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        256,
        256,
        image::Rgba([10, 190, 80, 255]),
    ));
    let mut small_png = Vec::new();
    small
        .write_to(&mut Cursor::new(&mut small_png), image::ImageFormat::Png)
        .unwrap();
    let mut large_png = Vec::new();
    large
        .write_to(&mut Cursor::new(&mut large_png), image::ImageFormat::Png)
        .unwrap();

    let off0 = (6 + 2 * 16) as u32;
    let off1 = off0 + small_png.len() as u32;
    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0, 2, 0]);
    // Entry 0: 32x32 with explicit 32 bpp
    ico.extend_from_slice(&[32, 32, 0, 0]);
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&32u16.to_le_bytes());
    ico.extend_from_slice(&(small_png.len() as u32).to_le_bytes());
    ico.extend_from_slice(&off0.to_le_bytes());
    // Entry 1: 256x256 (0, 0) with 0 bpp ("unspecified", common in Windows PNG-in-ICO)
    ico.extend_from_slice(&[0, 0, 0, 0]);
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&(large_png.len() as u32).to_le_bytes());
    ico.extend_from_slice(&off1.to_le_bytes());
    ico.extend_from_slice(&small_png);
    ico.extend_from_slice(&large_png);

    assert_eq!(tile_dimensions(&ico), Some((256, 256)));
    let decoded = decode_best_icon_bytes(&ico).expect("256x256 ico");
    assert_eq!((decoded.width(), decoded.height()), (256, 256));
    let px = decoded.to_rgba8();
    assert_eq!(px.get_pixel(128, 128).0, [10, 190, 80, 255]);
}

#[test]
fn square_tile_gate_and_adaptive_cutout_padding_behave_cleanly() {
    assert!(is_square_tile(256, 256));
    assert!(is_square_tile(128, 128));
    assert!(is_square_tile(512, 512));
    assert!(!is_square_tile(48, 48));
    assert!(!is_square_tile(32, 32));
    assert!(!is_square_tile(460, 690));

    // 1. Cutout circular icon touching 0..256 edges gets centered inside ~204x204 (~26px padding)
    let mut circle = image::RgbaImage::new(256, 256);
    for y in 0..256 {
        for x in 0..256 {
            let dx = x as f32 - 127.5;
            let dy = y as f32 - 127.5;
            if dx * dx + dy * dy <= 126.0 * 126.0 {
                circle.put_pixel(x, y, image::Rgba([230, 180, 60, 255]));
            }
        }
    }
    let padded = square_cover_thumb(image::DynamicImage::ImageRgba8(circle), 256);
    assert_eq!((padded.width, padded.height, padded.rgba), (256, 256, true));
    // Top-center at y=10 (within 26px margin) is now transparent breathing room:
    assert_eq!(padded.bytes[(10 * 256 + 128) * 4 + 3], 0);
    // Center is opaque:
    assert_eq!(padded.bytes[(128 * 256 + 128) * 4 + 3], 255);
    // Inner edge around y=30 (just inside 26px margin) is opaque:
    assert_eq!(padded.bytes[(30 * 256 + 128) * 4 + 3], 255);

    // 2. Full-bleed opaque RGBA square stays 100% edge-to-edge (0px margin) and packs into RGB8
    let opaque_rgba = image::RgbaImage::from_pixel(256, 256, image::Rgba([40, 90, 200, 255]));
    let bleed = square_cover_thumb(image::DynamicImage::ImageRgba8(opaque_rgba), 256);
    assert_eq!((bleed.width, bleed.height, bleed.rgba), (256, 256, false));
    assert_eq!(&bleed.bytes[0..3], &[40, 90, 200]);
}

#[test]
fn xbox_boxart_and_steamgriddb_extractors_filter_square_assets() {
    let xbox = serde_json::json!({
        "Images": [
            {"ImagePurpose": "Poster", "Uri": "//example.test/poster.png", "Width": 720, "Height": 1080},
            {"ImagePurpose": "FeaturePromotionalSquareArt", "Uri": "//example.test/promo.png", "Width": 1080, "Height": 1080},
            {"ImagePurpose": "BoxArt", "Uri": "https://example.test/box.png", "Width": 1080, "Height": 1080},
            {"ImagePurpose": "BoxArt", "Uri": "https://example.test/tiny.png", "Width": 64, "Height": 64}
        ]
    });
    let mut tiles = Vec::new();
    collect_xbox_tiles(&xbox, &mut tiles);
    tiles.sort_by_key(|c| c.rank);
    assert_eq!(tiles.len(), 2);
    assert_eq!(tiles[0].url, "https://example.test/box.png");
    assert_eq!(tiles[1].url, "https://example.test/promo.png");

    let cmd = serde_json::json!({
        "data": {"553850": {"common": {"clienticon": "8bb33f9fa1b3fb001122"}}}
    });
    assert_eq!(
        extract_steamcmd_clienticon(&cmd, "553850").as_deref(),
        Some("8bb33f9fa1b3fb001122")
    );

    assert_eq!(sgdb_nsfw_param(false), "false");
    assert_eq!(sgdb_nsfw_param(true), "any");

    let sgdb_search = serde_json::json!({
        "data": [
            {"id": 99, "name": "Other Edition"},
            {"id": 42, "name": "Subnautica 2"}
        ]
    });
    assert_eq!(
        extract_sgdb_game_id(&sgdb_search, "Subnautica 2").as_deref(),
        Some("42")
    );

    let sgdb_icons = serde_json::json!({
        "data": [
            {"url": "https://sgdb.test/tiny.png", "width": 32, "height": 32},
            {"url": "https://sgdb.test/wide.png", "width": 920, "height": 430},
            {"url": "https://sgdb.test/ico_untyped.ico", "width": 0, "height": 0},
            {"url": "https://sgdb.test/crisp.png", "width": 256, "height": 256}
        ]
    });
    assert_eq!(
        extract_sgdb_asset_urls(&sgdb_icons, 4),
        vec![
            "https://sgdb.test/ico_untyped.ico".to_string(),
            "https://sgdb.test/crisp.png".to_string()
        ]
    );
}

#[test]
fn candidate_thumbs_stay_strictly_within_ram_caps_and_art_modes_gate_jobs() {
    let root = std::env::temp_dir().join(format!("arcana-cand-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();

    let tile_path = root.join("src-tile.png");
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        512,
        512,
        image::Rgba([40, 110, 220, 255]),
    ))
    .save(&tile_path)
    .unwrap();
    let banner_path = root.join("src-banner.png");
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        3840,
        2160,
        image::Rgb([30, 60, 90]),
    ))
    .save(&banner_path)
    .unwrap();
    let mut logo_img = image::RgbaImage::new(1000, 400);
    for y in 100..300 {
        for x in 100..900 {
            logo_img.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
        }
    }
    let logo_path = root.join("src-logo.png");
    image::DynamicImage::ImageRgba8(logo_img)
        .save(&logo_path)
        .unwrap();

    let tc = candidate_from_local_file(ArtSlot::Tile, &tile_path, ArtSource::Local).unwrap();
    let bc = candidate_from_local_file(ArtSlot::Banner, &banner_path, ArtSource::Local).unwrap();
    let lc = candidate_from_local_file(ArtSlot::Logo, &logo_path, ArtSource::Local).unwrap();

    let t_thumb = load_candidate_thumb(&tc).unwrap();
    assert_eq!((t_thumb.width, t_thumb.height), (96, 96));
    assert!(t_thumb.bytes.len() <= 96 * 96 * 4);

    let b_thumb = load_candidate_thumb(&bc).unwrap();
    assert_eq!(
        (b_thumb.width, b_thumb.height, b_thumb.rgba),
        (240, 135, false)
    );
    assert_eq!(b_thumb.bytes.len(), 240 * 135 * 3);

    let l_thumb = load_candidate_thumb(&lc).unwrap();
    assert!(l_thumb.width <= 220 && l_thumb.height <= 88 && l_thumb.rgba);

    // Verify ArtMode::None and ArtMode::Custom block automatic re-fetching in `jobs()`
    let lib = Library {
        version: 1,
        games: vec![Game {
            id: "locked-art".into(),
            title: "Locked Art".into(),
            kind: GameKind::Umu,
            path: "/bin/true".into(),
            prefix: String::new(),
            proton: String::new(),
            umu_game_id: String::new(),
            launch_arguments: String::new(),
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
            cover_mode: ArtMode::Custom,
            banner_mode: ArtMode::None,
            logo_mode: ArtMode::None,
            genres: vec!["Action".into()],
            release_year: "2024".into(),
            screenshots: vec![tile_path.to_string_lossy().into_owned()],
            trailers: Vec::new(),
            trailers_checked: false,
            playtime_seconds: 0,
            last_session_seconds: 0,
            last_played: String::new(),
            runtime: String::new(),
        }],
    };
    let pending = jobs(&lib);
    assert_eq!(pending.len(), 1); // only screenshots thumb missing
    assert!(!pending[0].need_tile);
    assert!(!pending[0].need_banner);
    assert!(!pending[0].need_logo);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn high_res_heroes_keep_native_pixels_upscale_1x_stage_and_upgrade_auto_banners() {
    let root = std::env::temp_dir().join(format!("arcana-hdhero-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();

    // 1. 3840x1240 (2x Steam/SGDB hero) stays native 3840x1240 on stage AND lossless on disk
    let hero_2x_path = root.join("hero_2x.png");
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        3840,
        1240,
        image::Rgb([24, 68, 120]),
    ))
    .save(&hero_2x_path)
    .unwrap();
    let stage_2x = load_hero_rgb(&hero_2x_path.to_string_lossy()).expect("2x hero");
    assert_eq!(
        (stage_2x.width, stage_2x.height, stage_2x.rgba),
        (3840, 1240, false)
    );

    let cand_2x =
        candidate_from_local_file(ArtSlot::Banner, &hero_2x_path, ArtSource::Local).unwrap();
    let prep_2x = prepare_candidate_art(&cand_2x).expect("prepared 2x");
    let saved_2x = save_prepared_art("helldivers-2", &prep_2x, &root).expect("saved 2x");
    assert!(saved_2x
        .to_string_lossy()
        .ends_with("helldivers-2-background.png"));
    assert_eq!(
        banner_dimensions(&saved_2x.to_string_lossy()),
        Some((3840, 1240))
    );

    // 2. 1920x620 (1x hero) keeps 1920x620 on disk when saved, while bicubic stage buffer reaches 3840x1240
    let hero_1x_path = root.join("hero_1x.png");
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        1920,
        620,
        image::Rgb([90, 40, 20]),
    ))
    .save(&hero_1x_path)
    .unwrap();
    let cand_1x =
        candidate_from_local_file(ArtSlot::Banner, &hero_1x_path, ArtSource::Local).unwrap();
    let prep_1x = prepare_candidate_art(&cand_1x).expect("prepared 1x");
    let saved_1x = save_prepared_art("bully", &prep_1x, &root).expect("saved 1x");
    assert_eq!(
        banner_dimensions(&saved_1x.to_string_lossy()),
        Some((1920, 620))
    );
    let stage_1x = load_hero_rgb(&saved_1x.to_string_lossy()).expect("1x stage");
    assert_eq!((stage_1x.width, stage_1x.height), (3840, 1240));

    // 3. Oversized > 4K (5120x2880) caps cleanly at 3840x2160
    let huge = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        5120,
        2880,
        image::Rgb([12, 34, 56]),
    ));
    let capped = prepare_stage_hero_rgb(huge);
    assert_eq!((capped.width, capped.height), (3840, 2160));

    // 4. SteamGridDB hero extractor puts 3840x1240 / >=1000p heroes ahead of 1920x620 while preserving order
    let sgdb_resp = serde_json::json!({
        "data": [
            {"url": "https://sgdb.test/h1_1x.png", "width": 1920, "height": 620},
            {"url": "https://sgdb.test/h2_2x.png", "width": 3840, "height": 1240},
            {"url": "https://sgdb.test/h3_1x.png", "width": 1920, "height": 620},
            {"url": "https://sgdb.test/h4_2x.png", "width": 3840, "height": 1240}
        ]
    });
    let ordered: Vec<String> = extract_sgdb_heroes(&sgdb_resp, 4)
        .into_iter()
        .map(|(_, full, _, _)| full)
        .collect();
    assert_eq!(
        ordered,
        vec![
            "https://sgdb.test/h2_2x.png",
            "https://sgdb.test/h4_2x.png",
            "https://sgdb.test/h1_1x.png",
            "https://sgdb.test/h3_1x.png",
        ]
    );

    // 5. Auto 1920x620 banner requests a >=1000px upgrade, upgrades when 2x arrives, and Custom stays untouched
    let shot_full = root.join("shot-0.png");
    let shot_thumb = shot_thumb_path(&shot_full);
    let dummy_png = png_header_with_color(256, 256, 6);
    fs::write(&shot_full, &dummy_png).unwrap();
    fs::write(&shot_thumb, &dummy_png).unwrap();

    let mut lib = Library {
        version: 1,
        games: vec![
            Game {
                id: "auto-1x".into(),
                title: "No Man's Sky".into(),
                kind: GameKind::Steam,
                path: "275850".into(),
                prefix: String::new(),
                proton: String::new(),
                umu_game_id: String::new(),
                launch_arguments: String::new(),
                game_arguments: String::new(),
                pre_launch: String::new(),
                gamemode: false,
                mangohud: false,
                gamescope: false,
                hidden: false,
                favorite: false,
                categories: Vec::new(),
                cover: shot_full.to_string_lossy().into_owned(),
                banner: saved_1x.to_string_lossy().into_owned(),
                icon: shot_full.to_string_lossy().into_owned(),
                logo: shot_full.to_string_lossy().into_owned(),
                cover_mode: ArtMode::Auto,
                banner_mode: ArtMode::Auto,
                logo_mode: ArtMode::Auto,
                genres: vec!["Exploration".into()],
                release_year: "2016".into(),
                screenshots: vec![shot_full.to_string_lossy().into_owned()],
                trailers: Vec::new(),
                trailers_checked: true,
                playtime_seconds: 0,
                last_session_seconds: 0,
                last_played: String::new(),
                runtime: String::new(),
            },
            Game {
                id: "custom-1x".into(),
                title: "Subnautica 2".into(),
                kind: GameKind::Umu,
                path: "/bin/true".into(),
                prefix: String::new(),
                proton: String::new(),
                umu_game_id: String::new(),
                launch_arguments: String::new(),
                game_arguments: String::new(),
                pre_launch: String::new(),
                gamemode: false,
                mangohud: false,
                gamescope: false,
                hidden: false,
                favorite: false,
                categories: Vec::new(),
                cover: shot_full.to_string_lossy().into_owned(),
                banner: saved_1x.to_string_lossy().into_owned(),
                icon: shot_full.to_string_lossy().into_owned(),
                logo: shot_full.to_string_lossy().into_owned(),
                cover_mode: ArtMode::Auto,
                banner_mode: ArtMode::Custom,
                logo_mode: ArtMode::Auto,
                genres: vec!["Survie".into()],
                release_year: "2026".into(),
                screenshots: vec![shot_full.to_string_lossy().into_owned()],
                trailers: Vec::new(),
                trailers_checked: true,
                playtime_seconds: 0,
                last_session_seconds: 0,
                last_played: String::new(),
                runtime: String::new(),
            },
        ],
    };
    let pending = jobs(&lib);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, "auto-1x");
    assert!(pending[0].need_banner);
    assert_eq!(pending[0].min_banner_height, CRISP_HERO_HEIGHT);

    let changed = remember_metadata(
        &mut lib,
        "auto-1x",
        FetchedMetadata {
            banner: Some(saved_2x.clone()),
            ..Default::default()
        },
    );
    assert!(changed);
    assert_eq!(lib.games[0].banner, saved_2x.to_string_lossy().as_ref());
    assert!(jobs(&lib).is_empty());

    let _ = fs::remove_dir_all(&root);
}

fn png_header_with_color(width: u32, height: u32, color_type: u8) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, color_type, 0, 0, 0]);
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes
}

#[test]
fn icon_accent_extracts_vibrant_hue_and_rejects_monochrome() {
    // 1. Monochrome white/black/grey icon -> None (fallback #efe9de)
    let mut mono = Vec::with_capacity(32 * 32 * 4);
    for i in 0..(32 * 32) {
        let v = if i % 2 == 0 { 245 } else { 25 };
        mono.extend_from_slice(&[v, v, v, 255]);
    }
    let mono_raw = RawPixels {
        bytes: mono,
        width: 32,
        height: 32,
        rgba: true,
    };
    assert_eq!(extract_icon_accent(&mono_raw), None);

    // 2. Dark background (80%) + vivid crimson emblem (20%) -> red accent, light text
    let mut red_icon = Vec::with_capacity(32 * 32 * 4);
    for i in 0..(32 * 32) {
        if i % 5 == 0 {
            red_icon.extend_from_slice(&[215, 36, 48, 255]);
        } else {
            red_icon.extend_from_slice(&[18, 18, 22, 255]);
        }
    }
    let red_accent = extract_icon_accent(&RawPixels {
        bytes: red_icon,
        width: 32,
        height: 32,
        rgba: true,
    })
    .expect("red accent");
    assert!(red_accent.bg[0] > red_accent.bg[1] + 80);
    assert!(red_accent.bg[0] > red_accent.bg[2] + 80);
    assert!(
        !red_accent.dark_text,
        "deep crimson button should use light text"
    );

    // 3. White background + bright yellow/gold badge -> warm yellow accent, dark text
    let mut gold_icon = Vec::with_capacity(32 * 32 * 4);
    for i in 0..(32 * 32) {
        if i % 4 == 0 {
            gold_icon.extend_from_slice(&[250, 210, 35, 255]);
        } else {
            gold_icon.extend_from_slice(&[248, 248, 250, 255]);
        }
    }
    let gold_accent = extract_icon_accent(&RawPixels {
        bytes: gold_icon,
        width: 32,
        height: 32,
        rgba: true,
    })
    .expect("gold accent");
    assert!(gold_accent.bg[0] > 170 && gold_accent.bg[1] > 140 && gold_accent.bg[2] < 90);
    assert!(
        gold_accent.dark_text,
        "bright gold button should use dark text"
    );
}

#[test]
fn premultiplied_logo_downscale_preserves_white_edges_and_blur_hero_downsamples() {
    // White logo bar on transparent background: downscaling 4x must not produce dark grey edge fringes.
    let mut src = image::RgbaImage::new(400, 120);
    for y in 36..84 {
        for x in 40..360 {
            src.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
        }
    }
    let raw = RawPixels {
        bytes: src.into_raw(),
        width: 400,
        height: 120,
        rgba: true,
    };
    let scaled = scale_logo_raw(raw, 100, 40);
    assert_eq!(scaled.width, 100);
    assert_eq!(scaled.height, 30);
    let (pixels, _) = scaled.bytes.as_chunks::<4>();
    for px in pixels {
        if px[3] > 20 {
            assert!(
                px[0] >= 245 && px[1] >= 245 && px[2] >= 245,
                "semi-transparent white logo pixel got dark fringe: {px:?}"
            );
        }
    }

    // Hero blur produces <= 320px wide smooth RGB image.
    let mut hero = vec![0u8; 1280 * 720 * 3];
    for y in 0..720 {
        for x in 0..1280 {
            let idx = (y * 1280 + x) * 3;
            let bright = if x < 640 { 220u8 } else { 30u8 };
            hero[idx] = bright;
            hero[idx + 1] = 100;
            hero[idx + 2] = 180;
        }
    }
    let blurred = blur_hero_rgb(&RawPixels {
        bytes: hero,
        width: 1280,
        height: 720,
        rgba: false,
    });
    assert_eq!(blurred.width, 320);
    assert_eq!(blurred.height, 180);
    assert!(!blurred.rgba);
    // Center seam at x=160 must be smoothly blended between 220 and 30, not a hard step.
    let mid = blurred.bytes[(90 * 320 + 160) * 3];
    assert!(mid > 70 && mid < 180, "expected blended seam, got {mid}");
}

#[test]
fn viewport_hero_prefilter_preserves_cover_height_and_inlay_shot_antialiases() {
    // 1. 4K 16:9 hero (3840x2160) in a 1360x800 window scales down near ~1.15x cover ceiling
    // (~1635x920) so GPU bilinear never exceeds 2x, while 4K fullscreen keeps 3840x2160.
    let hero_4k = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        3840,
        2160,
        image::Rgb([80, 140, 220]),
    ));
    let windowed = prepare_stage_hero_rgb_for_viewport(hero_4k.clone(), 1360, 800);
    assert!(
        windowed.height >= 915 && windowed.height <= 925 && windowed.width < 1700,
        "unexpected 16:9 windowed hero size: {}x{}",
        windowed.width,
        windowed.height
    );
    let fullscreen_4k = prepare_stage_hero_rgb_for_viewport(hero_4k, 3840, 2160);
    assert_eq!((fullscreen_4k.width, fullscreen_4k.height), (3840, 2160));

    // 2. Panoramic 2x Steam hero (3840x1240) in 1360x800 keeps full cover height (~920px)
    // instead of shrinking width to 1564px (which would blur height to ~505px).
    let steam_2x = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        3840,
        1240,
        image::Rgb([200, 90, 40]),
    ));
    let pano_win = prepare_stage_hero_rgb_for_viewport(steam_2x, 1360, 800);
    assert!(
        pano_win.height >= 915 && pano_win.height <= 925 && pano_win.width >= 2800,
        "panoramic hero lost vertical cover resolution: {}x{}",
        pano_win.width,
        pano_win.height
    );

    // 3. Screenshot inlay anti-aliases 1px vertical stripes instead of nearest-neighbor aliasing.
    let (sw, sh) = (1920usize, 1080usize);
    let mut stripes = vec![0u8; sw * sh * 4];
    for y in 0..sh {
        for x in 0..sw {
            let v = if x % 2 == 0 { 255u8 } else { 0u8 };
            let idx = (y * sw + x) * 4;
            stripes[idx] = v;
            stripes[idx + 1] = v;
            stripes[idx + 2] = v;
            stripes[idx + 3] = 255;
        }
    }
    let (inlaid, iw, ih) =
        inlay_screenshot_rgba_scaled(&stripes, sw as u32, sh as u32, 408).expect("inlaid");
    assert_eq!(iw, 408);
    assert_eq!(ih, 230);
    // Near the top (y = 20, before variable blur kicks in), progressive box/cubic filtering
    // averages 0/255 stripes near mid-gray (~127), whereas nearest-neighbor produced 0 or 255 spikes.
    let sample = inlaid[(20 * (iw as usize) + 200) * 4];
    assert!(
        sample > 95 && sample < 160,
        "expected anti-aliased mid-gray on 1px stripes, got {sample}"
    );
}
