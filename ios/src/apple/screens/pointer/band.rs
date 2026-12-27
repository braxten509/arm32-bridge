//! `UIBandSelectionInteraction`: dragging a rectangle over things with the mouse to select them.
//!
//! Used by `super`. Uses `screens::{touch, views}`, `controls::helpers`, `graphics::geometry`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the getters, the mouse going down, moving and up, and the drawn band.

use std::sync::{Mutex, MutexGuard};

use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::color_of as colored;
use crate::apple::screens::controls::{get_id, new_view_named};
use crate::apple::screens::touch::point_in_view;
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const OBJECT_SIZE: usize = 8;
const DEEPEST: usize = 64;
/// `UIBandSelectionInteractionState`.
const POSSIBLE: u64 = 0;
const BEGAN: u64 = 1;
const SELECTING: u64 = 2;
const ENDED: u64 = 3;
/// How far the mouse moves before a band begins.
const SLOP: f64 = 4.0;
const RECT: [&str; 4] = ["bandX", "bandY", "bandWidth", "bandHeight"];

#[derive(Default)]
struct Dragging {
    interaction: Id,
    start: Point,
    band: Id,
}

static DRAGGING: Mutex<Dragging> = Mutex::new(Dragging {
    interaction: 0,
    start: Point { x: 0.0, y: 0.0 },
    band: 0,
});

fn dragging() -> MutexGuard<'static, Dragging> {
    DRAGGING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    let class = define_class("UIBandSelectionInteraction", "NSObject", OBJECT_SIZE);
    methods(
        class,
        &[
            ("initWithSelectionHandler:", init as usize),
            ("view", view_of as usize),
            ("isEnabled", enabled as usize),
            ("enabled", enabled as usize),
            ("setEnabled:", set_enabled as usize),
            ("state", state as usize),
            ("selectionRect", selection_rect as usize),
            ("initialModifierFlags", modifiers as usize),
            ("shouldBeginHandler", should_begin as usize),
            ("setShouldBeginHandler:", set_should_begin as usize),
            ("willMoveToView:", will_move as usize),
            ("didMoveToView:", did_move as usize),
        ],
    );
}

fn keep_block(this: Id, key: &'static str, block: Id) {
    let copy = match block {
        0 => 0,
        block => runtime::send(block, "copy", &[]),
    };
    property_set_object(this, key, copy);
    counted::release(copy);
}

extern "C" fn init(this: Id, _: Sel, handler: Id) -> Id {
    keep_block(this, "bandHandler", handler);
    this
}

extern "C" fn view_of(this: Id, _: Sel) -> Id {
    property_get(this, "view").unwrap_or(0) as Id
}

extern "C" fn enabled(this: Id, _: Sel) -> bool {
    property_get(this, "disabled").unwrap_or(0) == 0
}

extern "C" fn set_enabled(this: Id, _: Sel, value: u8) {
    property_set(this, "disabled", u64::from(value & 1 == 0));
}

extern "C" fn state(this: Id, _: Sel) -> u64 {
    property_get(this, "bandState").unwrap_or(POSSIBLE)
}

extern "C" fn selection_rect(this: Id, _: Sel) -> Rect {
    let [x, y, width, height] = RECT.map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
    Rect::new(x, y, width, height)
}

extern "C" fn modifiers(this: Id, _: Sel) -> u64 {
    property_get(this, "bandModifiers").unwrap_or(0)
}

extern "C" fn should_begin(this: Id, _: Sel) -> Id {
    get_id(this, "bandShouldBegin")
}

extern "C" fn set_should_begin(this: Id, _: Sel, block: Id) {
    keep_block(this, "bandShouldBegin", block);
}

extern "C" fn will_move(this: Id, _: Sel, view: Id) {
    if view == 0 && dragging().interaction == this {
        finish();
    }
}

extern "C" fn did_move(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
}

fn interaction_at(view: Id) -> Id {
    let class = runtime::class_named("UIBandSelectionInteraction");
    let mut current = view;
    for _ in 0..DEEPEST {
        if current == 0 {
            break;
        }
        let list = runtime::send(current, "interactions", &[]);
        let found = crate::apple::core_data::collections::array_items(list)
            .into_iter()
            .find(|&one| runtime::is_kind_of(one, class) && enabled(one, 0));
        if let Some(found) = found {
            return found;
        }
        current = view_state(current).superview;
    }
    0
}

/// Whether the program lets a band begin here.
fn may_begin(interaction: Id, point: Point) -> bool {
    let block = get_id(interaction, "bandShouldBegin");
    if block == 0 {
        return true;
    }
    // SAFETY: the block takes the interaction and a point and answers a boolean.
    let call: extern "C" fn(Id, Id, Point) -> u8 =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    call(block, interaction, point) & 1 != 0
}

fn tell(interaction: Id) {
    let handler = get_id(interaction, "bandHandler");
    if handler != 0 {
        // SAFETY: the handler takes the interaction.
        let call: extern "C" fn(Id, Id) = unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        call(handler, interaction);
    }
}

/// The main button went down over `view` at `point` of its window.
pub(super) fn down(view: Id, point: Point, flags: usize) {
    finish();
    let interaction = interaction_at(view);
    if interaction == 0 {
        return;
    }
    let target = view_of(interaction, 0);
    if target == 0 || !may_begin(interaction, point_in_view(target, point)) {
        return;
    }
    property_set(interaction, "bandModifiers", flags as u64);
    let mut dragging = dragging();
    dragging.interaction = interaction;
    dragging.start = point;
}

/// The mouse moved with the button down.
pub(super) fn drag(point: Point) {
    let (interaction, start, band) = {
        let dragging = dragging();
        (dragging.interaction, dragging.start, dragging.band)
    };
    if interaction == 0 {
        return;
    }
    if state(interaction, 0) == POSSIBLE && (point.x - start.x).hypot(point.y - start.y) < SLOP {
        return;
    }
    let view = view_of(interaction, 0);
    if view == 0 {
        return;
    }
    let (from, to) = (point_in_view(view, start), point_in_view(view, point));
    let area = Rect::new(
        from.x.min(to.x),
        from.y.min(to.y),
        (to.x - from.x).abs(),
        (to.y - from.y).abs(),
    );
    let numbers = [area.origin.x, area.origin.y, area.size.width, area.size.height];
    for (key, number) in RECT.into_iter().zip(numbers) {
        property_set(interaction, key, number.to_bits());
    }
    let first = state(interaction, 0) == POSSIBLE;
    property_set(interaction, "bandState", if first { BEGAN } else { SELECTING });
    let band = match band {
        0 => show_band(view),
        band => band,
    };
    send_struct(band, "setFrame:", area);
    tell(interaction);
}

fn show_band(view: Id) -> Id {
    let band = new_view_named("UIView", Rect::default());
    runtime::send(band, "setUserInteractionEnabled:", &[0]);
    runtime::send(band, "setBackgroundColor:", &[colored([0.0, 0.48, 1.0, 0.18])]);
    let layer = runtime::send(band, "layer", &[]);
    let edge = runtime::send(colored([0.0, 0.48, 1.0, 0.7]), "CGColor", &[]);
    runtime::send(layer, "setBorderColor:", &[edge]);
    send_struct(layer, "setBorderWidth:", 1.0_f64);
    send_struct(layer, "setZPosition:", 500.0_f64);
    runtime::send(view, "addSubview:", &[band]);
    counted::release(band);
    dragging().band = band;
    band
}

/// The button came up.
pub(super) fn finish() {
    let (interaction, band) = {
        let mut dragging = dragging();
        (
            std::mem::take(&mut dragging.interaction),
            std::mem::take(&mut dragging.band),
        )
    };
    if band != 0 {
        runtime::send(band, "removeFromSuperview", &[]);
    }
    if interaction == 0 || state(interaction, 0) == POSSIBLE {
        return;
    }
    property_set(interaction, "bandState", ENDED);
    tell(interaction);
    property_set(interaction, "bandState", POSSIBLE);
}
