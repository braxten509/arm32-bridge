//! `UIPasteControl` and its configuration: a button that pastes what was copied into its target.
//!
//! Used by `super`. Uses `super::{on, TOUCH_UP_INSIDE}`, `controls::helpers`, `core_data::collections`,
//! `shared` and `apple_objects::runtime`.
//!
//! The control shows a filled button in the configured look, and is off while the pasteboard holds nothing
//! its target takes. A tap hands the target item providers for what was copied.
//!
//! Main parts, in order: `register`, the control, its button, and pasting.

use super::{on, TOUCH_UP_INSIDE};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{
    frame_of, get_id, new_view_named, set_frame, super_init_frame, view_class,
};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CONFIGURATION: &str = "UIPasteControlConfiguration";
const SIZE: Size = Size {
    width: 100.0,
    height: 36.0,
};
/// `UIPasteControlDisplayMode` values that leave out the words or the picture.
const ICON_ONLY: usize = 1;
const LABEL_ONLY: usize = 2;
const ARROW_AND_LABEL: usize = 3;
/// `NSDirectionalRectEdgeLeading`, where the picture usually stands.
const LEADING: isize = 2;

const CONFIGURATIONS: &[Described] = &[Described {
    name: CONFIGURATION,
    properties: &[
        ("displayMode", Whole(0)),
        ("cornerStyle", Whole(4)),
        ("cornerRadius", Real(0.0)),
        ("baseForegroundColor", Strong),
        ("baseBackgroundColor", Strong),
        ("imagePlacement", Whole(LEADING)),
        ("title", Copied),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CONFIGURATIONS);
    let control = view_class("UIPasteControl", "UIControl");
    methods(
        control,
        &[
            ("initWithFrame:", init as usize),
            ("initWithConfiguration:", init_with as usize),
            ("configuration", configuration as usize),
            ("target", target as usize),
            ("setTarget:", set_target as usize),
            ("layoutSubviews", layout as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", intrinsic as usize),
            ("gamebridgePaste:", paste as usize),
        ],
    );
}

// ----- The control -----

extern "C" fn init(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIControl", frame);
    keep_settings(this, 0);
    build(this);
    this
}

extern "C" fn init_with(this: Id, _: Sel, settings: Id) -> Id {
    super_init_frame(this, "UIControl", Rect::new(0.0, 0.0, SIZE.width, SIZE.height));
    keep_settings(this, settings);
    build(this);
    this
}

fn keep_settings(this: Id, settings: Id) {
    let own = match settings {
        0 => {
            let made = runtime::send(runtime::class_named(CONFIGURATION), "alloc", &[]);
            runtime::send(made, "init", &[])
        }
        given => runtime::send(given, "copy", &[]),
    };
    property_set_object(this, "configuration", own);
    counted::release(own);
}

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    get_id(this, "configuration")
}

extern "C" fn target(this: Id, _: Sel) -> Id {
    get_id(this, "target")
}

extern "C" fn set_target(this: Id, _: Sel, value: Id) {
    property_set(this, "target", value as u64);
    refresh(this);
}

extern "C" fn size_that_fits(this: Id, selector: Sel, _size: Size) -> Size {
    intrinsic(this, selector)
}

extern "C" fn intrinsic(this: Id, _: Sel) -> Size {
    let settings = get_id(this, "configuration");
    let mode = runtime::send(settings, "displayMode", &[]);
    Size {
        width: if mode == ICON_ONLY {
            SIZE.height + 8.0
        } else {
            SIZE.width
        },
        height: SIZE.height,
    }
}

// ----- Its button -----

/// Makes the button that shows the control, from the configuration.
fn build(this: Id) {
    let settings = get_id(this, "configuration");
    let class = runtime::class_named("UIButtonConfiguration");
    let look = runtime::send(class, "filledButtonConfiguration", &[]);
    for name in [
        "cornerStyle",
        "baseForegroundColor",
        "baseBackgroundColor",
        "imagePlacement",
    ] {
        let value = runtime::send(settings, name, &[]);
        let setter = format!("set{}{}:", name[..1].to_uppercase(), &name[1..]);
        if value != 0 || name == "cornerStyle" {
            runtime::send(look, &setter, &[value]);
        }
    }
    let mode = runtime::send(settings, "displayMode", &[]);
    if mode != ICON_ONLY {
        runtime::send(look, "setTitle:", &[string::hand_out("Paste")]);
    }
    if mode != LABEL_ONLY {
        let name = if mode == ARROW_AND_LABEL {
            "arrow.down"
        } else {
            "doc.on.clipboard"
        };
        let picture = runtime::send(
            runtime::class_named("UIImage"),
            "systemImageNamed:",
            &[string::hand_out(name)],
        );
        runtime::send(look, "setImage:", &[picture]);
        send_struct(look, "setImagePadding:", 6.0f64);
    }
    let button = new_view_named("UIButton", Rect::new(0.0, 0.0, SIZE.width, SIZE.height));
    runtime::send(button, "setConfiguration:", &[look]);
    on(button, this, "gamebridgePaste:", TOUCH_UP_INSIDE);
    runtime::send(this, "addSubview:", &[button]);
    property_set(this, "pasteButton", button as u64);
    counted::release(button);
    refresh(this);
}

/// Whether the pasteboard holds something.
fn has_content() -> bool {
    let board = runtime::send(runtime::class_named("UIPasteboard"), "generalPasteboard", &[]);
    ["hasStrings", "hasURLs", "hasImages", "hasColors"]
        .iter()
        .any(|&name| runtime::send(board, name, &[]) & 0xFF != 0)
}

fn refresh(this: Id) {
    let button = get_id(this, "pasteButton");
    if button != 0 {
        runtime::send(button, "setEnabled:", &[usize::from(has_content())]);
    }
}

extern "C" fn layout(this: Id, _: Sel) {
    let size = frame_of(this).size;
    if property_get(this, "pasteButton").is_some() {
        set_frame(
            get_id(this, "pasteButton"),
            Rect::new(0.0, 0.0, size.width, size.height),
        );
        refresh(this);
    }
}

// ----- Pasting -----

/// Item providers for what was copied: each string, address, picture and color.
fn providers() -> Vec<Id> {
    let board = runtime::send(runtime::class_named("UIPasteboard"), "generalPasteboard", &[]);
    let class = runtime::class_named("NSItemProvider");
    ["string", "URL", "image", "color"]
        .iter()
        .map(|&name| runtime::send(board, name, &[]))
        .filter(|&value| value != 0)
        .map(|value| {
            let made = runtime::send(class, "alloc", &[]);
            counted::autorelease(runtime::send(made, "initWithObject:", &[value]))
        })
        .collect()
}

extern "C" fn paste(this: Id, _: Sel, _sender: Id) {
    let receiver = get_id(this, "target");
    if receiver == 0 || !has_content() {
        return;
    }
    let list = collections::array_autoreleased(&providers());
    if runtime::responds(receiver, "canPasteItemProviders:")
        && runtime::send(receiver, "canPasteItemProviders:", &[list]) & 0xFF == 0
    {
        return;
    }
    if runtime::responds(receiver, "pasteItemProviders:") {
        runtime::send(receiver, "pasteItemProviders:", &[list]);
    } else if runtime::responds(receiver, "paste:") {
        runtime::send(receiver, "paste:", &[this]);
    }
}
