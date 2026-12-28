//! Unit tests for `UIAlertView` and `UIActionSheet` button indices, lifecycle, and rendering.
//!
//! Used by Cargo test builds via `super::alerts_tests`. Covers button index ordering, delegate
//! presentation/dismissal timing, iOS 7 interactive alert and action sheet rendering, and iOS 6
//! glossy alert and sheet rendering.
//!
//! Uses `super::{alert_drawing, alerts, helpers}`, `core_data::string`, `graphics::{drawing,
//! geometry}`, `screens::{touch, typing, views}`, `shared::{object, properties}`,
//! `apple_objects::runtime`, and `loader::run`.
//!
//! Main parts, in order: button model tests, animation callback timing tests, iOS 7 interactive
//! alert/sheet tests, and iOS 6 glossy rendering tests.

use std::sync::{Mutex, Once};

use super::alert_drawing::set_ios6_look;
use super::alerts::{alert_dismissed, alert_presented, with_buttons, Buttons};
use super::helpers::{class_is, frame_of, get_id, new_object, new_view_named, text_of};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{color_rgba, image_cg, straight_pixels};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::touch::{deliver_in, origin_in_window, Phase};
use crate::apple::screens::typing::{first_responder, type_text, TEST_LOCK};
use crate::apple::screens::views::{image_info, view_state};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::run;

#[own_test]
fn alert_and_sheet_button_indices_follow_uikit() {
    let alert = Buttons::alert(Some("Cancel".into()), vec!["OK".into(), "Rate".into()]);
    assert_eq!((alert.cancel, alert.first_other, alert.destructive), (0, 1, -1));
    let mut plain = Buttons::alert(None, vec![]);
    assert_eq!(plain.add("Only".into()), 0);
    assert_eq!((plain.cancel, plain.first_other), (-1, -1));
    let sheet = Buttons::sheet(
        Some("Delete".into()),
        Some("Cancel".into()),
        vec!["Camera".into(), "Album".into()],
    );
    assert_eq!(sheet.titles, ["Delete", "Camera", "Album", "Cancel"]);
    assert_eq!((sheet.destructive, sheet.first_other, sheet.cancel), (0, 1, 3));
}

/// Alert delegates receive paired will/did present and dismiss callbacks around animations.
#[own_test]
fn alerts_tell_their_delegate_around_the_animations() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    extern "C" fn present(_this: Id, selector: Sel, _alert: Id) {
        HEARD.lock().unwrap().push(lock().sel_name(selector));
    }
    extern "C" fn dismiss(_this: Id, selector: Sel, _alert: Id, _index: isize) {
        HEARD.lock().unwrap().push(lock().sel_name(selector));
    }
    let class = define_class("AlertTimingDelegate", "NSObject", 8);
    methods(
        class,
        &[
            ("willPresentAlertView:", present as usize),
            ("didPresentAlertView:", present as usize),
            ("alertView:willDismissWithButtonIndex:", dismiss as usize),
            ("alertView:didDismissWithButtonIndex:", dismiss as usize),
        ],
    );
    let heard = || std::mem::take(&mut *HEARD.lock().unwrap());
    let alert = new_view_named("UIAlertView", Rect::default());
    runtime::send(alert, "setDelegate:", &[new_object("AlertTimingDelegate")]);
    runtime::send(alert, "addButtonWithTitle:", &[string::make("OK")]);
    let presentation = || property_get(alert, "presentations").unwrap_or(0);
    runtime::send(alert, "show", &[]);
    assert_eq!(heard(), ["willPresentAlertView:"], "will at once, did after the pop-up");
    alert_presented(alert, presentation());
    assert_eq!(heard(), ["didPresentAlertView:"]);
    runtime::send(alert, "dismissWithClickedButtonIndex:animated:", &[0, 1]);
    assert_eq!(heard(), ["alertView:willDismissWithButtonIndex:"]);
    alert_dismissed(alert, 0);
    assert_eq!(heard(), ["alertView:didDismissWithButtonIndex:"]);
    // Closed before it finished popping up: no didPresent after willDismiss.
    runtime::send(alert, "show", &[]);
    let shown = presentation();
    runtime::send(alert, "dismissWithClickedButtonIndex:animated:", &[0, 1]);
    alert_presented(alert, shown);
    assert_eq!(
        heard(),
        ["willPresentAlertView:", "alertView:willDismissWithButtonIndex:"]
    );
}

/// Alerts and action sheets render over the key window, validate input, and dispatch button taps.
///
/// Checks that `alertViewShouldEnableFirstOtherButton:` toggles the action button as text is
/// typed, tapping notifies the delegate and dismisses, and action sheets stack buttons vertically.
#[own_test]
fn alerts_are_drawn_and_answer_their_buttons() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let heard = || std::mem::take(&mut *HEARD.lock().unwrap());
    extern "C" fn clicked(_this: Id, selector: Sel, _alert: Id, index: isize) {
        HEARD
            .lock()
            .unwrap()
            .push(format!("{} {index}", lock().sel_name(selector)));
    }
    extern "C" fn should_enable(_this: Id, _: Sel, alert: Id) -> bool {
        let field = runtime::send(alert, "textFieldAtIndex:", &[0]);
        !text_of(runtime::send(field, "text", &[])).is_empty()
    }
    let delegate_class = define_class("AlertTestDelegate", "NSObject", 8);
    methods(
        delegate_class,
        &[
            ("alertView:clickedButtonAtIndex:", clicked as usize),
            ("alertView:willDismissWithButtonIndex:", clicked as usize),
            ("actionSheet:clickedButtonAtIndex:", clicked as usize),
            ("alertViewShouldEnableFirstOtherButton:", should_enable as usize),
        ],
    );
    let delegate = new_object("AlertTestDelegate");
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 568.0, 320.0));
    runtime::send(window, "makeKeyAndVisible", &[]);
    let buttons = |view: Id| {
        descendants(view)
            .into_iter()
            .filter(|&child| class_is(child, "UIButton"))
            .collect::<Vec<_>>()
    };
    let title = |button: Id| text_of(runtime::send(button, "titleForState:", &[0]));
    let enabled = |button: Id| runtime::send(button, "isEnabled", &[]) & 0xFF != 0;
    let tap = |host: Id, button: Id, finger: i32| {
        let corner = origin_in_window(button);
        let size = frame_of(button).size;
        let at = Point {
            x: corner.x + size.width / 2.0,
            y: corner.y + size.height / 2.0,
        };
        deliver_in(host, finger, Phase::Began, at);
        deliver_in(host, finger, Phase::Ended, at);
    };

    let alert = new_view_named("UIAlertView", Rect::default());
    runtime::send(alert, "setTitle:", &[string::make("Enter your character's name")]);
    runtime::send(alert, "setDelegate:", &[delegate]);
    // Only a button the alert is made with waits for its delegate.
    with_buttons(alert, |buttons| {
        *buttons = Buttons::alert(Some("Cancel".into()), vec!["CREATE".into()]);
    });
    runtime::send(alert, "setAlertViewStyle:", &[2]);
    runtime::send(alert, "show", &[]);
    let host = view_state(alert).superview;
    assert!(host != 0, "shown in the key window");
    assert_eq!(frame_of(alert).size, frame_of(host).size, "over the whole window");
    let labels: Vec<String> = descendants(alert)
        .into_iter()
        .filter(|&child| class_is(child, "UILabel"))
        .map(|label| text_of(get_id(label, "text")))
        .collect();
    assert!(
        labels.contains(&"Enter your character's name".to_string()),
        "{labels:?}"
    );
    let field = runtime::send(alert, "textFieldAtIndex:", &[0]);
    assert!(descendants(alert).contains(&field), "its text field is shown");
    assert_eq!(first_responder(), field, "and being edited");
    let shown = buttons(alert);
    assert_eq!(
        shown.iter().map(|&button| title(button)).collect::<Vec<_>>(),
        ["Cancel", "CREATE"]
    );
    assert!(!enabled(shown[1]), "CREATE waits for a name");
    type_text("Bo");
    assert!(enabled(shown[1]));
    tap(host, shown[1], 702);
    assert_eq!(
        heard(),
        [
            "alertView:clickedButtonAtIndex: 1",
            "alertView:willDismissWithButtonIndex: 1"
        ]
    );
    assert_eq!(view_state(alert).superview, 0, "the alert went away");
    assert!(runtime::send(alert, "isVisible", &[]) & 0xFF == 0);
    assert_eq!(first_responder(), 0, "its field is no longer edited");
    assert_eq!(text_of(runtime::send(field, "text", &[])), "Bo");

    let sheet = new_view_named("UIActionSheet", Rect::default());
    runtime::send(sheet, "setDelegate:", &[delegate]);
    runtime::send(sheet, "addButtonWithTitle:", &[string::make("Camera")]);
    runtime::send(sheet, "addButtonWithTitle:", &[string::make("Cancel")]);
    runtime::send(sheet, "setCancelButtonIndex:", &[1]);
    runtime::send(sheet, "showInView:", &[host]);
    let host = view_state(sheet).superview;
    assert!(host != 0);
    let shown = buttons(sheet);
    assert_eq!(shown.len(), 2);
    assert!(
        origin_in_window(shown[1]).y > origin_in_window(shown[0]).y,
        "one above the other"
    );
    tap(host, shown[1], 703);
    assert_eq!(heard(), ["actionSheet:clickedButtonAtIndex: 1"]);
    assert_eq!(view_state(sheet).superview, 0);
}

/// Apps linked against iOS 6 render dark-blue glossy alerts and dark translucent action sheets.
#[own_test]
fn old_apps_get_ios_6_alerts() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    runtime::send(window, "makeKeyAndVisible", &[]);
    let middle = |image: Id| {
        let pixels = straight_pixels(image_cg(image)).unwrap();
        let info = image_info(image).unwrap();
        let (w, h) = (info.pixels.0 as usize, info.pixels.1 as usize);
        pixels[((h / 2) * w + w / 2) * 4..][..4].to_vec()
    };
    let white = |color: Id| color_rgba(color).is_some_and(|rgba| rgba[..3].iter().all(|&channel| channel > 0.95));
    set_ios6_look(Some(true));

    let alert = new_view_named("UIAlertView", Rect::default());
    runtime::send(alert, "setTitle:", &[string::make("Saved")]);
    runtime::send(alert, "setMessage:", &[string::make("Your game was saved.")]);
    runtime::send(alert, "addButtonWithTitle:", &[string::make("Cancel")]);
    runtime::send(alert, "addButtonWithTitle:", &[string::make("OK")]);
    runtime::send(alert, "setCancelButtonIndex:", &[0]);
    runtime::send(alert, "show", &[]);
    let panel = view_state(alert).subviews[0];
    assert!(class_is(panel, "UIImageView"), "the box is a picture");
    let backdrop = runtime::send(panel, "image", &[]);
    assert!(backdrop != 0);
    let [red, green, blue, alpha] = middle(backdrop)[..] else {
        unreachable!()
    };
    assert!(
        blue > red + 40 && blue > green && red < 90 && alpha > 150,
        "dark blue: {red} {green} {blue} {alpha}"
    );
    let labels: Vec<Id> = descendants(alert)
        .into_iter()
        .filter(|&child| class_is(child, "UILabel") && view_state(child).superview == panel)
        .collect();
    assert_eq!(labels.len(), 2);
    assert!(
        labels.iter().all(|&label| white(get_id(label, "textColor"))),
        "white title and message"
    );
    let buttons: Vec<Id> = descendants(alert)
        .into_iter()
        .filter(|&child| class_is(child, "UIButton"))
        .collect();
    assert_eq!(buttons.len(), 2);
    for &button in &buttons {
        assert!(
            runtime::send(button, "backgroundImageForState:", &[0]) != 0,
            "glossy button picture"
        );
        assert!(
            white(runtime::send(button, "titleColorForState:", &[0])),
            "white button title"
        );
    }
    runtime::send(alert, "dismissWithClickedButtonIndex:animated:", &[0, 0]);

    let sheet = new_view_named("UIActionSheet", Rect::default());
    runtime::send(sheet, "addButtonWithTitle:", &[string::make("Delete save")]);
    runtime::send(sheet, "addButtonWithTitle:", &[string::make("Cancel")]);
    runtime::send(sheet, "setDestructiveButtonIndex:", &[0]);
    runtime::send(sheet, "setCancelButtonIndex:", &[1]);
    runtime::send(sheet, "showInView:", &[window]);
    let panel = view_state(sheet).subviews[0];
    assert!(class_is(panel, "UIImageView"));
    let [red, green, blue, _] = middle(runtime::send(panel, "image", &[]))[..] else {
        unreachable!()
    };
    assert!(
        red < 110 && green < 110 && blue < 110,
        "a dark panel: {red} {green} {blue}"
    );
    let buttons: Vec<Id> = descendants(sheet)
        .into_iter()
        .filter(|&child| class_is(child, "UIButton"))
        .collect();
    let [red, green, blue, _] = middle(runtime::send(buttons[0], "backgroundImageForState:", &[0]))[..] else {
        unreachable!()
    };
    assert!(
        red > green + 60 && red > blue + 60,
        "the destructive button is red: {red} {green} {blue}"
    );
    runtime::send(sheet, "dismissWithClickedButtonIndex:animated:", &[1, 0]);
    set_ios6_look(None);
}

fn descendants(view: Id) -> Vec<Id> {
    view_state(view)
        .subviews
        .clone()
        .into_iter()
        .flat_map(|child| std::iter::once(child).chain(descendants(child)))
        .collect()
}
