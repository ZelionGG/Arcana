use super::{advance_ms, LogicalPosition, PointerEventButton, TestPlatform, WindowEvent};
use slint::{platform::Key, ComponentHandle};

slint::slint! {
    #[edition = "1.19"]
    import { DialogButton, Navigation, ToggleRow } from "../../../ui/chrome.slint";
    export component TestControls inherits Window {
        width: 240px;
        height: 140px;
        background: #101010;
        in-out property <int> count;
        in-out property <bool> show-focus <=> Navigation.show-focus;
        out property <bool> checked: row.checked;
        start := FocusScope { width: 0px; }
        init => { start.focus(); }
        DialogButton { x: 10px; y: 10px; width: 200px; label: "Apply"; clicked => { root.count += 1; } }
        DialogButton { x: 10px; y: 50px; width: 200px; enabled: false; label: "Disabled"; clicked => { root.count += 100; } }
        row := ToggleRow { x: 10px; y: 90px; width: 200px; height: 40px; label: "Option"; }
    }
}

#[test]
fn first_click_and_keyboard_activation_are_independent() {
    let _ = slint::platform::set_platform(Box::new(TestPlatform));
    let ui = TestControls::new().unwrap();
    let window = ui.window();
    window.set_size(slint::PhysicalSize::new(240, 140));
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    let click = |y| {
        ui.set_show_focus(false);
        let position = LogicalPosition::new(100., y);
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
    let key = |k: Key| {
        ui.set_show_focus(true);
        window.dispatch_event(WindowEvent::KeyPressed { text: k.into() });
        window.dispatch_event(WindowEvent::KeyReleased { text: k.into() });
    };
    let lit_edge = |y: usize| {
        advance_ms(200);
        let frame = window.take_snapshot().unwrap();
        frame.as_slice()[y * 240 + 35..y * 240 + 185]
            .iter()
            .filter(|p| p.r > 210 && p.g > 210)
            .count()
    };
    click(30.);
    assert_eq!(ui.get_count(), 1);
    click(70.);
    assert_eq!(ui.get_count(), 1);
    assert_eq!(lit_edge(10), 0);
    key(Key::Tab);
    assert!(lit_edge(10) > 120);
    key(Key::Return);
    assert_eq!(ui.get_count(), 2);
    key(Key::Space);
    assert_eq!(ui.get_count(), 3);
    key(Key::Tab);
    assert_eq!(lit_edge(10), 0);
    assert!(lit_edge(90) > 120);
    key(Key::Space);
    assert!(ui.get_checked());
    click(110.);
    assert_eq!(lit_edge(90), 0);
    assert!(!ui.get_checked());
}
