use super::*;

#[test]
fn return_is_routed_once_to_the_active_surface() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().expect("window");
    let plays = std::rc::Rc::new(std::cell::Cell::new(0i32));
    let seen = plays.clone();
    ui.on_play(move || seen.set(seen.get() + 1));

    ui.set_library_empty(false);
    ui.set_cards(ModelRc::new(VecModel::from(vec![sample_card(0)])));
    let enter: SharedString = slint::platform::Key::Return.into();
    ui.set_mode(AppMode::Options);
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: enter.clone(),
    });
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: enter.clone(),
    });
    assert_eq!(plays.get(), 0, "Return in a panel must not launch");
    ui.set_mode(AppMode::Shelf);
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: enter.clone(),
    });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: enter });
    assert_eq!(plays.get(), 1, "Return on the shelf launches once");
    let search: SharedString = "s".into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: search.clone(),
    });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: search });
    advance_ms(16);
    assert!(ui.get_search_open(), "S opens search");
    assert!(
        !ui.get_window_focused(),
        "the search field takes focus, so the shelf shortcut does not also run"
    );
    let enter_again: SharedString = slint::platform::Key::Return.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: enter_again.clone(),
    });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: enter_again });
    assert_eq!(
        plays.get(),
        2,
        "Return in the search field launches once, through the field"
    );
}

#[test]
fn notice_text_and_log_links_follow_the_selected_message() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().unwrap();
    let labels = [
        (NoticeKind::None, ""),
        (NoticeKind::Proton, "This Proton was not found."),
        (NoticeKind::Umu, "umu-run is not installed."),
        (NoticeKind::Start, "Could not start the game."),
        (NoticeKind::Shortcut, "Shortcut created."),
        (NoticeKind::Missing, "The game file is not available."),
        (NoticeKind::ShortcutFail, "Could not write the shortcut."),
        (NoticeKind::NeedFile, "Choose the game file first."),
        (NoticeKind::Prefix, "Could not create the prefix."),
        (
            NoticeKind::Duplicate,
            "This game is already in the library.",
        ),
        (NoticeKind::NeedSteam, "Choose a Steam game."),
        (NoticeKind::NeedEpic, "Choose an Epic game."),
        (NoticeKind::Install, "The client was not installed."),
        (NoticeKind::Download, "Could not download the installer."),
        (NoticeKind::Running, "Stop the game before removing it."),
        (
            NoticeKind::CleanupIncomplete,
            "Game removed. Some files could not be deleted.",
        ),
        (NoticeKind::Backup, "Could not write the backup."),
        (NoticeKind::Restore, "Could not restore the backup."),
        (NoticeKind::ProtonKept, "This Proton is still in use."),
        (
            NoticeKind::Paths,
            "Stop the game before changing its file or prefix.",
        ),
        (NoticeKind::Save, "Could not save the library."),
    ];
    let _ = slint::select_bundled_translation("en");
    for (kind, text) in labels {
        ui.set_notice(kind);
        ui.set_notice_log(SharedString::new());
        assert_eq!(ui.get_notice_text().as_str(), text);
        assert!(!ui.get_notice_log_linked());
    }
    ui.set_notice_log("/tmp/arcana-missing.log".into());
    assert!(ui.get_notice_log_linked());
    let _ = slint::select_bundled_translation("fr");
    ui.set_notice(NoticeKind::Save);
    assert_eq!(
        ui.get_notice_text().as_str(),
        "Impossible d'enregistrer la bibliothèque."
    );
    let _ = slint::select_bundled_translation("en");
    ui.set_notice(NoticeKind::None);
}

fn snapshot(ui: &MainWindow) -> slint::SharedPixelBuffer<slint::Rgba8Pixel> {
    advance_ms(16);
    advance_ms(800);
    ui.window().take_snapshot().unwrap()
}

#[test]
fn reference_screens_hold_in_both_languages_and_sizes() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().unwrap();
    for lang in ["fr", "en"] {
        slint::select_bundled_translation(lang).unwrap();
        for (w, h) in [(1280usize, 720usize), (1360, 800)] {
            ui.window().set_size(PhysicalSize::new(w as u32, h as u32));
            let (cx, cy) = (w / 2, h / 2);
            let check = |frame: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
                         name: &str,
                         (x, y, width, height),
                         min: usize,
                         color: fn(&slint::Rgba8Pixel) -> bool| {
                let hits: usize = frame
                    .as_slice()
                    .chunks_exact(w)
                    .skip(y)
                    .take(height)
                    .map(|row| row[x..x + width].iter().filter(|p| color(p)).count())
                    .sum();
                assert!(
                    hits >= min,
                    "{lang} {w} {name}: {hits} pixels, expected at least {min}"
                );
            };
            let bright = |p: &slint::Rgba8Pixel| p.r > 170 && p.g > 160 && p.b > 140;
            let check_shortcuts = |frame: &slint::SharedPixelBuffer<slint::Rgba8Pixel>| {
                check(frame, "navigation left", (32, h - 32, 64, 20), 300, bright);
                check(frame, "action right", (w - 96, h - 32, 64, 20), 35, bright);
            };
            let red = |p: &slint::Rgba8Pixel| p.r > 150 && p.g < 90 && p.b < 90;
            ui.set_library_empty(true);
            ui.set_cards(ModelRc::new(VecModel::from(Vec::new())));
            let empty = snapshot(&ui);
            check_shortcuts(&empty);
            check(
                &empty,
                "empty title",
                (cx - 240, cy - 75, 480, 55),
                250,
                bright,
            );
            check(
                &empty,
                "add game",
                (cx - 90, cy + 22, 180, 50),
                3800,
                bright,
            );
            for (x, y, width, height) in [
                (233, 100, 54, 60),
                (32, 14, 32, 32),
                (cx - 140, 16, 280, 28),
            ] {
                assert!(
                    !empty
                        .as_slice()
                        .chunks_exact(w)
                        .skip(y)
                        .take(height)
                        .any(|row| row[x..x + width].iter().any(bright)),
                    "{lang} {w} unexpected navigation at {x},{y}"
                );
            }
            ui.set_library_empty(false);
            ui.set_cards(ModelRc::new(VecModel::from(vec![sample_card(0)])));
            ui.set_current_title("Amber".into());
            let shelf = snapshot(&ui);
            check_shortcuts(&shelf);
            check(
                &shelf,
                "context shortcuts",
                (w - 420, h - 32, 280, 20),
                600,
                bright,
            );
            check(&shelf, "add tile", (233, 100, 54, 60), 20, bright);
            check(&shelf, "search", (32, 14, 32, 32), 10, bright);
            check(&shelf, "filters", (cx - 140, 16, 280, 28), 60, bright);
            check(&shelf, "selected tile", (44, 80, 120, 120), 8000, red);
            check(&shelf, "play", (32, h - 195, 120, 90), 1700, bright);
            ui.set_current_locked(true);
            let missing = snapshot(&ui);
            check(&missing, "missing file", (32, h - 225, 250, 50), 90, |p| {
                p.r > 180 && p.g > 100 && p.b < 105
            });
            check(&missing, "locate", (32, h - 175, 125, 44), 1900, bright);
            check_shortcuts(&missing);
            ui.set_current_locked(false);
            for mode in [AppMode::Options, AppMode::Add, AppMode::Settings] {
                ui.set_mode(mode);
                let frame = snapshot(&ui);
                let x = if mode == AppMode::Settings {
                    28
                } else {
                    w - 452
                };
                check(&frame, "panel heading", (x, 20, 280, 50), 100, bright);
                check(&frame, "panel fields", (x, 70, 410, 180), 50, bright);
                check(
                    &frame,
                    "primary action",
                    (w - 140, h - 76, 125, 65),
                    900,
                    bright,
                );
                if mode == AppMode::Settings {
                    check(
                        &frame,
                        "second column",
                        (cx + 10, 84, 420, 120),
                        100,
                        bright,
                    );
                }
            }
            ui.set_mode(AppMode::Shelf);
            ui.global::<HiddenPinBridge>().set_open(true);
            ui.global::<HiddenPinBridge>().set_wrong(true);
            let pin = snapshot(&ui);
            for i in 0..4 {
                check(
                    &pin,
                    "incorrect PIN box",
                    (cx - 92 + i * 48, cy - 140, 40, 130),
                    55,
                    red,
                );
            }
            ui.global::<HiddenPinBridge>().set_wrong(false);
            ui.global::<HiddenPinBridge>().set_open(false);
            ui.global::<OnboardingBridge>().set_open(true);
            let welcome = snapshot(&ui);
            check(
                &welcome,
                "gold mark",
                (cx - 100, cy - 190, 200, 180),
                100,
                |p| p.r > 210 && p.g > 110 && p.b < 100,
            );
            check(
                &welcome,
                "get started",
                (cx - 110, cy + 35, 220, 130),
                4000,
                bright,
            );
            ui.global::<OnboardingBridge>().set_open(false);
        }
    }
}

#[test]
fn empty_shelf_adds_once_on_first_click_and_return() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().unwrap();
    let window = ui.window();
    window.set_size(PhysicalSize::new(1280, 720));
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    let adds = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = adds.clone();
    ui.on_request_add(move || seen.set(seen.get() + 1));
    ui.on_play(|| panic!("no game to launch"));
    snapshot(&ui);
    let position = LogicalPosition::new(640., 404.);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    assert_eq!(adds.get(), 1);
    let text: SharedString = slint::platform::Key::Return.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
    assert_eq!(adds.get(), 2);
}

#[test]
fn add_artwork_toggles_on_first_click_and_escape_keeps_the_form() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().unwrap();
    let window = ui.window();
    window.set_size(PhysicalSize::new(1280, 720));
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_mode(AppMode::Add);
    let sheet = ui.global::<SheetBridge>();
    let click = |x, y| {
        let position = LogicalPosition::new(x, y);
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        window.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    };
    snapshot(&ui);
    assert!(!sheet.get_add_art_open());
    click(1040., 321.);
    assert!(sheet.get_add_art_open());
    snapshot(&ui);
    let text: SharedString = slint::platform::Key::Escape.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
    assert!(!sheet.get_add_art_open());
    assert_eq!(ui.get_mode(), AppMode::Add);
    snapshot(&ui);
    let art = ui.global::<ArtBridge>();
    art.set_items(ModelRc::new(VecModel::from(
        (0..9)
            .map(|i| ArtItem {
                key: i.to_string().into(),
                thumb: sample_card(if i < 3 { 0 } else { 3 }).cover,
                has_thumb: true,
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    click(1040., 321.);
    let frame = snapshot(&ui);
    let tile_color = |frame: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
                      y: usize,
                      color: fn(&slint::Rgba8Pixel) -> bool| {
        frame
            .as_slice()
            .as_chunks::<1280>()
            .0
            .iter()
            .skip(y)
            .take(100)
            .filter(|row| color(&row[900]))
            .count()
            > 60
    };
    let red = |p: &slint::Rgba8Pixel| p.r > 150 && p.b < 80;
    let blue = |p: &slint::Rgba8Pixel| p.b > 150 && p.r < 80;
    assert!(
        tile_color(&frame, 410, red),
        "opening reveals the red first row"
    );
    let pos = LogicalPosition::new(900., 540.);
    window.dispatch_event(WindowEvent::PointerMoved { position: pos });
    advance_ms(16);
    window.dispatch_event(WindowEvent::PointerScrolled {
        position: pos,
        delta_x: 0.,
        delta_y: -360.,
    });
    let scrolled = snapshot(&ui);
    assert!(tile_color(&scrolled, 180, red), "first row moved up");
    assert!(tile_color(&scrolled, 350, blue), "next row is visible");
    let count = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = count.clone();
    sheet.on_confirm_add(move || seen.set(seen.get() + 1));
    click(1220., 680.);
    assert_eq!(count.get(), 1);
}

#[test]
fn add_artwork_can_be_opened_with_tab_and_space() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().unwrap();
    let window = ui.window();
    window.set_size(PhysicalSize::new(1360, 800));
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_mode(AppMode::Add);
    let sheet = ui.global::<SheetBridge>();
    let key = |k: slint::platform::Key| {
        window.dispatch_event(WindowEvent::KeyPressed { text: k.into() });
        window.dispatch_event(WindowEvent::KeyReleased { text: k.into() });
        advance_ms(16);
    };
    snapshot(&ui);
    for _ in 0..12 {
        key(slint::platform::Key::Tab);
        let frame = window.take_snapshot().unwrap();
        if frame
            .as_slice()
            .as_chunks::<1360>()
            .0
            .iter()
            .skip(294)
            .take(54)
            .any(|line| {
                line[914..1300]
                    .iter()
                    .filter(|p| p.r > 210 && p.g > 200)
                    .count()
                    > 350
            })
        {
            key(slint::platform::Key::Space);
            assert!(sheet.get_add_art_open());
            key(slint::platform::Key::Return);
            assert!(!sheet.get_add_art_open());
            return;
        }
    }
    panic!("Tab never reached the artwork disclosure");
}

#[test]
fn long_titles_use_two_lines_without_moving_controls_or_painting_over_logos() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().unwrap();
    ui.set_library_empty(false);
    ui.set_cards(ModelRc::new(VecModel::from(vec![sample_card(0)])));
    for (w, h) in [(1280, 720), (1360, 800)] {
        ui.window().set_size(PhysicalSize::new(w, h));
        let band = |from: usize, to: usize| {
            let frame = snapshot(&ui);
            let rows = frame.as_slice().chunks_exact(w as usize);
            rows.skip(h as usize - from)
                .take(from - to)
                .flatten()
                .copied()
                .collect::<Vec<_>>()
        };
        let bright = |p: &slint::Rgba8Pixel| p.r > 170 && p.g > 160 && p.b > 140;
        ui.set_current_title("Amber".into());
        let controls = band(180, 0);
        assert!(!band(260, 225).iter().any(bright));
        ui.set_current_title("The Lighthouse Beyond the Frozen Sea – Chronicles of the Northern Archipelago, Definitive Collector’s Edition".into());
        assert!(band(260, 225).iter().filter(|p| bright(p)).count() > 200);
        assert!(band(180, 0) == controls);
        ui.set_current_title("An unusually long game title ".repeat(20).into());
        assert!(!band(360, 270).iter().any(bright));
        assert!(band(260, 225).iter().any(bright));
        assert!(band(220, 187).iter().any(bright));
        ui.set_current_logo(sample_card(3).cover);
        ui.set_current_has_logo(true);
        let logo = band(360, 180);
        ui.set_current_title("Amber".into());
        assert!(band(360, 180) == logo);
        ui.set_current_has_logo(false);
    }
}

#[test]
fn both_titles_shade_only_the_text_on_bright_artwork() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().unwrap();
    ui.window().set_size(PhysicalSize::new(1280, 720));
    ui.set_library_empty(false);
    ui.set_cards(ModelRc::new(VecModel::from(vec![sample_card(0)])));
    let mut sky = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
    sky.make_mut_slice()
        .fill(slint::Rgb8Pixel::new(245, 245, 245));
    ui.set_current_hero(slint::Image::from_rgb8(sky));
    ui.set_current_has_hero(true);
    let background = snapshot(&ui);
    ui.set_current_title("Amber".into());
    let title = snapshot(&ui);
    let mut caption = 0;
    let mut brand = 0;
    for (i, (a, b)) in background
        .as_slice()
        .iter()
        .zip(title.as_slice())
        .enumerate()
    {
        if a.r.saturating_sub(b.r) < 12 {
            continue;
        }
        match (i % 1280, i / 1280) {
            (189..284, 190..235) => caption += 1,
            (24..165, 480..540) => brand += 1,
            point => panic!("unexpected shading at {point:?}"),
        }
    }
    assert!(caption > 20 && brand > 50);
}

#[test]
fn play_icon_and_label_keep_contrast_when_selection_changes() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().unwrap();
    ui.window().set_size(PhysicalSize::new(1280, 720));
    ui.set_library_empty(false);
    ui.set_cards(ModelRc::new(VecModel::from(vec![sample_card(0)])));
    snapshot(&ui);

    for dark in [true, false, true] {
        crate::stage::apply_play_accent(
            &ui,
            dark.then_some(arcana::wallpaper::IconAccent {
                bg: [38, 65, 98],
                hover_bg: [48, 75, 108],
                dark_text: false,
            }),
        );
        for delay in [0, 16, 46] {
            advance_ms(delay);
            let frame = ui.window().take_snapshot().unwrap();
            let rows = frame
                .as_slice()
                .chunks_exact(frame.width() as usize)
                .skip(559)
                .take(20);
            for (name, range) in [("icon", 48..78), ("label", 80..134)] {
                let pixels = rows.clone().flat_map(|row| &row[range.clone()]);
                let contrast =
                    pixels.clone().map(|p| p.r).max().unwrap() - pixels.map(|p| p.r).min().unwrap();
                assert!(
                    contrast > 100,
                    "{name} lost contrast on dark={dark} after {delay} ms"
                );
            }
        }
    }
}

#[test]
fn play_returns_to_the_bottom_only_after_browsing_stops() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().unwrap();
    ui.set_library_empty(false);
    ui.set_cards(ModelRc::new(VecModel::from(
        (0..4).map(sample_card).collect::<Vec<_>>(),
    )));
    let shots = || ModelRc::new(VecModel::from(vec![sample_card(1).cover]));
    for (w, h) in [(1280, 720), (1360, 800)] {
        ui.window().set_size(PhysicalSize::new(w, h));
        let controls = |frame: &slint::SharedPixelBuffer<slint::Rgba8Pixel>| {
            frame
                .as_slice()
                .chunks_exact(w as usize)
                .skip(h as usize - 350)
                .take(110)
                .flat_map(|row| row[32..160].iter().copied())
                .collect::<Vec<_>>()
        };
        let low = controls(&snapshot(&ui));
        ui.invoke_hold_controls_for_art();
        advance_ms(800);
        assert!(controls(&ui.window().take_snapshot().unwrap()) == low);
        ui.set_current_shots(shots());
        let high = controls(&snapshot(&ui));
        assert!(low != high);
        ui.invoke_hold_controls_for_art();
        ui.set_current_shots(ModelRc::default());
        advance_ms(16);
        advance_ms(2000);
        advance_ms(250);
        assert!(controls(&ui.window().take_snapshot().unwrap()) == high);
        ui.set_current_shots(shots());
        ui.set_shots_pending(false);
        advance_ms(16);
        ui.set_selected(1);
        ui.set_current_shots(ModelRc::default());
        advance_ms(16);
        for (index, delay) in [(2, 130), (3, 130), (2, 62), (1, 62)] {
            advance_ms(delay);
            ui.set_selected(index);
            if index == 3 {
                ui.set_current_shots(shots());
            } else {
                ui.set_current_shots(ModelRc::default());
            }
            advance_ms(0);
            assert!(controls(&ui.window().take_snapshot().unwrap()) == high);
        }
        advance_ms(200);
        advance_ms(300);
        assert!(controls(&ui.window().take_snapshot().unwrap()) == low);

        // Track the cream Play button across the full travel, including between endpoints.
        let play_y = || {
            let frame = ui.window().take_snapshot().unwrap();
            (h as usize - 350..h as usize - 50)
                .find(|&y| {
                    let px = frame.as_slice()[y * w as usize + 60];
                    px.r > 210 && px.g > 210 && px.b > 200
                })
                .expect("Play button")
        };
        let bottom = play_y();
        ui.set_current_shots(shots());
        assert!(controls(&snapshot(&ui)) == high);
        let top = play_y();
        assert!(top < bottom);
        ui.invoke_hold_controls_for_art();
        ui.set_current_shots(ModelRc::default());
        advance_ms(16);
        advance_ms(800);
        assert!(controls(&ui.window().take_snapshot().unwrap()) == high);
        ui.set_shots_pending(false);
        ui.invoke_transition_hero(Default::default(), Default::default(), false);
        advance_ms(16);
        advance_ms(60);
        let y = play_y();
        let fade = ui.get_hero_fade();
        assert!(
            top < y && y < bottom,
            "{top} -> {y} -> {bottom}, fade {fade}"
        );
        let expected = top as f32 + (bottom - top) as f32 * fade;
        assert!(
            (y as f32 - expected).abs() <= 2.0,
            "button {y}, expected {expected} at fade {fade}"
        );
        advance_ms(300);
        assert!(controls(&ui.window().take_snapshot().unwrap()) == low);
    }
}

#[test]
fn changelog_waits_for_a_visible_shelf_and_opens_once() {
    if !crate::test_home::isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    crate::art_panel::attach(&ui, &state);
    ui.window().set_size(PhysicalSize::new(1280, 720));
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_app_version(env!("CARGO_PKG_VERSION").into());
    let marker = arcana::paths::data_dir().join("changelog-version");
    std::fs::write(&marker, "0.1.0").unwrap();
    state.ui_mut().changelog_pending = crate::updates::changelog_pending(true);
    let show = || crate::updates::show_pending_changelog(&ui, &state);
    show();
    assert!(!ui.get_history_open());
    state.ui_mut().onboarding.active = true;
    ui.show().unwrap();
    show();
    assert!(!ui.get_history_open());
    state.ui_mut().onboarding.active = false;
    ui.set_mode(AppMode::Launching);
    show();
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "0.1.0");
    ui.set_mode(AppMode::Shelf);
    show();
    assert_eq!(ui.get_mode(), AppMode::About);
    assert!(ui.get_history_open());
    assert!(!crate::updates::changelog_pending(true));
    snapshot(&ui);
    crate::gamepad::apply_pad(&ui.as_weak(), &state, crate::gamepad::PadAction::Back);
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    show();
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    ui.hide().unwrap();
}

#[test]
fn about_opens_with_and_without_the_clock_and_closes_on_return() {
    use crate::gamepad::{apply_pad, PadAction};
    if !crate::test_home::isolated() {
        return;
    }
    let (ui, state) = super::persistence::fixture();
    crate::art_panel::attach(&ui, &state);
    super::attach(&ui, &state);
    let window = ui.window();
    window.set_size(PhysicalSize::new(1280, 720));
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_app_version(env!("CARGO_PKG_VERSION").into());
    ui.set_current_clock("21:30".into());
    let releases = std::rc::Rc::new(std::cell::Cell::new(0));
    let history = std::rc::Rc::new(std::cell::Cell::new(false));
    let opened = history.clone();
    ui.on_open_history(move || opened.set(true));
    let mut versions = std::fs::read_dir("changelog")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| semver::Version::parse(path.file_stem().unwrap().to_str().unwrap()).unwrap())
        .collect::<Vec<_>>();
    versions.sort();
    let oldest = versions[versions.len().saturating_sub(10)].to_string();
    let seen = releases.clone();
    ui.on_open_release(move |version| {
        assert_eq!(version.as_str(), oldest);
        seen.set(seen.get() + 1);
    });
    let project = std::rc::Rc::new(std::cell::Cell::new(None));
    let destination = project.clone();
    ui.on_open_project(move |issues| destination.set(Some(issues)));
    let click = |position| {
        window.dispatch_event(WindowEvent::PointerMoved { position });
        window.dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });
        window.dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });
    };
    let checks = std::rc::Rc::new(std::cell::Cell::new(0));
    let checked = checks.clone();
    ui.on_check_update(move || checked.set(checked.get() + 1));
    let updates = std::rc::Rc::new(std::cell::Cell::new(0));
    let opened = updates.clone();
    ui.on_open_update(move || opened.set(opened.get() + 1));
    assert!(ui.invoke_open_installed_notes());
    snapshot(&ui);
    click(LogicalPosition::new(900., 608.));
    assert_eq!(ui.get_mode(), AppMode::Shelf);
    for (empty, x) in [(true, 1192.), (false, 1112.)] {
        ui.set_library_empty(empty);
        slint::select_bundled_translation(if empty { "fr" } else { "en" }).unwrap();
        snapshot(&ui);
        click(LogicalPosition::new(x, 30.));
        assert_eq!(ui.get_mode(), AppMode::About);
        let idle = snapshot(&ui);
        for phase in [
            "busy",
            "failed",
            "current",
            "available",
            "cached",
            "failed-cached",
        ] {
            let failed = matches!(phase, "failed" | "failed-cached");
            let verified = matches!(phase, "current" | "available");
            let has_version = matches!(phase, "available" | "cached" | "failed-cached");
            let offer = has_version && !failed;
            ui.set_update_busy(phase == "busy");
            ui.set_update_failed(failed);
            ui.set_update_checked(verified);
            ui.set_update_version(if has_version { "0.2.0" } else { "" }.into());
            let frame = snapshot(&ui);
            let before = checks.get();
            let opened = updates.get();
            click(LogicalPosition::new(680., 395.));
            assert_eq!(checks.get() - before, i32::from(!offer && phase != "busy"));
            assert_eq!(updates.get() - opened, i32::from(offer));
            advance_ms(3000);
            assert_eq!(ui.get_update_failed(), failed);
            assert_eq!(ui.get_update_checked(), verified);
            advance_ms(2200);
            assert!(!ui.get_update_failed());
            assert_eq!(ui.get_update_checked(), phase == "available");
            assert_eq!(ui.get_update_busy(), phase == "busy");
            assert_eq!(!ui.get_update_version().is_empty(), has_version);
            if phase == "failed-cached" {
                snapshot(&ui);
                click(LogicalPosition::new(680., 395.));
                assert_eq!(updates.get(), opened + 1);
            }
            // The heading, description and credits stay put as the update card changes.
            for y in (130..350).chain(430..490) {
                let row = y * 1280 + 420..y * 1280 + 860;
                assert!(
                    frame.as_slice()[row.clone()] == idle.as_slice()[row],
                    "{phase} moved row {y}"
                );
            }
        }
        ui.set_update_version("".into());
        snapshot(&ui);
        let before = checks.get();
        click(LogicalPosition::new(680., 395.));
        assert_eq!(checks.get(), before + 1);
        // A retry gets a full five seconds, even if the first result was still visible.
        ui.set_update_failed(true);
        advance_ms(16);
        advance_ms(4000);
        ui.set_update_busy(true);
        ui.set_update_failed(false);
        advance_ms(100);
        ui.set_update_checked(true);
        ui.set_update_busy(false);
        advance_ms(16);
        advance_ms(2000);
        assert!(ui.get_update_checked());
        advance_ms(3100);
        assert!(!ui.get_update_checked());
        snapshot(&ui);
        click(LogicalPosition::new(570., 510.));
        assert_eq!(project.take(), Some(false));
        click(LogicalPosition::new(690., 510.));
        assert_eq!(project.take(), Some(true));
        // Reverse the transition before the incoming view has settled.
        click(LogicalPosition::new(690., 330.));
        advance_ms(16);
        advance_ms(60);
        window.take_snapshot().unwrap();
        assert!(ui.get_history_open());
        apply_pad(&ui.as_weak(), &state, PadAction::Back);
        assert!(!ui.get_history_open());
        assert_eq!(ui.get_mode(), AppMode::About);
        snapshot(&ui);
        apply_pad(&ui.as_weak(), &state, PadAction::Confirm);
        assert_eq!(ui.get_mode(), AppMode::Shelf);
        snapshot(&ui);
        click(LogicalPosition::new(x, 30.));
        assert_eq!(ui.get_mode(), AppMode::About);
        let about = snapshot(&ui);
        click(LogicalPosition::new(690., 330.));
        ui.set_show_focus(true);
        advance_ms(16);
        advance_ms(80);
        let opening = window.take_snapshot().unwrap();
        let latest = snapshot(&ui);
        assert!(ui.get_history_open());
        assert!(opening.as_slice() != about.as_slice());
        assert!(opening.as_slice() != latest.as_slice());
        if versions.len() > 1 {
            crate::gamepad::send_key(&ui, slint::platform::Key::LeftArrow);
            advance_ms(16);
            advance_ms(60);
            let sliding = window.take_snapshot().unwrap();
            assert!(sliding.as_slice() != latest.as_slice());
            crate::gamepad::send_key(&ui, slint::platform::Key::RightArrow);
            let restored = snapshot(&ui);
            assert!(restored.as_slice() == latest.as_slice());
            click(LogicalPosition::new(500., 600.));
            assert!(!history.take());
        }
        for _ in 0..10 {
            crate::gamepad::send_key(&ui, slint::platform::Key::LeftArrow);
        }
        let top = snapshot(&ui);
        window.dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::PageDown.into(),
        });
        window.dispatch_event(WindowEvent::KeyReleased {
            text: slint::platform::Key::PageDown.into(),
        });
        let bottom = snapshot(&ui);
        let changed = |start: usize, end: usize| {
            (start..end).any(|y| {
                let row = y * 1280 + 338..y * 1280 + 932;
                top.as_slice()[row.clone()] != bottom.as_slice()[row]
            })
        };
        assert!(!changed(90, 185), "the changelog header moved");
        assert!(changed(200, 550), "Page Down did not scroll the notes");
        assert!(!changed(580, 640), "the changelog footer moved");
        click(LogicalPosition::new(500., 600.));
        assert!(history.take());
        let before = releases.get();
        click(LogicalPosition::new(680., 151.));
        assert_eq!(releases.get(), before + 1);
        if empty {
            crate::gamepad::send_key(&ui, slint::platform::Key::Escape);
        } else {
            click(LogicalPosition::new(900., 608.));
        }
        assert!(!ui.get_history_open());
        assert_eq!(ui.get_mode(), AppMode::About);
        advance_ms(16);
        advance_ms(70);
        let returning = window.take_snapshot().unwrap();
        let returned = snapshot(&ui);
        assert!(returning.as_slice() != returned.as_slice());
        window.dispatch_event(WindowEvent::KeyPressed {
            text: slint::platform::Key::Return.into(),
        });
        window.dispatch_event(WindowEvent::KeyReleased {
            text: slint::platform::Key::Return.into(),
        });
        assert_eq!(ui.get_mode(), AppMode::Shelf);
    }
}
