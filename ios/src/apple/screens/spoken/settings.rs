//! The accessibility switches of the phone, the functions that read them, and announcements.
//!
//! Used by `super::register` and `loader::android`. Uses `screens::views`, `graphics::geometry`,
//! `core_data::{collections, foundation, run_loop, string}`, `apple_objects::runtime` and `loader::symbols`.
//!
//! Main parts, in order: the switches, `set_device_settings`, `register`, the functions that answer,
//! announcements, and screen coordinates.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use crate::apple::core_data::{collections, foundation, run_loop, string};
use crate::apple::graphics::geometry::{Rect, Transform, IDENTITY};
use crate::apple::shared::asking::ask;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

/// The bits the phone sends, one for each switch it has that an iPhone also has.
const VOICE_OVER: u32 = 1;
const BOLD_TEXT: u32 = 1 << 1;
const INVERT_COLORS: u32 = 1 << 2;
const GRAYSCALE: u32 = 1 << 3;
const REDUCE_MOTION: u32 = 1 << 4;
const CAPTIONS: u32 = 1 << 5;
const MONO_AUDIO: u32 = 1 << 6;
const DARKER_COLORS: u32 = 1 << 7;
/// Android's screen pinning, which keeps the phone on one app as Guided Access does.
const PINNED: u32 = 1 << 8;

/// `UIAccessibilityNotifications` numbers.
const SCREEN_CHANGED: u32 = 1000;
const LAYOUT_CHANGED: u32 = 1001;
const ANNOUNCEMENT: u32 = 1008;
const PAGE_SCROLLED: u32 = 1009;

/// Each switch's notification string, matching Apple's exported constant values.
const NOTICES: [(u32, &str); 9] = [
    (VOICE_OVER, "UIAccessibilityVoiceOverTouchStatusChanged"),
    (BOLD_TEXT, "UIAccessibilityBoldTextStatusDidChangeNotification"),
    (INVERT_COLORS, "UIAccessibilityInvertColorsChanged"),
    (GRAYSCALE, "UIAccessibilityGrayscaleStatusDidChangeNotification"),
    (REDUCE_MOTION, "UIAccessibilityReduceMotionStatusDidChangeNotification"),
    (CAPTIONS, "UIAccessibilityClosedCaptioningChanged"),
    (MONO_AUDIO, "UIAccessibilityMonoAudioStatusChanged"),
    (
        DARKER_COLORS,
        "UIAccessibilityDarkerSystemColorsStatusDidChangeNotification",
    ),
    (PINNED, "UIAccessibilityGuidedAccessStateChanged"),
];

static SWITCHES: AtomicU32 = AtomicU32::new(0);
static ANNOUNCER: OnceLock<fn(&str)> = OnceLock::new();

/// How the platform has the screen reader say something.
pub fn set_announcer(say: fn(&str)) {
    let _ = ANNOUNCER.set(say);
}

/// Takes in the phone's switches, and tells the program of each that changed.
pub fn set_device_settings(switches: u32) {
    let changed = SWITCHES.swap(switches, Ordering::Relaxed) ^ switches;
    if changed == 0 {
        return;
    }
    let bold = switches & BOLD_TEXT != 0;
    let high_contrast = switches & DARKER_COLORS != 0;
    let traits_changed = changed & (BOLD_TEXT | DARKER_COLORS) != 0;
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        if traits_changed {
            crate::apple::screens::traits::apply_accessibility_traits(bold, high_contrast);
        }
        for (bit, name) in NOTICES {
            if changed & bit != 0 {
                foundation::post(name, 0, 0);
            }
        }
    })));
}

extern "C" fn on<const BIT: u32>() -> bool {
    SWITCHES.load(Ordering::Relaxed) & BIT != 0
}

/// Switches the phone has nothing like.
extern "C" fn off() -> bool {
    false
}

/// The two an iPhone ships with turned on.
extern "C" fn on_as_shipped() -> bool {
    true
}

pub(super) fn register(registry: &mut Registry) {
    let switches: [(&str, extern "C" fn() -> bool); 21] = [
        ("UIAccessibilityIsVoiceOverRunning", on::<VOICE_OVER>),
        ("UIAccessibilityIsBoldTextEnabled", on::<BOLD_TEXT>),
        ("UIAccessibilityIsInvertColorsEnabled", on::<INVERT_COLORS>),
        ("UIAccessibilityIsGrayscaleEnabled", on::<GRAYSCALE>),
        ("UIAccessibilityIsReduceMotionEnabled", on::<REDUCE_MOTION>),
        ("UIAccessibilityPrefersCrossFadeTransitions", on::<REDUCE_MOTION>),
        ("UIAccessibilityIsClosedCaptioningEnabled", on::<CAPTIONS>),
        ("UIAccessibilityIsMonoAudioEnabled", on::<MONO_AUDIO>),
        ("UIAccessibilityDarkerSystemColorsEnabled", on::<DARKER_COLORS>),
        ("UIAccessibilityIsGuidedAccessEnabled", on::<PINNED>),
        ("UIAccessibilityButtonShapesEnabled", off),
        ("UIAccessibilityIsAssistiveTouchRunning", off),
        ("UIAccessibilityIsOnOffSwitchLabelsEnabled", off),
        ("UIAccessibilityIsReduceTransparencyEnabled", off),
        ("UIAccessibilityIsSpeakScreenEnabled", off),
        ("UIAccessibilityIsSpeakSelectionEnabled", off),
        ("UIAccessibilityIsSwitchControlRunning", off),
        ("UIAccessibilityShouldDifferentiateWithoutColor", off),
        ("UIAccessibilityIsShakeToUndoEnabled", on_as_shipped),
        ("UIAccessibilityIsVideoAutoplayEnabled", on_as_shipped),
        ("UIAccessibilityIsAutoplayAnimatedImagesEnabled", on_as_shipped),
    ];
    for (name, function) in switches {
        registry.function(name, function as usize);
    }
    registry.function("UIAccessibilityPostNotification", post as usize);
    registry.function("UIAccessibilityFocusedElement", focused_element as usize);
    registry.function("UIGuidedAccessRestrictionStateForIdentifier", allowed as usize);
    registry.function(
        "UIAccessibilityConvertFrameToScreenCoordinates",
        frame_on_screen as usize,
    );
    registry.function("UIAccessibilityConvertPathToScreenCoordinates", path_on_screen as usize);
}

/// The screen reader's own focus is on the phone's side, on none of the program's elements.
extern "C" fn focused_element(_technology: Id) -> Id {
    0
}

/// `UIGuidedAccessRestrictionStateAllow`: nobody can turn a feature off here.
extern "C" fn allowed(_identifier: Id) -> isize {
    0
}

// ----- Announcements -----

/// The words of a string, an attributed string, or an element's label.
fn words(argument: Id) -> String {
    if argument == 0 {
        return String::new();
    }
    for message in ["accessibilityLabel", "string"] {
        if !string::is_string(argument) && runtime::responds(argument, message) {
            let found = runtime::send(argument, message, &[]);
            if found != 0 {
                return string::get(found);
            }
        }
    }
    if string::is_string(argument) {
        string::get(argument)
    } else {
        String::new()
    }
}

/// As on an iPhone, only a running screen reader hears these.
extern "C" fn post(notification: u32, argument: Id) {
    let heard = [SCREEN_CHANGED, LAYOUT_CHANGED, ANNOUNCEMENT, PAGE_SCROLLED];
    if !on::<VOICE_OVER>() || !heard.contains(&notification) {
        return;
    }
    let text = words(argument);
    if text.is_empty() {
        return;
    }
    if let Some(say) = ANNOUNCER.get() {
        say(&text);
    }
    if notification == ANNOUNCEMENT {
        let yes = runtime::send(runtime::class_named("NSNumber"), "numberWithBool:", &[1]);
        let info = collections::dictionary_from(&[
            (
                string::hand_out("UIAccessibilityAnnouncementKeyStringValue"),
                string::hand_out(&text),
            ),
            (string::hand_out("UIAccessibilityAnnouncementKeyWasSuccessful"), yes),
        ]);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            foundation::post("UIAccessibilityAnnouncementDidFinishNotification", 0, info);
        })));
    }
}

// ----- Screen coordinates -----

fn on_screen(view: Id, rect: Rect) -> Rect {
    let selector = runtime::sel("convertRect:toView:");
    match runtime::imp_for(view, selector) {
        Some(found) if view != 0 => {
            let convert: extern "C" fn(Id, Sel, Rect, Id) -> Rect = unsafe { std::mem::transmute(found) };
            convert(view, selector, rect, 0)
        }
        _ => rect,
    }
}

extern "C" fn frame_on_screen(frame: Rect, view: Id) -> Rect {
    on_screen(view, frame)
}

/// A copy of the path moved from the view's coordinates to the screen's.
extern "C" fn path_on_screen(path: Id, view: Id) -> Id {
    let copy = runtime::send(runtime::send(path, "copy", &[]), "autorelease", &[]);
    let bounds = ask::<Rect>(view, "bounds");
    let origin = on_screen(view, bounds).origin;
    let moved = Transform {
        tx: origin.x - bounds.origin.x,
        ty: origin.y - bounds.origin.y,
        ..IDENTITY
    };
    let selector = runtime::sel("applyTransform:");
    if let Some(found) = runtime::imp_for(copy, selector) {
        let apply: extern "C" fn(Id, Sel, Transform) = unsafe { std::mem::transmute(found) };
        apply(copy, selector, moved);
    }
    copy
}
