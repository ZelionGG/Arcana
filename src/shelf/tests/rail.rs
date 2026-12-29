use super::*;

fn rail_window() -> MainWindow {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().expect("window");
    ui.window().set_size(PhysicalSize::new(1360, 800));

    let cards: Vec<GameCard> = (0..18).map(sample_card).collect();
    ui.set_library_empty(false);
    ui.set_cards(ModelRc::new(VecModel::from(cards)));
    ui.set_selected(0);

    ui
}

fn set_magenta_hero(ui: &MainWindow) {
    let mut pixels = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
    pixels
        .make_mut_slice()
        .fill(slint::Rgb8Pixel::new(160, 25, 180));
    ui.set_current_hero(slint::Image::from_rgb8(pixels));
    ui.set_current_has_hero(true);
    advance_ms(400);
}

#[test]
fn add_button_follows_visible_games_and_stops_at_the_right_margin() {
    let ui = rail_window();
    let adds = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = adds.clone();
    ui.on_request_add(move || seen.set(seen.get() + 1));
    for (count, selected, x) in [
        (18, 0, 1268.),
        (4, 0, 668.),
        (4, 1, 532.),
        (4, 3, 320.),
        (1, 0, 260.),
    ] {
        ui.set_selected(selected);
        ui.set_cards(ModelRc::new(VecModel::from(
            (0..count).map(sample_card).collect::<Vec<_>>(),
        )));
        advance_ms(400);
        let before = adds.get();
        let position = LogicalPosition::new(x, 128.);
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
        assert_eq!(adds.get(), before + 1, "{count} games, selected {selected}");
    }
}

#[test]
fn sticky_tile_rail_scrolls_clamps_and_resets_cleanly() {
    let ui = rail_window();
    let selected_seen = std::rc::Rc::new(std::cell::Cell::new(0i32));
    let seen_clone = selected_seen.clone();
    let ui_weak = ui.as_weak();
    ui.on_select(move |idx| {
        seen_clone.set(idx);
        if let Some(w) = ui_weak.upgrade() {
            w.set_selected(idx);
        }
    });

    // Outside the tile row (hero area & `+` button): wheel does nothing.
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(500.0, 460.0),
        delta_x: 0.0,
        delta_y: -60.0,
    });
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(1268.0, 120.0),
        delta_x: 0.0,
        delta_y: -60.0,
    });
    assert_eq!(ui.get_scroll_target(), 0.0);

    // Vertical wheel on the rail advances scroll-target by one tile stride (`136px`)
    // per discrete notch (both `-60px` X11 and `-120px` Wayland v120) without changing `selected`.
    let rail_pos = LogicalPosition::new(520.0, 120.0);
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: rail_pos,
        delta_x: 0.0,
        delta_y: -60.0,
    });
    assert_eq!(ui.get_scroll_target(), -136.0);
    assert_eq!(ui.get_selected(), 0);

    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: rail_pos,
        delta_x: 0.0,
        delta_y: -120.0,
    });
    assert_eq!(ui.get_scroll_target(), -272.0);

    // Horizontal touchpad delta also scrolls smoothly along dominant axis.
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: rail_pos,
        delta_x: -25.0,
        delta_y: 0.0,
    });
    assert_eq!(ui.get_scroll_target(), -302.0);

    // Disabled while a modal is open (`mode != 0`).
    ui.set_mode(AppMode::Options);
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: rail_pos,
        delta_x: 0.0,
        delta_y: -60.0,
    });
    assert_eq!(ui.get_scroll_target(), -302.0);
    ui.set_mode(AppMode::Shelf);

    // Clamping at right end (`min-scroll`) and at `0` when `selected == 0`.
    for _ in 0..30 {
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: 0.0,
            delta_y: -60.0,
        });
    }
    // 17 neighbor tiles -> right_extent = 16 * 136 + 120 = 2296, rail_span = 1360 - 200 - 136 - 32 = 992 -> min = -1304
    assert_eq!(ui.get_scroll_target(), -1304.0);

    for _ in 0..30 {
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: 0.0,
            delta_y: 60.0,
        });
    }
    assert_eq!(ui.get_scroll_target(), 0.0);

    // When `selected = 4`, scrolling up reaches earlier tiles up to `4 * 136 = +544`.
    ui.set_selected(4);
    advance_ms(400);
    for _ in 0..10 {
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: 0.0,
            delta_y: 60.0,
        });
    }
    assert_eq!(ui.get_scroll_target(), 544.0);
    advance_ms(200);

    // Clicking the leftmost scrolled-in neighbor (`index = 0`, now at `x = 200..320`)
    // selects it and resets `scroll-target` to 0.
    let click_pos = LogicalPosition::new(244.0, 120.0);
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: click_pos,
    });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: click_pos,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: click_pos,
        button: PointerEventButton::Left,
    });
    assert_eq!(ui.get_scroll_target(), 0.0);
    assert_eq!(selected_seen.get(), 0);
    assert_eq!(ui.get_selected(), 0);

    // Hovering a rail tile (`index = 2`, rest top y = 68) zooms it outward by 5px
    // (top y = 63) and paints the bright highlight border on top of its opaque cover.
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(700.0, 500.0),
    });
    advance_ms(400);
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let rest_px = fb[64 * 1360 + 396];
    assert!(
        rest_px.r < 30 && rest_px.g < 30 && rest_px.b < 30,
        "expected dark bg at rest, got {rest_px:?}"
    );

    // Verify `CardFace` rounded corners (`radius: 14px`) actually clip the cover at `(x+1, y+1)`!
    let active_corner = fb[75 * 1360 + 39];
    let active_center = fb[144 * 1360 + 108];
    assert!(
        active_corner.r < 80 && active_center.r > 180,
        "active tile corner must be rounded/clipped, got corner={active_corner:?} center={active_center:?}"
    );
    let rail_corner = fb[69 * 1360 + 201];
    let rail_center = fb[128 * 1360 + 260];
    assert!(
        rail_corner.b < 45 && rail_center.b > 75,
        "rail tile corner must be rounded/clipped, got corner={rail_corner:?} center={rail_center:?}"
    );

    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(396.0, 120.0),
    });
    advance_ms(200);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let hover_px = fb[64 * 1360 + 396];
    assert!(
        hover_px.r > 180 && hover_px.g > 175 && hover_px.b > 165,
        "expected bright zoomed highlight border above opaque cover, got {hover_px:?}"
    );

    // Changing `selected` triggers a 220ms crossfade over the previous cover (no dark flash)
    // while keeping the outer white ring solid, and can be interrupted mid-flight.
    assert!((ui.get_active_fade() - 1.0).abs() < 0.001);
    ui.set_selected(3);
    advance_ms(0);
    assert!(
        ui.get_active_fade() < 0.01,
        "fade must start at 0, got {}",
        ui.get_active_fade()
    );
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let start_active = fb[144 * 1360 + 108];
    advance_ms(20);
    let mid = ui.get_active_fade();
    assert!(
        mid > 0.1 && mid < 0.85,
        "expected mid-fade at 20ms, got {mid}"
    );
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let center_active = fb[144 * 1360 + 108];
    assert!(
        start_active.r > 180 && center_active.r > 40 && center_active.b > 60,
        "expected red underlay at t=0 ({start_active:?}) and blend at t=20ms ({center_active:?}, mid={mid})"
    );

    // Interrupt mid-flight at 80ms -> immediately restarts cleanly from 0.0.
    ui.set_selected(5);
    advance_ms(0);
    assert!(
        ui.get_active_fade() < 0.01,
        "interrupt must restart fade at 0, got {}",
        ui.get_active_fade()
    );
    advance_ms(240);
    assert!((ui.get_active_fade() - 1.0).abs() < 0.001);
}

#[test]
fn session_art_recovers_only_after_the_last_game_exits() {
    if !crate::test_home::isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    ui.window().set_size(PhysicalSize::new(3840, 2160));
    publish(&ui, &state);
    for id in ["amber", "other"] {
        state.shared().live.insert(
            id.into(),
            LiveSession {
                started: std::time::Instant::now(),
                launched_at: now_unix(),
                pgid: None,
                pre_pgid: None,
                prev_last_played: String::new(),
                cancelled: false,
            },
        );
        crate::stage::sync_session_art(&ui, &state);
        assert_eq!(state.shared().loader.bucket(), (1280, 720));
    }
    state.shared().live.remove("amber");
    crate::stage::sync_session_art(&ui, &state);
    assert!(ui.get_compact_art());
    state.shared().live.remove("other");
    crate::stage::sync_session_art(&ui, &state);
    assert!(!ui.get_compact_art());
    assert_eq!(state.shared().loader.bucket(), (3840, 2160));
}

#[test]
fn compact_session_uses_the_sharp_banner_and_skips_crossfades() {
    let ui = rail_window();
    let image = |color| {
        let mut pixels = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
        pixels.make_mut_slice().fill(color);
        slint::Image::from_rgb8(pixels)
    };
    set_magenta_hero(&ui);
    ui.set_compact_art(true);
    ui.invoke_transition_hero(
        image(slint::Rgb8Pixel::new(0, 255, 0)),
        image(slint::Rgb8Pixel::new(0, 0, 255)),
        true,
    );
    advance_ms(25);
    let px = ui.window().take_snapshot().unwrap().as_slice()[420 * 1360 + 900];
    assert!(px.g > 100 && px.b < 10 && px.r < 10);
}

#[test]
fn distant_covers_are_released_and_reloaded_without_losing_the_selected_tile() {
    if !crate::test_home::isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    super::super::attach(&ui, &state);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cover.png");
    image::RgbImage::new(160, 160).save(&path).unwrap();
    state.shared().library.games = (0..100)
        .map(|i| {
            let mut game = row_game(&format!("tile{i}"), "Game", false, "");
            game.cover = path.display().to_string();
            game
        })
        .collect();
    publish(&ui, &state);
    advance_ms(16);
    let loaded = |i| ui.get_cards().row_data(i).unwrap().has_cover;
    assert!(loaded(0) && loaded(1) && !loaded(80));
    ui.set_scroll_target(-80.0 * ui.get_stride());
    advance_ms(16);
    assert!(loaded(0) && !loaded(1) && loaded(80));
    ui.set_scroll_target(0.0);
    advance_ms(16);
    assert!(loaded(0) && loaded(1) && !loaded(80));
    assert!(!state.shared().library.games[80].cover.is_empty());
}

#[test]
fn software_window_commits_art_immediately_without_a_gpu_setup_signal() {
    let ui = rail_window();
    crate::renderer::attach_motion(&ui);
    assert!(ui.get_reduced_motion());
    set_magenta_hero(&ui);
    ui.invoke_transition_hero(Default::default(), Default::default(), false);
    assert_eq!(ui.get_hero_fade(), 1.0);
    ui.set_reduced_motion(false);
    ui.invoke_transition_hero(Default::default(), Default::default(), false);
    assert!(ui.get_hero_fade() < 0.01);
}

#[test]
fn hero_art_crossfades_without_a_dark_frame() {
    let ui = rail_window();
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    // Hero background artwork also crossfades smoothly (`280ms`) without dark dip.
    let mut h1 = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
    for px in h1.make_mut_slice() {
        *px = slint::Rgb8Pixel::new(20, 170, 40);
    }
    let mut h2 = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
    for px in h2.make_mut_slice() {
        *px = slint::Rgb8Pixel::new(160, 25, 180);
    }
    ui.set_current_hero(slint::Image::from_rgb8(h1));
    ui.set_current_has_hero(true);
    advance_ms(0);
    ui.invoke_transition_hero(
        slint::Image::from_rgb8(h2.clone()),
        slint::Image::from_rgb8(h2),
        true,
    );
    assert!(ui.get_hero_fade() < 0.01);
    advance_ms(25);
    let h_mid = ui.get_hero_fade();
    assert!(
        h_mid > 0.1 && h_mid < 0.85,
        "expected hero mid-fade, got {h_mid}"
    );
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let bg_px = fb[420 * 1360 + 900];
    assert!(
        bg_px.g > 40 && bg_px.r > 40 && bg_px.b > 50,
        "expected smooth hero crossfade blend, got {bg_px:?}"
    );
    advance_ms(300);
    assert!((ui.get_hero_fade() - 1.0).abs() < 0.001);
}

#[test]
fn settings_and_artwork_cover_the_expected_regions() {
    let ui = rail_window();
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    set_magenta_hero(&ui);
    ui.set_current_clock("21:30".into());
    let ui_weak_settings = ui.as_weak();
    ui.on_request_settings(move || {
        if let Some(w) = ui_weak_settings.upgrade() {
            w.set_mode(AppMode::Settings);
        }
    });
    let gear_pos = LogicalPosition::new(1232.0, 30.0);
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position: gear_pos });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: gear_pos,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: gear_pos,
        button: PointerEventButton::Left,
    });
    assert_eq!(ui.get_mode(), AppMode::Settings);
    advance_ms(300);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    // The page fills the window. A shelf pixel under the scrim goes dark, and the
    // first card paints its own panel instead of leaving the hero bare.
    let settings_scrim = fb[250 * 1360 + 100];
    assert!(
        settings_scrim.r < 50 && settings_scrim.g < 50 && settings_scrim.b < 50,
        "settings must cover the shelf, got {settings_scrim:?}"
    );
    let settings_card = fb[90 * 1360 + 40];
    assert!(
        settings_card.r < 45
            && settings_card.g + 8 >= settings_card.r
            && settings_card.b + 8 >= settings_card.r,
        "settings cards must fill the page, got {settings_card:?}"
    );
    ui.set_mode(AppMode::Shelf);
    advance_ms(300);

    // Right-side Visuals panel (`mode == 5`) and Add-Game draft stage (`mode == 2`)
    // keep the left stage unveiled, render source-badged thumbnails, and purge RAM on close.
    let mut tbuf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(96, 96);
    for px in tbuf.make_mut_slice() {
        *px = slint::Rgb8Pixel::new(40, 120, 220);
    }
    ui.global::<ArtBridge>()
        .set_items(ModelRc::new(VecModel::from(vec![
            ArtItem {
                key: "steam:0".into(),
                badge: "Steam".into(),
                detail: "256×256".into(),
                source_code: 1,
                thumb: slint::Image::from_rgb8(tbuf.clone()),
                has_thumb: true,
            },
            ArtItem {
                key: "sgdb:1".into(),
                badge: "SteamGridDB".into(),
                detail: "512×512".into(),
                source_code: 3,
                thumb: slint::Image::from_rgb8(tbuf),
                has_thumb: true,
            },
        ])));
    ui.global::<ArtBridge>().set_picked_key("steam:0".into());
    ui.set_mode(AppMode::Visuals);
    advance_ms(50);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    // Left stage hero at x = 400, y = 420 remains completely unveiled (bright magenta hero `h2`)!
    let left_stage_px = fb[420 * 1360 + 400];
    assert!(
        left_stage_px.r > 130 && left_stage_px.b > 150,
        "left stage must stay unveiled during side-panel preview, got {left_stage_px:?}"
    );

    // Draft stage mode (`mode == 2`) renders nicely and clears cleanly.
    ui.set_draft_card(GameCard {
        id: "__draft__".into(),
        title: "Draft".into(),
        initial: "D".into(),
        initial_len: 1,
        cover: slint::Image::default(),
        has_cover: false,
        locked: false,
        running: false,
        favorite: false,
        loading: false,
        store_badge: StoreBadge::None,
    });
    ui.set_draft_stage(true);
    ui.set_mode(AppMode::Add);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    ui.set_draft_stage(false);
    ui.global::<ArtBridge>()
        .set_items(ModelRc::new(VecModel::from(Vec::<ArtItem>::new())));
    ui.set_mode(AppMode::Shelf);
    assert_eq!(ui.global::<ArtBridge>().get_items().row_count(), 0);
}

#[test]
fn artwork_search_releases_keyboard_focus() {
    let ui = rail_window();
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    // Keyboard shortcut `V` opens Visuals (`mode == 5`), typing inside the search
    // `LineEdit` works normally, `Escape` closes the panel even while `LineEdit` is focused,
    // and `keys` regains focus immediately when `mode` returns to `0`.
    let ui_weak_vis = ui.as_weak();
    ui.on_request_visuals(move || {
        if let Some(w) = ui_weak_vis.upgrade() {
            w.set_mode(AppMode::Visuals);
        }
    });
    let ui_weak_close = ui.as_weak();
    ui.on_close_panel(move || {
        if let Some(w) = ui_weak_close.upgrade() {
            w.set_mode(AppMode::Shelf);
        }
    });
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "v".into() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: "v".into() });
    assert_eq!(ui.get_mode(), AppMode::Visuals);
    advance_ms(300);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });

    // Focus the `Rechercher des visuels` LineEdit inside `side-panel` (`x = 1360 - 472 + 100, y = 98`).
    let search_pos = LogicalPosition::new(988.0, 98.0);
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: search_pos,
    });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: search_pos,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: search_pos,
        button: PointerEventButton::Left,
    });
    ui.global::<ArtBridge>().set_query("".into());
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "h".into() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: "h".into() });
    assert_eq!(ui.global::<ArtBridge>().get_query().as_str(), "h");

    // Pressing Escape while LineEdit has focus must still close the panel (`mode == 0`)
    // and restore `keys.focus()` so pressing `v` again re-opens `mode == 5`.
    let esc: SharedString = slint::platform::Key::Escape.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: esc });
    assert_eq!(ui.get_mode(), AppMode::Shelf);

    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "v".into() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: "v".into() });
    assert_eq!(ui.get_mode(), AppMode::Visuals);
    ui.set_mode(AppMode::Shelf);
}

#[test]
fn hover_outline_survives_both_rail_edges_with_arrows_visible() {
    let ui = rail_window();
    // Eight full tiles fit exactly between x = 200 and x = 1272.
    ui.window().set_size(PhysicalSize::new(1440, 800));
    ui.set_scroll_target(-136.);
    advance_ms(400);
    assert!(ui.get_show_rail_left() && ui.get_show_rail_right());

    for (center, edge) in [(260., 196), (1212., 1275)] {
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(center, 128.),
        });
        advance_ms(200);
        let frame = ui.window().take_snapshot().unwrap();
        // Sample the expanded outline above the arrow.
        let px = frame.as_slice()[95 * 1440 + edge];
        assert!(
            px.r > 180 && px.g > 175 && px.b > 165,
            "hover outline clipped at x={edge}: {px:?}"
        );
    }
}

#[test]
fn rail_arrows_clamp_and_clip_the_visible_tiles() {
    let ui = rail_window();
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    set_magenta_hero(&ui);
    // Rail overflow arrows (`‹` / `›`), 32px right-margin clip, and edge-tile softening.
    ui.set_selected(3);
    advance_ms(400);
    // At rest (`scroll = 0`) with games before the selection, `‹` stays shown.
    assert!(ui.get_show_rail_left());
    assert!(ui.get_show_rail_right());

    // Clicking `‹` reveals the three tiles before the selection (`3 * 136px`).
    let left_arrow = LogicalPosition::new(224.0, 128.0);
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: left_arrow,
    });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: left_arrow,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: left_arrow,
        button: PointerEventButton::Left,
    });
    assert_eq!(ui.get_scroll_target(), 408.0);
    assert_eq!(ui.get_selected(), 3);
    assert!(!ui.get_show_rail_left());

    ui.set_selected(0);
    advance_ms(400);
    assert!(!ui.get_show_rail_left());
    assert!(ui.get_show_rail_right());
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    // Beyond the 32px right margin (`x = 1344 >= 1328`), no `[30, 50, 90]` tile is drawn
    // over the magenta hero (`[160, 25, 180]` dimmed by the 248px top scrim + edge vignette).
    let right_margin_px = fb[128 * 1360 + 1344];
    assert!(
        right_margin_px.r > 55 && right_margin_px.g < 28 && right_margin_px.b > 65,
        "tiles must stop cleanly at width - 32px, got {right_margin_px:?}"
    );
    // Full 7th rail tile (`x = 1064, y = 165`) stays 100% opaque (`r == 30, g == 50`),
    // whereas the clipped 8th tile (`x = 1169, y = 165`) blends smoothly with the magenta hero.
    let full_tile_px = fb[165 * 1360 + 1064];
    let soft_edge_px = fb[165 * 1360 + 1169];
    assert!(
        full_tile_px.r < 36
            && soft_edge_px.r > full_tile_px.r + 6
            && soft_edge_px.g + 12 < full_tile_px.g,
        "expected full tile opaque and partial edge tile softened, got full={full_tile_px:?} soft={soft_edge_px:?}"
    );

    // Cutout RGBA icons (transparent surround) MUST keep their opaque `#19191b` card backing
    // rather than letting the bright magenta hero bleed through the tile!
    let mut cutout_cards: Vec<GameCard> = (0..4).map(sample_card).collect();
    let mut cutout_rgba = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(32, 32);
    for (i, px) in cutout_rgba.make_mut_slice().iter_mut().enumerate() {
        let x = (i % 32) as i32;
        let y = (i / 32) as i32;
        *px = if (10..22).contains(&x) && (10..22).contains(&y) {
            slint::Rgba8Pixel::new(40, 130, 240, 255)
        } else {
            slint::Rgba8Pixel::new(0, 0, 0, 0)
        };
    }
    cutout_cards[1].cover = slint::Image::from_rgba8(cutout_rgba);
    ui.set_cards(ModelRc::new(VecModel::from(cutout_cards)));
    ui.set_selected(0);
    advance_ms(300);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    // First rail tile (`x = 200..320, y = 68..188`), inside its transparent cutout margin at `(216, 165)`:
    // must be dark `#19191b` (`~25, 25, 27`), NOT magenta hero (`160, 25, 180`).
    let cutout_bg_px = fb[165 * 1360 + 216];
    assert!(
        cutout_bg_px.r < 35 && cutout_bg_px.g < 35 && cutout_bg_px.b < 40,
        "cutout icon tile must keep dark #19191b card background, got {cutout_bg_px:?}"
    );

    // Restore 18 cards for arrow click & clamping checks.
    let restored_cards: Vec<GameCard> = (0..18).map(sample_card).collect();
    ui.set_cards(ModelRc::new(VecModel::from(restored_cards)));
    ui.set_selected(0);
    advance_ms(300);

    // Clicking `›` (`x = 1172, y = 128`) scrolls right by 3 tiles (`-408px`) without changing `selected`,
    // and reveals `‹`.
    let right_arrow = LogicalPosition::new(1172.0, 128.0);
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: right_arrow,
    });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: right_arrow,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: right_arrow,
        button: PointerEventButton::Left,
    });
    assert_eq!(ui.get_scroll_target(), -408.0);
    assert_eq!(ui.get_selected(), 0);
    assert!(ui.get_show_rail_left());
    assert!(ui.get_show_rail_right());
    advance_ms(400);

    // Clicking `‹` (`x = 224, y = 128`) returns to `0px` and hides `‹` again.
    let left_arrow = LogicalPosition::new(224.0, 128.0);
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: left_arrow,
    });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: left_arrow,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: left_arrow,
        button: PointerEventButton::Left,
    });
    assert_eq!(ui.get_scroll_target(), 0.0);
    assert!(!ui.get_show_rail_left());

    // Clicking `›` to the right end (`-1304px`) hides `›` once the last tile fits completely.
    for _ in 0..4 {
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: right_arrow,
        });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: right_arrow,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: right_arrow,
            button: PointerEventButton::Left,
        });
        advance_ms(220);
    }
    assert_eq!(ui.get_scroll_target(), -1304.0);
    assert!(ui.get_show_rail_left());
    assert!(!ui.get_show_rail_right());

    // When all tiles fit inside `rail-span` (e.g. 4 games), neither arrow is shown.
    let few_cards: Vec<GameCard> = (0..4).map(sample_card).collect();
    ui.set_cards(ModelRc::new(VecModel::from(few_cards)));
    advance_ms(250);
    assert!(!ui.get_show_rail_left());
    assert!(!ui.get_show_rail_right());
}

#[test]
fn launch_overlay_cancels_and_returns_focus() {
    let ui = rail_window();
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    // Launch screen (`mode == 6`), Escape cancel, Stop confirm cancel, and window focus tracking.
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    assert!(ui.get_window_focused());

    let cancel_count = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let cancel_seen = cancel_count.clone();
    ui.global::<LaunchBridge>().on_cancel_launch(move || {
        cancel_seen.set(cancel_seen.get() + 1);
    });

    assert!((ui.get_shot_t() - 0.0).abs() < 0.01);
    ui.set_mode(AppMode::Shots);
    advance_ms(160);
    let shot_mid = ui.get_shot_t();
    assert!(
        shot_mid > 0.55 && shot_mid < 0.99,
        "expected the screenshot preview to still be opening, got {shot_mid}"
    );
    advance_ms(400);
    assert!(
        ui.get_shot_t() > 0.99,
        "expected the screenshot preview to finish opening, got {}",
        ui.get_shot_t()
    );
    ui.set_mode(AppMode::Shelf);
    advance_ms(500);

    assert!((ui.get_launch_t() - 0.0).abs() < 0.01);
    ui.global::<LaunchBridge>()
        .set_launching_title("Hades II".into());
    ui.set_mode(AppMode::Launching);
    advance_ms(120);
    let mid_in = ui.get_launch_t();
    assert!(
        mid_in > 0.25 && mid_in < 0.97,
        "expected mid-flight launch-t on entry, got {mid_in}"
    );
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });

    advance_ms(340);
    assert!(
        ui.get_launch_t() > 0.99,
        "expected launch-t settled near 1.0, got {}",
        ui.get_launch_t()
    );
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });

    // A panoramic banner is shorter than the stage. The loader must still paint the bottom edge.
    let mut wide_hero = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(48, 16);
    for px in wide_hero.make_mut_slice() {
        *px = slint::Rgb8Pixel::new(0, 180, 255);
    }
    let shot = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 9);
    ui.set_current_hero(slint::Image::from_rgb8(wide_hero.clone()));
    ui.set_current_blurred_hero(slint::Image::from_rgb8(wide_hero));
    ui.set_current_has_hero(true);
    ui.set_current_shots(ModelRc::new(VecModel::from(vec![slint::Image::from_rgb8(
        shot,
    )])));
    advance_ms(16);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let loader_bottom = fb[790 * 1360 + 680];
    assert!(
        loader_bottom.b > 40,
        "expected the launch background to cover the bottom edge, got {loader_bottom:?}"
    );
    ui.set_current_shots(ModelRc::new(VecModel::from(Vec::<slint::Image>::new())));

    let esc: SharedString = slint::platform::Key::Escape.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: esc.clone() });
    assert_eq!(cancel_count.get(), 1);

    // Steam uses the same launch screen, so Escape cancels it too.
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: esc.clone() });
    assert_eq!(cancel_count.get(), 2);

    // Returning to library (`mode == 0`) animates `launch-t` smoothly back to `0.0`
    // and with `confirm-stop` armed, Escape clears confirmation.
    let stop_cancel_seen = std::rc::Rc::new(std::cell::Cell::new(false));
    let stop_cancel_clone = stop_cancel_seen.clone();
    let ui_weak_stop = ui.as_weak();
    ui.on_cancel_confirm_stop(move || {
        stop_cancel_clone.set(true);
        if let Some(w) = ui_weak_stop.upgrade() {
            w.set_confirm_stop(false);
        }
    });
    ui.set_mode(AppMode::Shelf);
    advance_ms(120);
    let mid_out = ui.get_launch_t();
    assert!(
        mid_out > 0.03 && mid_out < 0.75,
        "expected mid-flight launch-t on exit, got {mid_out}"
    );
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    advance_ms(340);
    assert!(
        ui.get_launch_t() < 0.01,
        "expected launch-t returned to 0.0, got {}",
        ui.get_launch_t()
    );
    ui.set_current_running(true);
    ui.set_confirm_stop(true);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: esc.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: esc });
    assert!(stop_cancel_seen.get());
    assert!(!ui.get_confirm_stop());

    // OS deactivation clears the shortcut scope immediately.
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(false));
    assert!(!ui.get_window_focused());
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    assert!(ui.get_window_focused());
}

#[test]
fn pending_logo_hides_the_monogram_fallback() {
    let ui = rail_window();
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    // Multi-char monograms, `current-logo-pending` anti-flash, and translucent Artwork panel.
    let mut monogram_cards = vec![sample_card(0), sample_card(1)];
    monogram_cards[0].has_cover = false;
    monogram_cards[0].initial = game_monogram("Baldur's Gate 3").into();
    monogram_cards[0].initial_len = 3;
    monogram_cards[1].has_cover = false;
    monogram_cards[1].initial = game_monogram("Battle.net").into();
    monogram_cards[1].initial_len = 2;
    assert_eq!(monogram_cards[0].initial.as_str(), "BG3");
    assert_eq!(monogram_cards[1].initial.as_str(), "BN");
    ui.set_cards(ModelRc::new(VecModel::from(monogram_cards)));
    ui.set_selected(0);

    let mut bright_hero = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
    for px in bright_hero.make_mut_slice() {
        *px = slint::Rgb8Pixel::new(40, 120, 210);
    }
    ui.set_current_hero(slint::Image::from_rgb8(bright_hero.clone()));
    ui.set_current_blurred_hero(slint::Image::from_rgb8(bright_hero));
    ui.set_current_has_hero(true);
    ui.set_current_has_logo(false);
    ui.set_current_title("MMMMMMMMMMMM".into());

    // While logo decode is pending, plain-text fallback stays hidden so it never flashes.
    ui.set_current_logo_pending(true);
    advance_ms(16);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let fb_ref = &fb;
    let brand_bright_pending = (540..605)
        .flat_map(|y| (32..320).map(move |x| fb_ref[y * 1360 + x]))
        .filter(|px| px.r > 210 && px.g > 205 && px.b > 195)
        .count();
    assert_eq!(
        brand_bright_pending, 0,
        "expected no text flash while current-logo-pending is true"
    );

    ui.set_current_logo_pending(false);
    advance_ms(16);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let fb_ref = &fb;
    let brand_bright_ready = (540..605)
        .flat_map(|y| (32..320).map(move |x| fb_ref[y * 1360 + x]))
        .filter(|px| px.r > 210 && px.g > 205 && px.b > 195)
        .count();
    assert!(
        brand_bright_ready > 20,
        "expected fallback title once current-logo-pending clears, got {brand_bright_ready}"
    );

    // Artwork side-panel (`mode == 5`) lets hero hue bleed through `#151517bd`
    // once the 280ms slide has settled.
    ui.set_mode(AppMode::Visuals);
    advance_ms(300);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let panel_px = fb[360 * 1360 + 900];
    assert!(
        panel_px.b > panel_px.r + 20,
        "expected blue hero tint through translucent side-panel, got {panel_px:?}"
    );
}

#[test]
fn about_transition_reverses_during_opening() {
    let ui = rail_window();
    assert_eq!(ui.get_about_t(), 0.0);
    ui.set_mode(AppMode::About);
    advance_ms(48);
    let opening = ui.get_about_t();
    assert!(opening > 0.0 && opening < 1.0);
    ui.set_mode(AppMode::Shelf);
    advance_ms(32);
    let closing = ui.get_about_t();
    assert!(closing > 0.0 && closing < opening);
    advance_ms(180);
    assert_eq!(ui.get_about_t(), 0.0);
}
