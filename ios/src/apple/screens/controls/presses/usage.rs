//! Which key an Android key code is, as an iPhone numbers it (the USB keyboard usage), and what it writes.
//!
//! Used by `super::{delivery, commands, objects, text_keys}`. Uses nothing else.
//!
//! Main parts, in order: the usage numbers used by name, `of_android`, `special_input`, `unshifted` and `press_type`.

pub(super) const RETURN: u32 = 0x28;
pub(super) const ESCAPE: u32 = 0x29;
pub(super) const DELETE: u32 = 0x2A;
pub(super) const TAB: u32 = 0x2B;
pub(super) const SPACE: u32 = 0x2C;
pub(super) const HOME: u32 = 0x4A;
pub(super) const PAGE_UP: u32 = 0x4B;
pub(super) const FORWARD_DELETE: u32 = 0x4C;
pub(super) const END: u32 = 0x4D;
pub(super) const PAGE_DOWN: u32 = 0x4E;
pub(super) const RIGHT: u32 = 0x4F;
pub(super) const LEFT: u32 = 0x50;
pub(super) const DOWN: u32 = 0x51;
pub(super) const UP: u32 = 0x52;
pub(super) const KEYPAD_ENTER: u32 = 0x58;
const FIRST_KEYPAD: u32 = 0x54;
const LAST_KEYPAD: u32 = 0x63;
const FIRST_FUNCTION: u32 = 0x3A;
const FUNCTION_KEYS: u32 = 12;
const FIRST_LETTER: u32 = 0x04;
const FIRST_DIGIT: u32 = 0x1E;
const ZERO: u32 = 0x27;
const FIRST_SIGN: u32 = 0x2D;

/// Android key codes beside their usage, for the keys that are not in a row.
const SINGLE: [(i32, u32); 64] = [
    (7, ZERO),
    (66, RETURN),
    (111, ESCAPE),
    (67, DELETE),
    (61, TAB),
    (62, SPACE),
    (69, 0x2D),
    (70, 0x2E),
    (71, 0x2F),
    (72, 0x30),
    (73, 0x31),
    (74, 0x33),
    (75, 0x34),
    (68, 0x35),
    (55, 0x36),
    (56, 0x37),
    (76, 0x38),
    (115, 0x39),
    (120, 0x46),
    (116, 0x47),
    (121, 0x48),
    (124, 0x49),
    (122, HOME),
    (92, PAGE_UP),
    (112, FORWARD_DELETE),
    (123, END),
    (93, PAGE_DOWN),
    (22, RIGHT),
    (21, LEFT),
    (20, DOWN),
    (19, UP),
    (143, 0x53),
    (154, 0x54),
    (155, 0x55),
    (156, 0x56),
    (157, 0x57),
    (160, KEYPAD_ENTER),
    (145, 0x59),
    (146, 0x5A),
    (147, 0x5B),
    (148, 0x5C),
    (149, 0x5D),
    (150, 0x5E),
    (151, 0x5F),
    (152, 0x60),
    (153, 0x61),
    (144, 0x62),
    (158, 0x63),
    (161, 0x67),
    (159, 0x85),
    (82, 0x65),
    (113, 0xE0),
    (59, 0xE1),
    (57, 0xE2),
    (117, 0xE3),
    (114, 0xE4),
    (60, 0xE5),
    (58, 0xE6),
    (118, 0xE7),
    (23, RETURN),
    (218, 0x87),
    (216, 0x89),
    (214, 0x8B),
    (81, 0x57),
];

/// The usage of an Android key code; 0 for keys a keyboard does not have.
pub(super) fn of_android(code: i32) -> u32 {
    match code {
        29..=54 => FIRST_LETTER + (code - 29) as u32,
        8..=16 => FIRST_DIGIT + (code - 8) as u32,
        131..=142 => FIRST_FUNCTION + (code - 131) as u32,
        _ => SINGLE
            .iter()
            .find(|(android, _)| *android == code)
            .map_or(0, |(_, usage)| *usage),
    }
}

pub(super) fn is_keypad(usage: u32) -> bool {
    (FIRST_KEYPAD..=LAST_KEYPAD).contains(&usage)
}

/// What a key that writes no letter of its own is called (`UIKeyInput…`).
pub(super) fn special_input(usage: u32) -> Option<String> {
    let name = match usage {
        RETURN | KEYPAD_ENTER => "\r",
        DELETE => "\u{8}",
        TAB => "\t",
        ESCAPE => "UIKeyInputEscape",
        UP => "UIKeyInputUpArrow",
        DOWN => "UIKeyInputDownArrow",
        LEFT => "UIKeyInputLeftArrow",
        RIGHT => "UIKeyInputRightArrow",
        PAGE_UP => "UIKeyInputPageUp",
        PAGE_DOWN => "UIKeyInputPageDown",
        HOME => "UIKeyInputHome",
        END => "UIKeyInputEnd",
        FORWARD_DELETE => "UIKeyInputDelete",
        _ => "",
    };
    if !name.is_empty() {
        return Some(name.into());
    }
    let function = usage
        .checked_sub(FIRST_FUNCTION)
        .filter(|&number| number < FUNCTION_KEYS);
    function.map(|number| format!("UIKeyInputF{}", number + 1))
}

/// What a key of a United States keyboard writes without Shift.
pub(super) fn unshifted(usage: u32) -> Option<char> {
    const SIGNS: &str = "-=[]\\\\;'`,./";
    match usage {
        FIRST_LETTER..=0x1D => char::from_u32('a' as u32 + usage - FIRST_LETTER),
        FIRST_DIGIT..=0x26 => char::from_u32('1' as u32 + usage - FIRST_DIGIT),
        ZERO => Some('0'),
        SPACE => Some(' '),
        FIRST_SIGN..=0x38 => SIGNS.chars().nth((usage - FIRST_SIGN) as usize),
        _ => None,
    }
}

/// `UIPressType`: arrows, return and escape have the remote control's numbers, other keys 2000 and their usage.
pub(super) fn press_type(usage: u32) -> isize {
    const KEYBOARD_TYPES: isize = 2000;
    match usage {
        UP => 0,
        DOWN => 1,
        LEFT => 2,
        RIGHT => 3,
        RETURN | KEYPAD_ENTER => 4,
        ESCAPE => 5,
        PAGE_UP => 30,
        PAGE_DOWN => 31,
        usage => KEYBOARD_TYPES + usage as isize,
    }
}
