//! `UITextInputContext`, and the letterform-aware sizing rule of views that show text.
//!
//! Used by `super::register` and `controls::labels`. Uses `super::super::presses` for the keyboard, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the input context, and the sizing rule.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::controls::presses;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UILetterformAwareSizingRuleOversize`
const OVERSIZE: u64 = 1;
/// How much of the letters' size tall scripts may reach past their line, above and below together.
const OVERHANG: f64 = 0.3;

pub(super) fn register() {
    let class = define_class("UITextInputContext", "NSObject", 8);
    class_methods(class, &[("current", current as usize)]);
    methods(
        class,
        &[
            ("isPencilInputExpected", pencil_expected as usize),
            ("setPencilInputExpected:", set_pencil_expected as usize),
            ("isDictationInputExpected", dictation_expected as usize),
            ("setDictationInputExpected:", set_dictation_expected as usize),
            ("isHardwareKeyboardInputExpected", keyboard_expected as usize),
            ("setHardwareKeyboardInputExpected:", set_keyboard_expected as usize),
        ],
    );
    for name in ["UILabel", "UITextField", "UITextView"] {
        methods(
            runtime::class_named(name),
            &[
                ("sizingRule", sizing_rule as usize),
                ("setSizingRule:", set_sizing_rule as usize),
            ],
        );
    }
}

extern "C" fn current(class: Class, _: Sel) -> Id {
    static SHARED: std::sync::OnceLock<Id> = std::sync::OnceLock::new();
    *SHARED.get_or_init(|| {
        let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        counted::retain(made)
    })
}

fn said(this: Id, key: &'static str, otherwise: bool) -> bool {
    property_get(this, key).map_or(otherwise, |value| value != 0)
}

extern "C" fn pencil_expected(this: Id, _: Sel) -> bool {
    said(this, "pencilInputExpected", false)
}

extern "C" fn set_pencil_expected(this: Id, _: Sel, expected: bool) {
    property_set(this, "pencilInputExpected", u64::from(expected));
}

extern "C" fn dictation_expected(this: Id, _: Sel) -> bool {
    said(this, "dictationInputExpected", false)
}

extern "C" fn set_dictation_expected(this: Id, _: Sel, expected: bool) {
    property_set(this, "dictationInputExpected", u64::from(expected));
}

/// A keyboard that has sent keys before is expected to send more.
extern "C" fn keyboard_expected(this: Id, _: Sel) -> bool {
    said(this, "hardwareKeyboardInputExpected", presses::keyboard_seen())
}

extern "C" fn set_keyboard_expected(this: Id, _: Sel, expected: bool) {
    property_set(this, "hardwareKeyboardInputExpected", u64::from(expected));
}

// ----- The sizing rule -----

extern "C" fn sizing_rule(this: Id, _: Sel) -> isize {
    property_get(this, "sizingRule").unwrap_or(0) as isize
}

extern "C" fn set_sizing_rule(this: Id, _: Sel, rule: isize) {
    property_set(this, "sizingRule", rule as u64);
    runtime::send(this, "invalidateIntrinsicContentSize", &[]);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Scripts whose marks stack above and below their letters.
fn is_tall(letter: char) -> bool {
    matches!(letter as u32, 0x0600..=0x06FF | 0x0900..=0x0DFF | 0x0E00..=0x0FFF | 0x1000..=0x109F | 0x1780..=0x17FF)
}

/// A label's fitting size, with room for letters that reach past their line if its rule asks for it.
pub(in crate::apple::screens::controls) fn roomier(label: Id, size: Size) -> Size {
    if property_get(label, "sizingRule") != Some(OVERSIZE) {
        return size;
    }
    let text = runtime::send(label, "text", &[]);
    if text == 0 || !string::get(text).chars().any(is_tall) {
        return size;
    }
    let font = runtime::send(label, "font", &[]);
    let letters: f64 = match font {
        0 => 17.0,
        font => ask(font, "pointSize"),
    };
    Size {
        width: size.width,
        height: size.height + (letters * OVERHANG).ceil(),
    }
}
