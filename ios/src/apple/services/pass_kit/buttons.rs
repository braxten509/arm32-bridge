//! The Apple Pay, Add to Wallet and Verify with Wallet buttons, and the Pay Later message view.
//!
//! Used by `super::register`. Uses `services::branded_buttons` and `crate::apple::shared`. They look
//! as Apple names them; tapping does what the game attached, and every payment check still says no.
//!
//! Main parts, in order: `register`, payment buttons, pass and identity buttons, Pay Later.

use crate::apple::graphics::geometry::Rect;
use crate::apple::services::branded_buttons::{self, Looks, BLACK, WHITE};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `PKPaymentButtonStyle`: white, outlined white, black, or following the screen.
const STYLE_WHITE: isize = 0;
const STYLE_WHITE_OUTLINE: isize = 1;

const PAY_LATER: &[Described] = &[Described {
    name: "PKPayLaterView",
    parent: "UIView",
    properties: &[
        ("amount", Kind::Strong),
        ("currencyCode", Kind::Copied),
        ("delegate", Kind::Weak),
        ("action", Kind::Whole(0)),
        ("displayStyle", Kind::Whole(0)),
    ],
    ..BARE
}];

pub(super) fn register() {
    let payment = branded_buttons::define("PKPaymentButton");
    methods(
        payment,
        &[("initWithPaymentButtonType:paymentButtonStyle:", payment_init as usize)],
    );
    class_methods(payment, &[("buttonWithType:style:", payment_button as usize)]);
    let pass = branded_buttons::define("PKAddPassButton");
    methods(
        pass,
        &[
            ("initWithAddPassButtonStyle:", pass_init as usize),
            ("addPassButtonStyle", pass_style as usize),
            ("setAddPassButtonStyle:", set_pass_style as usize),
        ],
    );
    class_methods(pass, &[("addPassButtonWithStyle:", pass_button as usize)]);
    let identity = branded_buttons::define("PKIdentityButton");
    methods(identity, &[("initWithLabel:style:", identity_init as usize)]);
    class_methods(identity, &[("buttonWithLabel:style:", identity_button as usize)]);
    describe(PAY_LATER);
    let later = runtime::class_named("PKPayLaterView");
    methods(later, &[("initWithAmount:currencyCode:", pay_later_init as usize)]);
    // No Pay Later offer can be made, so no amount is eligible.
    class_methods(
        later,
        &[("validateAmount:withCurrencyCode:completion:", validate as usize)],
    );
}

fn black_or_white(style: isize) -> ([f64; 4], [f64; 4]) {
    if style == STYLE_WHITE || style == STYLE_WHITE_OUTLINE {
        (WHITE, BLACK)
    } else {
        (BLACK, WHITE)
    }
}

/// `PKPaymentButtonType`, in Apple's order.
fn payment_words(kind: isize) -> &'static str {
    const WORDS: [&str; 17] = [
        "Apple Pay",
        "Buy with Apple Pay",
        "Set Up Apple Pay",
        "Pay with Apple Pay",
        "Donate with Apple Pay",
        "Check out with Apple Pay",
        "Book with Apple Pay",
        "Subscribe with Apple Pay",
        "Reload with Apple Pay",
        "Add Money with Apple Pay",
        "Top Up with Apple Pay",
        "Order with Apple Pay",
        "Rent with Apple Pay",
        "Support with Apple Pay",
        "Contribute with Apple Pay",
        "Tip with Apple Pay",
        "Continue with Apple Pay",
    ];
    usize::try_from(kind)
        .ok()
        .and_then(|kind| WORDS.get(kind))
        .copied()
        .unwrap_or(WORDS[0])
}

extern "C" fn payment_init(this: Id, _: Sel, kind: isize, style: isize) -> Id {
    let button = branded_buttons::start_frame(this, Rect::default());
    let (background, ink) = black_or_white(style);
    let looks = Looks {
        words: payment_words(kind),
        background,
        ink,
        outlined: style == STYLE_WHITE_OUTLINE,
        radius: 4.0,
    };
    branded_buttons::dress(button, &looks);
    button
}

extern "C" fn payment_button(this: Class, selector: Sel, kind: isize, style: isize) -> Id {
    counted::autorelease(payment_init(runtime::alloc_instance(this), selector, kind, style))
}

/// `PKAddPassButtonStyle`: black, or black with an outline.
fn dress_pass(button: Id, style: isize) {
    property_set(button, "addPassButtonStyle", style as u64);
    let looks = Looks {
        words: "Add to Apple Wallet",
        background: BLACK,
        ink: WHITE,
        outlined: style == 1,
        radius: 6.0,
    };
    branded_buttons::dress(button, &looks);
}

extern "C" fn pass_init(this: Id, _: Sel, style: isize) -> Id {
    let button = branded_buttons::start_frame(this, Rect::default());
    dress_pass(button, style);
    button
}

extern "C" fn pass_button(this: Class, selector: Sel, style: isize) -> Id {
    counted::autorelease(pass_init(runtime::alloc_instance(this), selector, style))
}

extern "C" fn pass_style(this: Id, _: Sel) -> isize {
    property_get(this, "addPassButtonStyle").unwrap_or(0) as isize
}

extern "C" fn set_pass_style(this: Id, _: Sel, style: isize) {
    dress_pass(this, style);
}

/// `PKIdentityButtonLabel` and `PKIdentityButtonStyle` (black, or black with an outline).
extern "C" fn identity_init(this: Id, _: Sel, label: isize, style: isize) -> Id {
    let words = match label {
        1 => "Verify Age with Wallet",
        2 => "Verify Identity with Wallet",
        3 => "Continue with Wallet",
        _ => "Verify with Wallet",
    };
    let button = branded_buttons::start_frame(this, Rect::default());
    let looks = Looks {
        words,
        background: BLACK,
        ink: WHITE,
        outlined: style == 1,
        radius: 6.0,
    };
    branded_buttons::dress(button, &looks);
    button
}

extern "C" fn identity_button(this: Class, selector: Sel, label: isize, style: isize) -> Id {
    counted::autorelease(identity_init(runtime::alloc_instance(this), selector, label, style))
}

/// The view stays empty: it has no offer to show.
extern "C" fn pay_later_init(this: Id, _: Sel, amount: Id, currency: Id) -> Id {
    let view = runtime::send(this, "init", &[]);
    property_set_object(view, "amount", amount);
    property_set_object(view, "currencyCode", currency);
    view
}

extern "C" fn validate(_this: Class, _: Sel, _amount: Id, _currency: Id, completion: usize) {
    crate::apple::screens::controls::call_block_later(completion, [0, 0, 0]);
}
