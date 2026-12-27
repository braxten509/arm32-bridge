//! Tooltips: `UIToolTipInteraction`, its configuration, and a control's `toolTip`.
//!
//! Used by `super`. Uses `screens::{touch, views}`, `controls::helpers`, `graphics::geometry`,
//! `core_data::{run_loop, string}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, controls' tooltips, resting over a view, and the label.

use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::{run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::color_of as colored;
use crate::apple::screens::controls::{get_id, new_view_named};
use crate::apple::screens::touch::point_in_view;
use crate::apple::screens::views::{key_window, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Fill, Make};
use crate::apple::shared::described::Kind::{Copied, Flag, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// How long the pointer rests before the tooltip comes.
const REST_SECONDS: f64 = 0.6;
const DEEPEST: usize = 64;
const PADDING: f64 = 7.0;
const WIDEST: f64 = 260.0;
/// How far below the pointer the label comes.
const BELOW: f64 = 20.0;

const CLASSES: &[Described] = &[
    Described {
        name: "UIToolTipConfiguration",
        properties: &[("toolTip", Copied)],
        of_class: &[("configurationWithToolTip:", Make(&["toolTip"]))],
        ..BARE
    },
    Described {
        name: "UIToolTipInteraction",
        properties: &[
            ("defaultToolTip", Copied),
            ("delegate", Weak),
            ("view", Weak),
            ("enabled", Flag(true)),
        ],
        of_object: &[("initWithDefaultToolTip:", Fill(&["defaultToolTip"]))],
        ..BARE
    },
];

#[derive(Default)]
struct Resting {
    interaction: Id,
    label: Id,
    point: Point,
    /// Grows each time the pointer comes to another view, so an old timer does nothing.
    turn: u64,
}

static RESTING: Mutex<Resting> = Mutex::new(Resting {
    interaction: 0,
    label: 0,
    point: Point { x: 0.0, y: 0.0 },
    turn: 0,
});

fn resting() -> MutexGuard<'static, Resting> {
    RESTING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    describe(CLASSES);
    let configuration = runtime::class_named("UIToolTipConfiguration");
    crate::apple::shared::object::class_methods(
        configuration,
        &[("configurationWithToolTip:inRect:", with_rect as usize)],
    );
    methods(configuration, &[("sourceRect", source_rect as usize)]);
    methods(
        runtime::class_named("UIToolTipInteraction"),
        &[
            ("didMoveToView:", did_move as usize),
            ("willMoveToView:", will_move as usize),
        ],
    );
    methods(
        runtime::class_named("UIControl"),
        &[
            ("toolTip", tool_tip as usize),
            ("setToolTip:", set_tool_tip as usize),
            ("toolTipInteraction", tool_tip_interaction as usize),
        ],
    );
}

const SOURCE: [&str; 4] = ["sourceX", "sourceY", "sourceWidth", "sourceHeight"];

extern "C" fn with_rect(class: runtime::Class, _: Sel, text: Id, rect: Rect) -> Id {
    let made = counted::autorelease(runtime::alloc_instance(class));
    runtime::send(made, "setToolTip:", &[text]);
    let numbers = [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height];
    for (key, number) in SOURCE.into_iter().zip(numbers) {
        property_set(made, key, number.to_bits());
    }
    made
}

/// The area the tooltip belongs to; the empty rectangle means the whole view.
extern "C" fn source_rect(this: Id, _: Sel) -> Rect {
    let [x, y, width, height] = SOURCE.map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
    Rect::new(x, y, width, height)
}

extern "C" fn did_move(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
}

extern "C" fn will_move(this: Id, _: Sel, view: Id) {
    if view == 0 && resting().interaction == this {
        left();
    }
}

// ----- Controls -----

extern "C" fn tool_tip(this: Id, _: Sel) -> Id {
    match get_id(this, "toolTipInteraction") {
        0 => 0,
        interaction => runtime::send(interaction, "defaultToolTip", &[]),
    }
}

extern "C" fn set_tool_tip(this: Id, _: Sel, text: Id) {
    let interaction = tool_tip_interaction(this, 0);
    runtime::send(interaction, "setDefaultToolTip:", &[text]);
}

extern "C" fn tool_tip_interaction(this: Id, _: Sel) -> Id {
    let known = get_id(this, "toolTipInteraction");
    if known != 0 {
        return known;
    }
    let class = runtime::class_named("UIToolTipInteraction");
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set_object(this, "toolTipInteraction", made);
    runtime::send(this, "addInteraction:", &[made]);
    counted::release(made);
    made
}

// ----- Resting -----

fn interaction_at(view: Id) -> Id {
    let class = runtime::class_named("UIToolTipInteraction");
    let mut current = view;
    for _ in 0..DEEPEST {
        if current == 0 {
            break;
        }
        let list = runtime::send(current, "interactions", &[]);
        let found = crate::apple::core_data::collections::array_items(list)
            .into_iter()
            .find(|&one| runtime::is_kind_of(one, class) && runtime::send(one, "isEnabled", &[]) & 0xFF != 0);
        if let Some(found) = found {
            return found;
        }
        current = view_state(current).superview;
    }
    0
}

/// The pointer is over `view`: a tooltip comes once it rests there.
pub(super) fn moved(view: Id, point: Point) {
    let interaction = interaction_at(view);
    let turn = {
        let mut resting = resting();
        resting.point = point;
        if resting.interaction == interaction {
            return;
        }
        resting.interaction = interaction;
        resting.turn += 1;
        resting.turn
    };
    hide();
    if interaction != 0 {
        run_loop::post_after(REST_SECONDS, Box::new(move || rested(turn)));
    }
}

fn rested(turn: u64) {
    let (interaction, point) = {
        let resting = resting();
        if resting.turn != turn || resting.interaction == 0 {
            return;
        }
        (resting.interaction, resting.point)
    };
    let view = property_get(interaction, "view").unwrap_or(0) as Id;
    let window = key_window();
    if view == 0 || window == 0 {
        return;
    }
    let mut text = runtime::send(interaction, "defaultToolTip", &[]);
    let delegate = property_get(interaction, "delegate").unwrap_or(0) as Id;
    let name = "toolTipInteraction:configurationAtPoint:";
    if delegate != 0 && runtime::responds(delegate, name) {
        let configuration = ask_delegate(delegate, name, interaction, point_in_view(view, point));
        text = match configuration {
            0 => 0,
            configuration => runtime::send(configuration, "toolTip", &[]),
        };
    }
    if text != 0 && !string::get(text).is_empty() {
        show(window, text, point);
    }
}

fn ask_delegate(delegate: Id, name: &str, interaction: Id, point: Point) -> Id {
    let selector = runtime::sel(name);
    let Some(found) = runtime::imp_to_tell(delegate, selector) else {
        return 0;
    };
    // SAFETY: the delegate method takes the interaction and a point and answers a configuration.
    let ask: extern "C" fn(Id, Sel, Id, Point) -> Id = unsafe { std::mem::transmute(found) };
    ask(delegate, selector, interaction, point)
}

fn show(window: Id, text: Id, point: Point) {
    let label = new_view_named("UILabel", Rect::new(0.0, 0.0, WIDEST, 20.0));
    runtime::send(label, "setText:", &[text]);
    runtime::send(label, "setNumberOfLines:", &[0]);
    runtime::send(label, "setTextAlignment:", &[1]);
    let font_class = runtime::class_named("UIFont");
    let selector = runtime::sel("systemFontOfSize:");
    if let Some(found) = runtime::imp_for(font_class, selector) {
        // SAFETY: the class method takes a size and answers a font.
        let font: extern "C" fn(runtime::Class, Sel, f64) -> Id = unsafe { std::mem::transmute(found) };
        runtime::send(label, "setFont:", &[font(font_class, selector, 13.0)]);
    }
    let fits = fitting_size(label);
    let bounds = view_state(window).frame.size;
    let size = Size {
        width: (fits.width + 2.0 * PADDING).min(bounds.width),
        height: fits.height + PADDING,
    };
    let x = (point.x - size.width / 2.0).clamp(0.0, (bounds.width - size.width).max(0.0));
    let below = point.y + BELOW;
    let y = if below + size.height > bounds.height {
        point.y - BELOW - size.height
    } else {
        below
    };
    send_struct(label, "setFrame:", Rect::new(x, y, size.width, size.height));
    runtime::send(label, "setBackgroundColor:", &[colored([0.18, 0.18, 0.2, 0.95])]);
    runtime::send(label, "setTextColor:", &[colored([1.0, 1.0, 1.0, 1.0])]);
    let layer = runtime::send(label, "layer", &[]);
    send_struct(layer, "setCornerRadius:", 6.0_f64);
    runtime::send(layer, "setMasksToBounds:", &[1]);
    send_struct(layer, "setZPosition:", 9_000.0_f64);
    runtime::send(label, "setUserInteractionEnabled:", &[0]);
    runtime::send(window, "addSubview:", &[label]);
    counted::release(label);
    resting().label = label;
}

fn fitting_size(label: Id) -> Size {
    let selector = runtime::sel("sizeThatFits:");
    let Some(found) = runtime::imp_for(label, selector) else {
        return Size {
            width: WIDEST,
            height: 18.0,
        };
    };
    // SAFETY: `sizeThatFits:` takes and answers a size.
    let fits: extern "C" fn(Id, Sel, Size) -> Size = unsafe { std::mem::transmute(found) };
    fits(
        label,
        selector,
        Size {
            width: WIDEST,
            height: 1000.0,
        },
    )
}

fn hide() {
    let label = std::mem::take(&mut resting().label);
    if label != 0 {
        runtime::send(label, "removeFromSuperview", &[]);
    }
}

/// The pointer left, or a button went down.
pub(super) fn left() {
    {
        let mut resting = resting();
        resting.interaction = 0;
        resting.turn += 1;
    }
    hide();
}
