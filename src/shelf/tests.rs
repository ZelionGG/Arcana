use std::cell::RefCell;

use super::*;
use crate::discover_tools;
use crate::stage::quantize_viewport;
use crate::{ArtBridge, ArtItem, LaunchBridge, SettingsBridge, SheetBridge};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{LogicalPosition, PhysicalSize};
use std::time::{SystemTime, UNIX_EPOCH};

thread_local! {
    static MOCK_MS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static TEST_WIN: RefCell<Option<std::rc::Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

struct TestPlatform;

impl slint::platform::Platform for TestPlatform {
    fn create_window_adapter(
        &self,
    ) -> Result<std::rc::Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        let win = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        win.set_size(PhysicalSize::new(1360, 800));
        TEST_WIN.with(|slot| *slot.borrow_mut() = Some(win.clone()));
        Ok(win)
    }

    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(MOCK_MS.with(|ms| ms.get()))
    }
}

fn advance_ms(ms: u64) {
    MOCK_MS.with(|slot| slot.set(slot.get() + ms));
    slint::platform::update_timers_and_animations();
}

fn sample_card(idx: usize) -> GameCard {
    let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
    let color = if idx == 0 {
        slint::Rgb8Pixel::new(200, 30, 30)
    } else if idx == 3 {
        slint::Rgb8Pixel::new(30, 60, 210)
    } else {
        slint::Rgb8Pixel::new(30, 50, 90)
    };
    for px in buf.make_mut_slice() {
        *px = color;
    }
    GameCard {
        id: format!("game-{idx}").into(),
        title: format!("Sample {idx}").into(),
        initial: "S".into(),
        initial_len: 1,
        cover: slint::Image::from_rgb8(buf),
        has_cover: true,
        locked: false,
        running: false,
        favorite: false,
        loading: false,
        store_badge: StoreBadge::None,
    }
}

#[test]
fn sticky_tile_rail_scrolls_clamps_and_resets_cleanly() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().expect("window");
    ui.window().set_size(PhysicalSize::new(1360, 800));

    let cards: Vec<GameCard> = (0..18).map(sample_card).collect();
    ui.set_cards(ModelRc::new(VecModel::from(cards)));
    ui.set_selected(0);

    let selected_seen = std::rc::Rc::new(std::cell::Cell::new(0i32));
    let seen_clone = selected_seen.clone();
    let ui_weak = ui.as_weak();
    ui.on_select(move |idx| {
        seen_clone.set(idx);
        if let Some(w) = ui_weak.upgrade() {
            w.set_selected(idx);
        }
    });

    // 1. Outside the tile row (hero area & `+` button): wheel does nothing.
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(500.0, 460.0),
        delta_x: 0.0,
        delta_y: -60.0,
    });
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(60.0, 120.0),
        delta_x: 0.0,
        delta_y: -60.0,
    });
    assert_eq!(ui.get_scroll_target(), 0.0);

    // 2. Vertical wheel on the rail advances scroll-target by one tile stride (`136px`)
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

    // 3. Horizontal touchpad delta also scrolls smoothly along dominant axis.
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: rail_pos,
        delta_x: -25.0,
        delta_y: 0.0,
    });
    assert_eq!(ui.get_scroll_target(), -302.0);

    // 4. Disabled while a modal is open (`mode != 0`).
    ui.set_mode(AppMode::Options);
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: rail_pos,
        delta_x: 0.0,
        delta_y: -60.0,
    });
    assert_eq!(ui.get_scroll_target(), -302.0);
    ui.set_mode(AppMode::Shelf);

    // 5. Clamping at right end (`min-scroll`) and at `0` when `selected == 0`.
    for _ in 0..30 {
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: 0.0,
            delta_y: -60.0,
        });
    }
    // 17 neighbor tiles -> right_extent = 16 * 136 + 120 = 2296, rail_span = 1360 - 336 - 32 = 992 -> min = -1304
    assert_eq!(ui.get_scroll_target(), -1304.0);

    for _ in 0..30 {
        ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position: rail_pos,
            delta_x: 0.0,
            delta_y: 60.0,
        });
    }
    assert_eq!(ui.get_scroll_target(), 0.0);

    // 6. When `selected = 4`, scrolling up reaches earlier tiles up to `4 * 136 = +544`.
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

    // 7. Clicking the leftmost scrolled-in neighbor (`index = 0`, now at `x = 336..456`)
    // selects it and resets `scroll-target` to 0.
    let click_pos = LogicalPosition::new(380.0, 120.0);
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

    // 8. Hovering a rail tile (`index = 2`, rest top y = 68) zooms it outward by 5px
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
    let rest_px = fb[64 * 1360 + 532];
    assert!(
        rest_px.r < 30 && rest_px.g < 30 && rest_px.b < 30,
        "expected dark bg at rest, got {rest_px:?}"
    );

    // Verify `CardFace` rounded corners (`radius: 14px`) actually clip the cover at `(x+1, y+1)`!
    let active_corner = fb[75 * 1360 + 175];
    let active_center = fb[144 * 1360 + 244];
    assert!(
        active_corner.r < 80 && active_center.r > 180,
        "active tile corner must be rounded/clipped, got corner={active_corner:?} center={active_center:?}"
    );
    let rail_corner = fb[69 * 1360 + 337];
    let rail_center = fb[128 * 1360 + 396];
    assert!(
        rail_corner.b < 45 && rail_center.b > 75,
        "rail tile corner must be rounded/clipped, got corner={rail_corner:?} center={rail_center:?}"
    );

    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(532.0, 120.0),
    });
    advance_ms(200);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let hover_px = fb[64 * 1360 + 532];
    assert!(
        hover_px.r > 180 && hover_px.g > 175 && hover_px.b > 165,
        "expected bright zoomed highlight border above opaque cover, got {hover_px:?}"
    );

    // 9. Changing `selected` triggers a 220ms crossfade over the previous cover (no dark flash)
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
    let start_active = fb[144 * 1360 + 244];
    advance_ms(20);
    let mid = ui.get_active_fade();
    assert!(
        mid > 0.1 && mid < 0.85,
        "expected mid-fade at 20ms, got {mid}"
    );
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let center_active = fb[144 * 1360 + 244];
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

    // 10. Hero background artwork also crossfades smoothly (`280ms`) without dark dip.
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

    // 11. Top-left gear button (`x = 32..64, y = 14..46`) opens Global Settings (`mode == 4`).
    let ui_weak_settings = ui.as_weak();
    ui.on_request_settings(move || {
        if let Some(w) = ui_weak_settings.upgrade() {
            w.set_mode(AppMode::Settings);
        }
    });
    let gear_pos = LogicalPosition::new(48.0, 30.0);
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

    // 12. Right-side Visuals panel (`mode == 5`) and Add-Game draft stage (`mode == 2`)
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

    // 13. Keyboard shortcut `V` opens Visuals (`mode == 5`), typing inside the search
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

    // 14. Rail overflow arrows (`‹` / `›`), 32px right-margin clip, and edge-tile softening.
    ui.set_selected(3);
    advance_ms(400);
    // At rest (`scroll = 0`) with games before the selection, `‹` stays shown.
    assert!(ui.get_show_rail_left());
    assert!(ui.get_show_rail_right());

    // Clicking `‹` reveals the three tiles before the selection (`3 * 136px`).
    let left_arrow = LogicalPosition::new(360.0, 128.0);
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
    // Full 7th rail tile (`x = 1200, y = 165`) stays 100% opaque (`r == 30, g == 50`),
    // whereas the clipped 8th tile (`x = 1305, y = 165`) blends smoothly with the magenta hero.
    let full_tile_px = fb[165 * 1360 + 1200];
    let soft_edge_px = fb[165 * 1360 + 1305];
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
    // First rail tile (`x = 336..456, y = 68..188`), inside its transparent cutout margin at `(352, 165)`:
    // must be dark `#19191b` (`~25, 25, 27`), NOT magenta hero (`160, 25, 180`).
    let cutout_bg_px = fb[165 * 1360 + 352];
    assert!(
        cutout_bg_px.r < 35 && cutout_bg_px.g < 35 && cutout_bg_px.b < 40,
        "cutout icon tile must keep dark #19191b card background, got {cutout_bg_px:?}"
    );

    // Restore 18 cards for arrow click & clamping checks.
    let restored_cards: Vec<GameCard> = (0..18).map(sample_card).collect();
    ui.set_cards(ModelRc::new(VecModel::from(restored_cards)));
    ui.set_selected(0);
    advance_ms(300);

    // Clicking `›` (`x = 1308, y = 128`) scrolls right by 3 tiles (`-408px`) without changing `selected`,
    // and reveals `‹`.
    let right_arrow = LogicalPosition::new(1308.0, 128.0);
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

    // Clicking `‹` (`x = 360, y = 128`) returns to `0px` and hides `‹` again.
    let left_arrow = LogicalPosition::new(360.0, 128.0);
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

    // 15. Launch screen (`mode == 6`), Escape cancel, Stop confirm cancel, and window focus tracking.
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

    // 16. Multi-char monograms, `current-logo-pending` anti-flash, and translucent Artwork panel.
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
fn white_hero_keeps_a_bright_center_and_buckets_the_viewport() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().expect("window");
    ui.window().set_size(PhysicalSize::new(1360, 800));
    ui.set_mode(AppMode::Shelf);
    let mut white_hero = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
    for px in white_hero.make_mut_slice() {
        *px = slint::Rgb8Pixel::new(255, 255, 255);
    }
    ui.set_current_hero(slint::Image::from_rgb8(white_hero.clone()));
    ui.set_current_blurred_hero(slint::Image::from_rgb8(white_hero));
    ui.set_current_has_hero(true);
    ui.set_current_title("A".into());

    let resize_hits = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let resize_hits_c = resize_hits.clone();
    ui.on_viewport_resized(move || {
        resize_hits_c.set(resize_hits_c.get() + 1);
    });

    advance_ms(16);
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let focal_px = fb[352 * 1360 + 870];
    let rail_title_band_px = fb[205 * 1360 + 760];
    let bottom_left_bg_px = fb[745 * 1360 + 240];
    let corner_px = fb[8 * 1360 + 1352];
    assert!(
        focal_px.r > 245 && focal_px.g > 245 && focal_px.b > 245,
        "expected center-right focal hero to stay bright, got {focal_px:?}"
    );
    assert!(
        rail_title_band_px.r < 215,
        "expected top scrim to dim y=205 rail-title band, got {rail_title_band_px:?}"
    );
    assert!(
        bottom_left_bg_px.r < 110,
        "expected bottom-left reading pocket to dim white hero strongly, got {bottom_left_bg_px:?}"
    );
    assert!(
        corner_px.r < 120,
        "expected top-right corner dimmed by vignette + top scrim, got {corner_px:?}"
    );

    assert_eq!(quantize_viewport(1360, 800, 1.0), (1440, 800, 100));
    assert_eq!(quantize_viewport(1380, 800, 1.0), (1440, 800, 100));
    assert_eq!(quantize_viewport(3840, 2160, 1.0), (3840, 2160, 100));
    ui.window().set_size(PhysicalSize::new(3840, 2160));
    advance_ms(16);
    assert!(
        resize_hits.get() >= 1,
        "expected viewport-resized callback on F11 / window size change"
    );
    assert_eq!(window_viewport_bucket(&ui), (3840, 2160, 100));
}

#[test]
fn filter_bar_overflow_scrolls_drags_and_reveals_active_chip() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().expect("window");
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));

    ui.window().set_size(PhysicalSize::new(1360, 800));
    ui.set_cards(ModelRc::new(VecModel::from(
        (0..6).map(sample_card).collect::<Vec<_>>(),
    )));
    ui.set_current_clock("21:30".into());

    let picked = std::rc::Rc::new(std::cell::Cell::new(-1i32));
    let picked_c = picked.clone();
    let ui_weak = ui.as_weak();
    ui.on_pick_filter(move |idx| {
        picked_c.set(idx);
        if let Some(w) = ui_weak.upgrade() {
            w.set_filter_index(idx);
        }
    });

    let mut wide_fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    let mut redraw_wide = |sw: &MinimalSoftwareWindow| {
        advance_ms(16);
        sw.draw_if_needed(|r| {
            r.render(&mut wide_fb, 1360);
        });
    };

    // 1. Default chips fit in the centered band at 1360px, and the field stays at 220px.
    redraw_wide(&sw);
    assert_eq!(ui.get_search_field_width(), 220.0);
    assert_eq!(ui.get_clamped_filter_scroll(), 0.0);
    assert!(!ui.get_show_filter_left());
    assert!(!ui.get_show_filter_right());

    // The field shrinks linearly from 220px at 1360 down to 140px at 960, and stays at 140 below that.
    ui.window().set_size(PhysicalSize::new(1160, 800));
    redraw_wide(&sw);
    assert_eq!(ui.get_search_field_width(), 180.0);
    ui.window().set_size(PhysicalSize::new(960, 800));
    redraw_wide(&sw);
    assert_eq!(ui.get_search_field_width(), 140.0);
    ui.window().set_size(PhysicalSize::new(760, 800));
    redraw_wide(&sw);
    assert_eq!(ui.get_search_field_width(), 140.0);

    // 2. At the minimum width, extra categories overflow on the right only at the start.
    ui.window().set_size(PhysicalSize::new(960, 800));
    ui.set_extra_filters(ModelRc::new(VecModel::from(
        (0..10)
            .map(|i| SharedString::from(format!("Category {i}")))
            .collect::<Vec<_>>(),
    )));
    let mut narrow_fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 960 * 800];
    let mut redraw_narrow = |sw: &MinimalSoftwareWindow| {
        advance_ms(16);
        sw.draw_if_needed(|r| {
            r.render(&mut narrow_fb, 960);
        });
    };
    redraw_narrow(&sw);
    assert_eq!(ui.get_clamped_filter_scroll(), 0.0);
    assert!(!ui.get_show_filter_left());
    assert!(ui.get_show_filter_right());

    // 3. Wheel outside both bars moves neither filters nor game row.
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(480.0, 460.0),
        delta_x: 0.0,
        delta_y: -80.0,
    });
    redraw_narrow(&sw);
    assert_eq!(ui.get_clamped_filter_scroll(), 0.0);
    assert_eq!(ui.get_scroll_target(), 0.0);

    // 4. Wheel on the chip bar scrolls chips, shows left fade, leaves game row untouched.
    let chip_pos = LogicalPosition::new(480.0, 28.0);
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: chip_pos,
        delta_x: 0.0,
        delta_y: -80.0,
    });
    redraw_narrow(&sw);
    let after_wheel = ui.get_clamped_filter_scroll();
    assert!(
        (after_wheel - 80.0).abs() < 1.0,
        "expected chip bar wheel to advance by 80px, got {after_wheel}"
    );
    assert!(ui.get_show_filter_left());
    assert_eq!(ui.get_scroll_target(), 0.0);

    // 5. Wheel on the game shelf moves only the game row, not the chip bar.
    ui.window().dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(480.0, 120.0),
        delta_x: 0.0,
        delta_y: -60.0,
    });
    redraw_narrow(&sw);
    // At 960px the six-card rail only has 72px of travel, so one notch clamps there.
    assert_eq!(ui.get_scroll_target(), -72.0);
    assert!((ui.get_clamped_filter_scroll() - after_wheel).abs() < 0.5);

    // 6. Dragging on the chip bar scrolls without clicking a chip.
    picked.set(-1);
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(520.0, 28.0),
    });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: LogicalPosition::new(520.0, 28.0),
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(450.0, 28.0),
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(450.0, 28.0),
        button: PointerEventButton::Left,
    });
    redraw_narrow(&sw);
    let after_drag = ui.get_clamped_filter_scroll();
    assert!(
        after_drag > after_wheel + 40.0,
        "expected drag left to scroll further right: {after_wheel} -> {after_drag}"
    );
    assert_eq!(picked.get(), -1, "drag release must not click a chip");

    // 7. Selecting the last filter brings it completely into view (right fade gone);
    //    selecting filter 0 brings the start back (left fade gone).
    ui.set_filter_index(14);
    redraw_narrow(&sw);
    assert!(ui.get_show_filter_left());
    assert!(!ui.get_show_filter_right());

    ui.set_filter_index(0);
    redraw_narrow(&sw);
    assert_eq!(ui.get_clamped_filter_scroll(), 0.0);
    assert!(!ui.get_show_filter_left());

    // 8. Short press on a visible chip still clicks it.
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(330.0, 28.0),
    });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: LogicalPosition::new(330.0, 28.0),
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(330.0, 28.0),
        button: PointerEventButton::Left,
    });
    redraw_narrow(&sw);
    assert!(picked.get() >= 0, "short press should click a chip");

    // 9. Opening search keeps the category band where it is.
    ui.set_filter_index(6);
    redraw_narrow(&sw);
    let before_search = ui.get_clamped_filter_scroll();
    let field_before = ui.get_search_field_width();
    ui.set_search_open(true);
    redraw_narrow(&sw);
    redraw_narrow(&sw);
    assert!(
        (ui.get_clamped_filter_scroll() - before_search).abs() < 0.5,
        "opening search should keep the category scroll ({before_search} -> {})",
        ui.get_clamped_filter_scroll()
    );
    assert_eq!(ui.get_search_field_width(), field_before);

    // 10. Edge chevrons scroll the cut chip into view and do not change the category.
    ui.set_search_open(false);
    ui.set_filter_index(0);
    redraw_narrow(&sw);
    assert_eq!(ui.get_filter_index(), 0);
    assert_eq!(ui.get_clamped_filter_scroll(), 0.0);
    assert!(ui.get_show_filter_right());
    picked.set(-1);
    let right_x = ui.get_filter_nudge_right_x();
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(right_x, 30.0),
    });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: LogicalPosition::new(right_x, 30.0),
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(right_x, 30.0),
        button: PointerEventButton::Left,
    });
    redraw_narrow(&sw);
    let after_right = ui.get_clamped_filter_scroll();
    assert!(
        after_right > 8.0,
        "right chevron should bring the cut chip into view, got {after_right}"
    );
    assert_eq!(ui.get_filter_index(), 0);
    assert_eq!(picked.get(), -1, "chevron click must not select a chip");
    assert!(ui.get_show_filter_left());
    let left_x = ui.get_filter_nudge_left_x();
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(left_x, 30.0),
    });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: LogicalPosition::new(left_x, 30.0),
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: LogicalPosition::new(left_x, 30.0),
        button: PointerEventButton::Left,
    });
    redraw_narrow(&sw);
    let after_left = ui.get_clamped_filter_scroll();
    assert!(
        after_left < after_right - 0.5,
        "left chevron should scroll back toward the start: {after_right} -> {after_left}"
    );
    assert_eq!(ui.get_filter_index(), 0);
}

fn paint_shelf() {
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
}

fn card_ids(ui: &MainWindow) -> Vec<String> {
    let cards = ui.get_cards();
    (0..cards.row_count())
        .filter_map(|row| cards.row_data(row).map(|card| card.id.to_string()))
        .collect()
}

fn shelf_rows(ui: &MainWindow) -> Vec<(String, bool)> {
    let shelf = ui.get_shelf();
    (0..shelf.row_count())
        .filter_map(|row| {
            shelf
                .row_data(row)
                .map(|tile| (tile.card.id.to_string(), tile.leaving))
        })
        .collect()
}

fn row_game(id: &str, title: &str, favorite: bool, category: &str) -> arcana::model::Game {
    arcana::model::Game {
        id: id.into(),
        title: title.into(),
        kind: arcana::model::GameKind::Umu,
        path: String::new(),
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
        favorite,
        categories: if category.is_empty() {
            Vec::new()
        } else {
            vec![category.into()]
        },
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

#[test]
fn row_fade_keeps_departed_tiles_until_the_fade_ends() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().expect("window");
    ui.window().set_size(PhysicalSize::new(1360, 800));
    let library_path = std::env::temp_dir().join(format!(
        "arcana-row-fade-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    let state = AppState::new(
        UiState::default(),
        SharedState {
            saved_library: arcana::model::Library::empty(),
            library_path: library_path.clone(),
            settings_path: library_path.with_extension("settings.json"),
            settings: arcana::model::AppSettings::default(),
            attempted_auto: HashSet::new(),
            loading_art: HashSet::new(),
            library: arcana::model::Library {
                version: 1,
                games: vec![
                    row_game("amber", "Amber", false, ""),
                    row_game("bolt", "Bolt", true, ""),
                    row_game("cedar", "Cedar", true, "Shooter"),
                    row_game("dune", "Dune", true, ""),
                ],
            },
            live: HashMap::new(),
            steam_client: None,
            launching: None,
            protons: Vec::new(),
            tools: discover_tools(),
            lang: "en",
            loader: DetailLoader::new(),
            vis_async: VisualsAsync::new(),
            install: None,
            proton_cancel: None,
        },
    );

    publish(&ui, &state);
    paint_shelf();
    advance_ms(0);
    assert!(!ui.get_row_slide(), "the first row appears at once");
    assert_eq!(card_ids(&ui), vec!["amber", "bolt", "cedar", "dune"]);

    publish(&ui, &state);
    paint_shelf();
    advance_ms(0);
    assert!(!ui.get_row_slide());
    assert!(
        shelf_rows(&ui).iter().all(|(_, leaving)| !leaving),
        "a refresh that keeps the same order marks no tile as leaving: {:?}",
        shelf_rows(&ui)
    );

    ui.set_probe_id("cedar".into());
    apply_search(&ui, &state, "a");
    assert_eq!(card_ids(&ui), vec!["amber", "cedar"]);
    assert_eq!(ui.get_selected(), 0);
    assert!(ui.get_row_slide());
    let departing = shelf_rows(&ui);
    assert!(
        departing
            .iter()
            .any(|(id, leaving)| id == "dune" && *leaving),
        "dune stays on the shelf while it fades, got {departing:?}"
    );
    assert!(
        departing
            .iter()
            .any(|(id, leaving)| id == "bolt" && *leaving),
        "bolt stays on the shelf while it fades, got {departing:?}"
    );
    assert!(departing
        .iter()
        .any(|(id, leaving)| id == "cedar" && !*leaving));

    paint_shelf();
    advance_ms(0);
    advance_ms(32);
    let cedar_x = ui.get_probe_x();
    assert!(
        cedar_x > 16.0 && cedar_x < 130.0,
        "cedar should be sliding toward its new place, got {cedar_x}"
    );
    ui.set_probe_id("dune".into());
    advance_ms(16);
    let mid = ui.get_probe_presence();
    assert!(
        mid > 0.05 && mid < 0.95,
        "dune should still be fading, got {mid}"
    );

    apply_search(&ui, &state, "d");
    assert_eq!(card_ids(&ui), vec!["cedar", "dune"]);
    assert_eq!(selected_card_id(&ui), "cedar");
    assert!(
        shelf_rows(&ui)
            .iter()
            .any(|(id, leaving)| id == "dune" && !*leaving),
        "dune comes back before the fade finishes: {:?}",
        shelf_rows(&ui)
    );
    paint_shelf();
    advance_ms(0);
    let returned = ui.get_probe_presence();
    assert!(
        returned > 0.02 && returned < 0.98,
        "dune should resume from its current opacity, got {returned} after {mid}"
    );

    advance_ms(240);
    paint_shelf();
    assert!(!ui.get_row_slide(), "the shelf rests once the fade is over");
    assert!(
        shelf_rows(&ui).iter().all(|(_, leaving)| !leaving),
        "departed tiles are gone after the fade: {:?}",
        shelf_rows(&ui)
    );

    apply_search(&ui, &state, "");
    advance_ms(240);
    paint_shelf();
    assert_eq!(selected_card_id(&ui), "cedar");
    apply_filter(&ui, &state, 5);
    assert_eq!(selected_card_id(&ui), "cedar");
    apply_filter(&ui, &state, 4);
    assert_eq!(selected_card_id(&ui), "amber");
    apply_filter(&ui, &state, 1);
    assert_eq!(selected_card_id(&ui), "bolt");
    toggle_favorite(&ui, &state);
    assert_eq!(
        selected_card_id(&ui),
        "cedar",
        "unfavoriting the selected game selects the next one, cards {:?}",
        card_ids(&ui)
    );

    apply_search(&ui, &state, "");
    advance_ms(240);
    paint_shelf();
    apply_search(&ui, &state, "zzz");
    assert!(card_ids(&ui).is_empty());
    assert!(ui.get_row_slide());
    paint_shelf();
    advance_ms(0);
    advance_ms(90);
    let hero = ui.get_hero_live();
    assert!(
        hero > 0.02 && hero < 0.98,
        "the selected cover fades out when nothing matches, got {hero}"
    );
    advance_ms(240);
    paint_shelf();
    assert!(
        ui.get_hero_live() < 0.02,
        "the selected cover is gone once the empty fade finishes"
    );
    let _ = std::fs::remove_file(&library_path);
}

#[test]
fn focus_chrome_uses_cream_instead_of_the_accent() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().expect("window");
    ui.window().set_size(PhysicalSize::new(1360, 800));
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    let cream = |px: slint::Rgb8Pixel| {
        px.r > 220
            && px.g > 210
            && px.b > 190
            && px.r as i16 >= px.g as i16
            && px.r as i16 - px.b as i16 > 8
    };

    ui.set_search_open(true);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let resting = fb[14 * 1360 + 222];
    assert!(
        !cream(resting),
        "an open field without the keyboard keeps its faint border, got {resting:?}"
    );

    let field = LogicalPosition::new(222.0, 30.0);
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position: field });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: field,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: field,
        button: PointerEventButton::Left,
    });
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    for (name, x, y) in [
        ("top", 222usize, 14usize),
        ("bottom", 222, 45),
        ("left", 112, 28),
        ("right", 331, 28),
    ] {
        let px = fb[y * 1360 + x];
        assert!(
            cream(px),
            "the {name} side of a focused field is cream, got {px:?}"
        );
    }
    let inside = fb[30 * 1360 + 222];
    assert!(
        !cream(inside),
        "the field fill stays dark inside the border, got {inside:?}"
    );

    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "z".into() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: "z".into() });
    assert_eq!(ui.get_search_text().as_str(), "z");
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let clear_mark = (16..44).any(|y| {
        (290..328).any(|x| {
            let px = fb[y * 1360 + x];
            px.r > 180 && px.g > 170 && px.b > 160
        })
    });
    assert!(clear_mark, "a focused field with text keeps its clear mark");

    ui.set_search_open(false);
    ui.set_protons(ModelRc::new(VecModel::from(vec![
        "Alpha".into(),
        "Beta".into(),
    ])));
    ui.set_mode(AppMode::Options);
    ui.global::<SheetBridge>().set_edit_proton_custom(true);
    ui.global::<SheetBridge>().set_edit_gamemode(true);
    // The options sheet slides in over 280ms. Wait until it is still, or the
    // moving Save button is counted as a switch change.
    advance_ms(300);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let switched_on = fb.clone();
    ui.global::<SheetBridge>().set_edit_gamemode(false);
    advance_ms(200);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let mut lost = 0usize;
    for (on, off) in switched_on.iter().zip(fb.iter()) {
        if cream(*on) && !cream(*off) {
            lost += 1;
        }
    }
    assert!(
        (200..1200).contains(&lost),
        "a switch that is on is a cream pill, cream pixels lost when it turns off: {lost}"
    );

    let mut rail_top = 800usize;
    let mut rail_bottom = 0usize;
    let mut rail_left = 1360usize;
    let mut rail_right = 0usize;
    for y in 0..800 {
        for x in 0..1360 {
            if cream(switched_on[y * 1360 + x]) && !cream(fb[y * 1360 + x]) {
                rail_top = rail_top.min(y);
                rail_bottom = rail_bottom.max(y);
                rail_left = rail_left.min(x);
                rail_right = rail_right.max(x);
            }
        }
    }
    let rail_width = rail_right.saturating_sub(rail_left);
    assert!(
        rail_width < 56,
        "the rail stays a short pill, width {rail_width}"
    );
    let knob_inside = (rail_top..=rail_bottom).any(|y| {
        (rail_left..=rail_right).any(|x| {
            let px = switched_on[y * 1360 + x];
            px.r < 50 && px.g < 50 && px.b < 50
        })
    });
    assert!(knob_inside, "the dark knob stays inside the cream rail");
    // The proton list sits one group above the GameMode row: a 40px row, 6px, a 40px field, then 16px.
    let menu = LogicalPosition::new(rail_left as f32 + 40.0, rail_top as f32 - 46.0);
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position: menu });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: menu,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: menu,
        button: PointerEventButton::Left,
    });
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let menu_cream = (0..800).any(|y| {
        (0..1360).any(|x| {
            let px = fb[y * 1360 + x];
            cream(px) && !cream(switched_on[y * 1360 + x])
        })
    });
    assert!(
        menu_cream,
        "the proton menu takes a cream contour when it has the keyboard, click {menu:?} rail {rail_left},{rail_top}"
    );
    assert_eq!(ui.global::<SheetBridge>().get_edit_proton_index(), 0);
}

#[test]
fn tile_marks_split_the_corners() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().expect("window");
    ui.window().set_size(PhysicalSize::new(1360, 800));
    let mut card = sample_card(0);
    card.running = true;
    card.favorite = true;
    ui.set_cards(ModelRc::new(VecModel::from(vec![card])));
    ui.set_selected(0);
    advance_ms(0);

    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let px = |x: usize, y: usize| fb[y * 1360 + x];

    // Focused CardFace is inset 6px in the 152px tile at (168, 68). Both discs are 22px at 8px.
    let live = px(295, 93);
    assert!(
        live.g > 180 && live.r < 120 && live.b < 180,
        "running dot sits in the top-right disc, got {live:?}"
    );
    let left = px(193, 93);
    assert!(
        left.g < 120,
        "the top-left disc is the heart, not the running dot, got {left:?}"
    );
    let heart = (82..104).any(|y| {
        (182..204).any(|x| {
            let pixel = px(x, y);
            pixel.r > 150 && pixel.g < 90 && pixel.b < 90
        })
    });
    assert!(heart, "the heart stays in the top-left disc");

    // The ring leaves the 22px disc (right edge 306) and is greenest a little way out.
    let rest = fb[93 * 1360 + 306];
    advance_ms(270);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let pulsed = fb[93 * 1360 + 306];
    let dot = fb[93 * 1360 + 295];
    assert!(
        pulsed.g > rest.g + 25 && pulsed.g > rest.b,
        "the outer ring pulses outward, rest {rest:?} pulsed {pulsed:?}"
    );
    assert!(
        dot.g > 180 && dot.r < 120,
        "the running dot stays put while the ring pulses, got {dot:?}"
    );
}

#[test]
fn hearts_fade_on_toggle_and_snap_on_selection() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().expect("window");
    ui.window().set_size(PhysicalSize::new(1360, 800));
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let mut off = sample_card(0);
    let other = sample_card(1);
    off.favorite = false;
    ui.set_cards(ModelRc::new(VecModel::from(vec![
        off.clone(),
        other.clone(),
    ])));
    ui.set_selected(0);
    advance_ms(0);

    let paint = |fb: &mut Vec<slint::Rgb8Pixel>| {
        sw.draw_if_needed(|renderer| {
            renderer.render(fb, 1360);
        });
    };
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    paint(&mut fb);
    let start = fb.clone();

    off.favorite = true;
    ui.set_cards(ModelRc::new(VecModel::from(vec![off, other])));
    ui.invoke_play_heart();
    advance_ms(80);
    paint(&mut fb);
    let mid = fb.clone();
    advance_ms(80);
    paint(&mut fb);
    let settled = fb.clone();

    let tile = glyph_in(&settled, 182, 204, 82, 104).expect("tile heart");
    let button = glyph_in(&settled, 200, 520, 560, 780).expect("stage heart");
    let start_tile = start[tile.1 * 1360 + tile.0];
    let mid_tile = mid[tile.1 * 1360 + tile.0];
    let end_tile = settled[tile.1 * 1360 + tile.0];
    assert!(
        mid_tile.g > start_tile.g + 8 && end_tile.g >= mid_tile.g,
        "tile heart fades in, start {start_tile:?} mid {mid_tile:?} end {end_tile:?}"
    );
    let start_button = start[button.1 * 1360 + button.0];
    let mid_button = mid[button.1 * 1360 + button.0];
    let end_button = settled[button.1 * 1360 + button.0];
    assert!(
        mid_button.g + 40 < start_button.g && end_button.g <= mid_button.g && end_button.r > 160,
        "stage heart fills in, start {start_button:?} mid {mid_button:?} end {end_button:?}"
    );

    ui.set_selected(1);
    advance_ms(0);
    paint(&mut fb);
    let snapped_button = fb[button.1 * 1360 + button.0];
    assert!(
        snapped_button.g > 150,
        "changing games snaps the stage heart, got {snapped_button:?}"
    );
    advance_ms(240);
    paint(&mut fb);
    let snapped_tile = fb[tile.1 * 1360 + tile.0];
    assert!(
        snapped_tile.r < 80 && snapped_tile.b > 70,
        "the next game's tile shows its own heart state, got {snapped_tile:?}"
    );
}

#[test]
fn f_key_toggles_the_favorite() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().expect("window");
    ui.window().set_size(PhysicalSize::new(1360, 800));
    let sw = TEST_WIN.with(|slot| slot.borrow().clone().expect("software window"));
    let library_path = std::env::temp_dir().join(format!(
        "arcana-f-key-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    let state = AppState::new(
        UiState::default(),
        SharedState {
            saved_library: arcana::model::Library::empty(),
            library_path: library_path.clone(),
            settings_path: library_path.with_extension("settings.json"),
            settings: arcana::model::AppSettings::default(),
            attempted_auto: HashSet::new(),
            loading_art: HashSet::new(),
            library: arcana::model::Library {
                version: 1,
                games: vec![row_game("amber", "Amber", true, "")],
            },
            live: HashMap::new(),
            steam_client: None,
            launching: None,
            protons: Vec::new(),
            tools: discover_tools(),
            lang: "en",
            loader: DetailLoader::new(),
            vis_async: VisualsAsync::new(),
            install: None,
            proton_cancel: None,
        },
    );
    attach(&ui, &state);
    publish(&ui, &state);
    advance_ms(0);

    let paint = |fb: &mut Vec<slint::Rgb8Pixel>| {
        sw.draw_if_needed(|renderer| {
            renderer.render(fb, 1360);
        });
    };
    let mut fb = vec![slint::Rgb8Pixel::new(0, 0, 0); 1360 * 800];
    paint(&mut fb);
    let armed = glyph_in(&fb, 200, 520, 560, 780);
    assert!(
        ui.get_window_focused(),
        "the shelf keys should have focus before F, heart {armed:?}"
    );
    assert!(
        armed.is_some(),
        "a favorite game shows the stage heart before F"
    );

    let press = |text: &str| {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
    };
    press("f");
    assert!(
        !state.shared().library.games[0].favorite,
        "F clears the favorite"
    );
    assert!(
        !ui.get_cards().row_data(0).expect("card").favorite,
        "the card drops the favorite with the key"
    );
    advance_ms(180);
    paint(&mut fb);
    assert!(
        glyph_in(&fb, 200, 520, 560, 780).is_none(),
        "the stage heart is gone after F unfavorites"
    );

    press("s");
    assert!(ui.get_search_open(), "S opens search");
    let esc: slint::SharedString = slint::platform::Key::Escape.into();
    press(esc.as_str());
    assert!(!ui.get_search_open(), "Escape closes search");
    assert!(
        ui.get_window_focused(),
        "closing search returns focus to the shelf keys"
    );
    press("f");
    assert!(
        state.shared().library.games[0].favorite,
        "F still marks the favorite after search closes, focused {}",
        ui.get_window_focused()
    );

    let _ = std::fs::remove_file(&library_path);
}

fn glyph_in(
    fb: &[slint::Rgb8Pixel],
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
) -> Option<(usize, usize)> {
    let mut found = None;
    let mut best = 0i16;
    for y in y0..y1 {
        for x in x0..x1 {
            let px = fb[y * 1360 + x];
            let score = px.r as i16 - px.g as i16;
            if px.r > 150 && px.g > 40 && px.g < 90 && px.b > 40 && px.b < 90 && score > best {
                best = score;
                found = Some((x, y));
            }
        }
    }
    found
}

fn selected_card_id(ui: &MainWindow) -> String {
    let cards = ui.get_cards();
    let index = ui.get_selected().max(0) as usize;
    cards
        .row_data(index)
        .map(|card| card.id.to_string())
        .unwrap_or_default()
}

#[test]
fn store_badge_only_marks_steam_and_epic_games_not_launchers() {
    use arcana::import::{new_epic_game, new_game, new_linux_game, new_steam_game};
    use std::path::Path;

    let existing = HashSet::new();
    let steam = new_steam_game("Aion", "261430", &existing);
    let epic = new_epic_game("Slime Rancher", "ns:item:art", &existing);
    let epic_launcher = new_epic_game("Epic Games", arcana::epic::LAUNCHER_ID, &existing);
    let umu = new_game(
        "Custom",
        Path::new("/games/custom.exe"),
        Path::new("/pfx"),
        &existing,
    );
    let native = new_linux_game("Native", Path::new("/games/native"), "", "", &existing);

    assert_eq!(store_badge_for_game(&steam), StoreBadge::Steam);
    assert_eq!(store_badge_for_game(&epic), StoreBadge::Epic);
    assert_eq!(store_badge_for_game(&epic_launcher), StoreBadge::None);
    assert_eq!(store_badge_for_game(&umu), StoreBadge::None);
    assert_eq!(store_badge_for_game(&native), StoreBadge::None);

    assert_eq!(
        card_from(&steam, false, false, 1.0).store_badge,
        StoreBadge::Steam
    );
    assert_eq!(
        card_from(&epic, false, false, 1.0).store_badge,
        StoreBadge::Epic
    );
    assert_eq!(
        card_from(&epic_launcher, false, false, 1.0).store_badge,
        StoreBadge::None
    );
}

#[test]
fn store_badge_renders_colored_svg_in_bottom_right_corner() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = MainWindow::new().expect("window");
    ui.window().set_size(PhysicalSize::new(1360, 800));
    let sw = TEST_WIN.with(|slot| slot.borrow().clone()).expect("sw");

    let solid_buf = || {
        let mut buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(16, 16);
        for px in buf.make_mut_slice() {
            *px = slint::Rgb8Pixel::new(40, 40, 40);
        }
        slint::Image::from_rgb8(buf)
    };

    let mut steam_card = sample_card(0);
    steam_card.cover = solid_buf();
    steam_card.store_badge = StoreBadge::Steam;

    let mut epic_card = sample_card(1);
    epic_card.cover = solid_buf();
    epic_card.store_badge = StoreBadge::Epic;

    let mut plain_card = sample_card(2);
    plain_card.cover = solid_buf();
    plain_card.store_badge = StoreBadge::None;

    ui.set_cards(ModelRc::new(VecModel::from(vec![
        steam_card, epic_card, plain_card,
    ])));
    ui.set_selected(0);

    let mut fb = vec![slint::Rgb8Pixel::default(); 1360 * 800];
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });

    // Active card inner face sits at x: 168 + 6 = 174..314, y: 68 + 6 = 74..214.
    // Bottom-right 22x22 badge at 8px inset is x: 284..306, y: 184..206.
    let mut steam_blue = 0usize;
    for y in 184..206 {
        for x in 284..306 {
            let px = fb[y * 1360 + x];
            if px.b > px.r.saturating_add(30) {
                steam_blue += 1;
            }
        }
    }
    assert!(
        steam_blue > 40,
        "expected Steam blue badge pixels, got {steam_blue}"
    );

    // First rail card (epic_card, index 1) sits at x: 336..456, y: 68..188.
    // Bottom-right 22x22 badge at 8px inset is x: 426..448, y: 158..180.
    let mut epic_white = 0usize;
    for y in 158..180 {
        for x in 426..448 {
            let px = fb[y * 1360 + x];
            if px.r > 200 && px.g > 200 && px.b > 200 {
                epic_white += 1;
            }
        }
    }
    assert!(
        epic_white > 15,
        "expected Epic white shield/letter pixels, got {epic_white}"
    );

    // Second rail card (plain_card, index 2) sits at x: 472..592, y: 68..188.
    // Bottom-right 22x22 area x: 562..584, y: 158..180 should remain flat cover gray (40,40,40).
    let mut plain_non_gray = 0usize;
    for y in 158..180 {
        for x in 562..584 {
            let px = fb[y * 1360 + x];
            if px.r.abs_diff(40) > 8 || px.g.abs_diff(40) > 8 || px.b.abs_diff(40) > 8 {
                plain_non_gray += 1;
            }
        }
    }
    assert_eq!(
        plain_non_gray, 0,
        "expected no badge pixels on StoreBadge::None tile"
    );

    ui.global::<SettingsBridge>().set_show_store_badges(false);
    sw.draw_if_needed(|renderer| {
        renderer.render(&mut fb, 1360);
    });
    let mut hidden_steam = 0usize;
    for y in 184..206 {
        for x in 284..306 {
            let px = fb[y * 1360 + x];
            if px.b > px.r.saturating_add(30) {
                hidden_steam += 1;
            }
        }
    }
    assert_eq!(
        hidden_steam, 0,
        "expected no Steam badge when logos are hidden"
    );
    let mut hidden_epic = 0usize;
    for y in 158..180 {
        for x in 426..448 {
            let px = fb[y * 1360 + x];
            if px.r > 200 && px.g > 200 && px.b > 200 {
                hidden_epic += 1;
            }
        }
    }
    assert_eq!(
        hidden_epic, 0,
        "expected no Epic badge when logos are hidden"
    );
}

mod persistence;
