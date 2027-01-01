//! What is drawn behind and over a bar's buttons: shared glass, the chosen and prominent looks, pictures and badges.
//!
//! Used by `controls::bar_layout`. Uses `super::{badges, item_settings}`, `controls::helpers`,
//! `graphics`, `screens::traits` and `apple_objects::runtime`.
//!
//! Apps built for iOS 26 or later get glass capsules behind neighboring items, as that system draws them; a
//! prominent item is filled with the tint color there.
//!
//! Main parts, in order: what bars use, shared backgrounds, one item's looks, and choosing by tapping.

use super::badges;
use super::item_settings::{self, offset_of};
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::drawing::{color_rgba, make_color};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::bar_appearances::{self, Button};
use crate::apple::screens::controls::helpers::{
    frame_of, get_flag, get_id, new_view_named, reads_leftwards, set_frame,
};
use crate::apple::screens::traits::is_dark_for;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::linked_sdk::built_with_sdk_at_least;

/// `UIBarButtonItemStyleProminent`, once called done.
pub(in crate::apple::screens::controls) const PROMINENT: u64 = 2;
/// The system whose bars are glass.
const GLASS_SYSTEM: u32 = 26;
const CAPSULE_ROOM: f64 = 4.0;
const TOUCH_UP_INSIDE: usize = 1 << 6;

/// An item a bar shows, the view it shows it in, and where.
pub(in crate::apple::screens::controls) struct Placed {
    pub(in crate::apple::screens::controls) item: Id,
    pub(in crate::apple::screens::controls) view: Id,
}

/// Whether a bar shows this item at all.
pub(in crate::apple::screens::controls) fn is_shown(item: Id) -> bool {
    !get_flag(item, "hidden", false)
}

/// Draws what belongs to the items of one bar, after their views are in it.
pub(in crate::apple::screens::controls) fn decorate(bar: Id, placed: &[Placed]) {
    // With the newer looks `bar_glass` puts real glass there instead.
    if built_with_sdk_at_least(GLASS_SYSTEM) && !newer_looks() {
        shared_backgrounds(bar, placed);
    }
    let turned = reads_leftwards(bar);
    for one in placed {
        item_looks(bar, one);
        let badge = get_id(one.item, "badge");
        if badge != 0 {
            badges::draw(bar, badge, frame_of(one.view), turned);
        }
    }
}

fn color(rgba: [f64; 4]) -> Id {
    counted::autorelease(make_color(rgba))
}

/// A part of the bar's own, under the view `above`.
fn part_under(bar: Id, above: Id, class: &str, frame: Rect) -> Id {
    let view = new_view_named(class, frame);
    property_set(view, "barManaged", 1);
    runtime::send(view, "setUserInteractionEnabled:", &[0]);
    runtime::send(bar, "insertSubview:belowSubview:", &[view, above]);
    counted::release(view);
    view
}

fn round(view: Id, radius: f64) {
    let layer = runtime::send(view, "layer", &[]);
    send_struct(layer, "setCornerRadius:", radius);
}

/// Neighboring items that share a background get one glass capsule.
fn shared_backgrounds(bar: Id, placed: &[Placed]) {
    let joins = |one: &Placed| get_flag(one.item, "sharesBackground", true) && !prominent(one.item);
    let glass = |one: &Placed| !get_flag(one.item, "hidesSharedBackground", false) && !prominent(one.item);
    let mut runs: Vec<(Id, Rect)> = Vec::new();
    let mut open = false;
    for one in placed {
        if !glass(one) {
            open = false;
            continue;
        }
        let frame = frame_of(one.view);
        match runs.last_mut() {
            // Neighbors stand a few points apart.
            Some((_, run)) if open && joins(one) && gap(*run, frame) <= 16.0 => *run = union(*run, frame),
            _ => runs.push((one.view, frame)),
        }
        open = joins(one);
    }
    let bar_width = frame_of(bar).size.width;
    let dark = is_dark_for(bar);
    for (above, run) in runs {
        let tall = run.size.height.max(32.0) + CAPSULE_ROOM;
        let wide = run.size.width.max(tall) + CAPSULE_ROOM;
        let middle = (
            run.origin.x + run.size.width / 2.0,
            run.origin.y + run.size.height / 2.0,
        );
        let left = middle.0 - wide / 2.0;
        let left = if bar_width > 0.0 {
            left.clamp(0.0, (bar_width - wide).max(0.0))
        } else {
            left
        };
        let frame = Rect::new(left, middle.1 - tall / 2.0, wide, tall);
        let view = part_under(bar, above, "UIView", frame);
        let fill = if dark {
            [0.45, 0.45, 0.47, 0.32]
        } else {
            [1.0, 1.0, 1.0, 0.72]
        };
        runtime::send(view, "setBackgroundColor:", &[color(fill)]);
        round(view, tall / 2.0);
        let layer = runtime::send(view, "layer", &[]);
        send_struct(layer, "setBorderWidth:", 0.5f64);
        let edge = color(if dark {
            [1.0, 1.0, 1.0, 0.16]
        } else {
            [0.0, 0.0, 0.0, 0.08]
        });
        runtime::send(layer, "setBorderColor:", &[runtime::send(edge, "CGColor", &[])]);
    }
}

fn gap(run: Rect, next: Rect) -> f64 {
    let after = next.origin.x - (run.origin.x + run.size.width);
    let before = run.origin.x - (next.origin.x + next.size.width);
    after.max(before)
}

fn union(one: Rect, other: Rect) -> Rect {
    let left = one.origin.x.min(other.origin.x);
    let top = one.origin.y.min(other.origin.y);
    let right = (one.origin.x + one.size.width).max(other.origin.x + other.size.width);
    let bottom = (one.origin.y + one.size.height).max(other.origin.y + other.size.height);
    Rect::new(left, top, right - left, bottom - top)
}

fn prominent(item: Id) -> bool {
    built_with_sdk_at_least(GLASS_SYSTEM) && property_get(item, "style") == Some(PROMINENT)
}

fn item_looks(bar: Id, one: &Placed) {
    let Placed { item, view } = *one;
    if item == 0 {
        return;
    }
    let frame = frame_of(view);
    let tint = runtime::send(view, "tintColor", &[]);
    // The bar's appearance has a say where the item has none.
    let kind = match property_get(item, "style") {
        Some(PROMINENT) => Button::Done,
        _ => Button::Plain,
    };
    let state = bar_appearances::button_state(bar, kind);
    let picture = match get_id(item, item_settings::USUAL_BACKGROUND) {
        0 => bar_appearances::object(state, "backgroundImage"),
        own => own,
    };
    if picture != 0 {
        let drop = item_settings::number_of(item, item_settings::BACKGROUND_DROP);
        let place = Rect::new(
            frame.origin.x,
            frame.origin.y + drop,
            frame.size.width,
            frame.size.height,
        );
        let behind = part_under(bar, view, "UIImageView", place);
        runtime::send(behind, "setImage:", &[picture]);
    }
    if get_flag(item, "selected", false) {
        let behind = part_under(bar, view, "UIView", frame);
        let [red, green, blue, _] = color_rgba(tint).unwrap_or([0.0, 0.48, 1.0, 1.0]);
        runtime::send(behind, "setBackgroundColor:", &[color([red, green, blue, 0.18])]);
        round(behind, frame.size.height / 2.0);
    }
    if prominent(item) {
        let bar_width = frame_of(bar).size.width;
        let tall = frame.size.height + CAPSULE_ROOM;
        let wide = frame.size.width.max(tall) + CAPSULE_ROOM;
        let left = frame.origin.x - (wide - frame.size.width) / 2.0;
        let left = if bar_width > 0.0 {
            left.clamp(0.0, (bar_width - wide).max(0.0))
        } else {
            left
        };
        let place = Rect::new(left, frame.origin.y - CAPSULE_ROOM / 2.0, wide, tall);
        let behind = part_under(bar, view, "UIView", place);
        runtime::send(behind, "setBackgroundColor:", &[tint]);
        round(behind, tall / 2.0);
        if get_id(item, "customView") == 0 {
            let white = runtime::send(runtime::class_named("UIColor"), "whiteColor", &[]);
            runtime::send(view, "setTintColor:", &[white]);
            runtime::send(view, "setTitleColor:forState:", &[white, 0]);
        }
    }
    shift(view, offset_of(item, item_settings::TITLE_SHIFT));
    if state != 0 {
        let by = item_settings::Offset {
            horizontal: item_settings::number_of(state, "titlePositionAdjustment"),
            vertical: item_settings::number_of(state, "titlePositionVertical"),
        };
        shift(view, by);
    }
    if get_flag(item, "changesSelectionAsPrimaryAction", false) && get_id(item, "menu") == 0 {
        let toggle = [bar, runtime::sel("gamebridgeToggleSelection:"), TOUCH_UP_INSIDE];
        runtime::send(view, "addTarget:action:forControlEvents:", &toggle);
    }
}

/// The back button's own picture and title shift, set on the item it stands for.
pub(in crate::apple::screens::controls) fn back_looks(bar: Id, item: Id, view: Id) {
    if item == 0 {
        return;
    }
    let frame = frame_of(view);
    let picture = get_id(item, item_settings::USUAL_BACK_BACKGROUND);
    if picture != 0 {
        let drop = item_settings::number_of(item, item_settings::BACK_BACKGROUND_DROP);
        let place = Rect::new(
            frame.origin.x,
            frame.origin.y + drop,
            frame.size.width,
            frame.size.height,
        );
        let behind = part_under(bar, view, "UIImageView", place);
        runtime::send(behind, "setImage:", &[picture]);
    }
    shift(view, offset_of(item, item_settings::BACK_TITLE_SHIFT));
}

fn shift(view: Id, by: item_settings::Offset) {
    if by.horizontal != 0.0 || by.vertical != 0.0 {
        let frame = frame_of(view);
        let place = Rect::new(
            frame.origin.x + by.horizontal,
            frame.origin.y + by.vertical,
            frame.size.width,
            frame.size.height,
        );
        set_frame(view, place);
    }
}

/// A tap on an item that is a toggle chooses it or lets it go.
pub(super) extern "C" fn toggle_selection(_: Id, _: runtime::Sel, button: Id) {
    let item = get_id(button, "barItem");
    if item != 0 {
        property_set(item, "selected", u64::from(!get_flag(item, "selected", false)));
        super::changed();
    }
}
