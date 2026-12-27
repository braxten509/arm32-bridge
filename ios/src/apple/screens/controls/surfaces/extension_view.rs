//! `UIBackgroundExtensionView`: mirrored, blurred content extended under surrounding bars.
//!
//! Used by `super::register`. Uses `screens::views`, `controls::helpers`, `graphics::{geometry, layers}`,
//! `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the properties, layout, the mirroring layers, and the blur over the edges.
//!
//! The mirrors are `CAReplicatorLayer`s nested around the content, one for each edge, so they stay live.

use super::super::helpers::{get_id, new_view_named, super_init_frame, view_class};
use crate::apple::graphics::geometry::{Rect, Transform3D, IDENTITY};
use crate::apple::graphics::layers::{affine_to_3d, send_struct, show_material, Material};
use crate::apple::screens::controls::Insets;
use crate::apple::screens::views::view_state;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CONTENT: &str = "extensionContent";
const MIRRORS: &str = "extensionMirrors";
const BLURS: &str = "extensionBlurs";
const BY_HAND: &str = "extensionByHand";
const BLUR_RADIUS: f64 = 20.0;
const GREY_STEPS: usize = 17;

pub(super) fn register() {
    let mirror = view_class("_UIMirrorView", "UIView");
    class_methods(mirror, &[("layerClass", replicator_class as usize)]);
    let view = view_class("UIBackgroundExtensionView", "UIView");
    methods(
        view,
        &[
            ("initWithFrame:", init as usize),
            ("contentView", content_view as usize),
            ("setContentView:", set_content_view as usize),
            ("automaticallyPlacesContentView", places_itself as usize),
            ("setAutomaticallyPlacesContentView:", set_places_itself as usize),
            ("layoutSubviews", lay_out as usize),
            ("safeAreaInsetsDidChange", safe_area_changed as usize),
            ("didMoveToWindow", came_to_window as usize),
        ],
    );
}

extern "C" fn replicator_class(_: Class, _: Sel) -> Class {
    runtime::class_named("CAReplicatorLayer")
}

extern "C" fn init(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame)
}

extern "C" fn content_view(this: Id, _: Sel) -> Id {
    get_id(this, CONTENT)
}

/// The mirrors, outermost first, made with the content inside the innermost.
fn mirrors(view: Id) -> [Id; 4] {
    let mut made = [0; 4];
    let kept = property_get(view, MIRRORS).unwrap_or(0) as Id;
    if kept != 0 {
        let items = crate::apple::core_data::collections::array_items(kept);
        made.iter_mut().zip(items).for_each(|(place, item)| *place = item);
        return made;
    }
    let bounds = view_state(view).frame.size;
    let mut parent = view;
    for place in &mut made {
        let mirror = new_view_named("_UIMirrorView", Rect::new(0.0, 0.0, bounds.width, bounds.height));
        runtime::send(parent, "addSubview:", &[mirror]);
        *place = mirror;
        parent = mirror;
    }
    let list = crate::apple::core_data::collections::array_from(&made);
    property_set_object(view, MIRRORS, list);
    counted::release(list);
    made.iter().for_each(|&mirror| counted::release(mirror));
    made
}

extern "C" fn set_content_view(this: Id, _: Sel, content: Id) {
    let old = get_id(this, CONTENT);
    if old == content {
        return;
    }
    if old != 0 {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    property_set_object(this, CONTENT, content);
    if content != 0 {
        runtime::send(mirrors(this)[3], "addSubview:", &[content]);
    }
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn places_itself(this: Id, _: Sel) -> bool {
    property_get(this, BY_HAND).unwrap_or(0) == 0
}

extern "C" fn set_places_itself(this: Id, _: Sel, value: u8) {
    property_set(this, BY_HAND, u64::from(value & 1 == 0));
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn safe_area_changed(this: Id, _: Sel) {
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn came_to_window(this: Id, _: Sel) {
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn lay_out(this: Id, _: Sel) {
    let content = get_id(this, CONTENT);
    if content == 0 {
        return;
    }
    let size = view_state(this).frame.size;
    let insets = ask::<Insets>(this, "safeAreaInsets");
    let safe = Rect::new(
        insets.left,
        insets.top,
        (size.width - insets.left - insets.right).max(0.0),
        (size.height - insets.top - insets.bottom).max(0.0),
    );
    if places_itself(this, 0) {
        send_struct(content, "setFrame:", safe);
    }
    let place = view_state(content).frame;
    let whole = Rect::new(0.0, 0.0, size.width, size.height);
    let edges = [
        (place.origin.x, false, true),
        (place.origin.x + place.size.width, false, false),
        (place.origin.y, true, true),
        (place.origin.y + place.size.height, true, false),
    ];
    let limits = [size.width, size.width, size.height, size.height];
    for ((mirror, (line, upright, low)), limit) in mirrors(this).into_iter().zip(edges).zip(limits) {
        send_struct(mirror, "setFrame:", whole);
        let gap = if low { line } else { limit - line };
        let layer = runtime::send(mirror, "layer", &[]);
        let count: usize = if gap > 0.5 { 2 } else { 1 };
        runtime::send(layer, "setInstanceCount:", &[count]);
        send_struct(
            layer,
            "setInstanceTransform:",
            flip_about(line, upright, size.width, size.height),
        );
    }
    blur_edges(this, place, size.width, size.height);
}

/// Turns what is drawn over about the line, as a replicator counts it: from the layer's middle.
fn flip_about(line: f64, upright: bool, width: f64, height: f64) -> Transform3D {
    let mut flip = IDENTITY;
    if upright {
        flip.d = -1.0;
        flip.ty = 2.0 * (line - height / 2.0);
    } else {
        flip.a = -1.0;
        flip.tx = 2.0 * (line - width / 2.0);
    }
    affine_to_3d(flip)
}

/// A blur over each margin the mirrored content shows in.
fn blur_edges(this: Id, place: Rect, width: f64, height: f64) {
    let margins = [
        Rect::new(0.0, 0.0, width, place.origin.y),
        Rect::new(
            0.0,
            place.origin.y + place.size.height,
            width,
            height - place.origin.y - place.size.height,
        ),
        Rect::new(0.0, place.origin.y, place.origin.x, place.size.height),
        Rect::new(
            place.origin.x + place.size.width,
            place.origin.y,
            width - place.origin.x - place.size.width,
            place.size.height,
        ),
    ];
    let kept = property_get(this, BLURS).unwrap_or(0) as Id;
    let blurs = if kept == 0 {
        let made: Vec<Id> = margins.iter().map(|&margin| new_view_named("UIView", margin)).collect();
        for &blur in &made {
            runtime::send(blur, "setUserInteractionEnabled:", &[0]);
            runtime::send(this, "addSubview:", &[blur]);
        }
        let list = crate::apple::core_data::collections::array_from(&made);
        property_set_object(this, BLURS, list);
        counted::release(list);
        made.iter().for_each(|&blur| counted::release(blur));
        made
    } else {
        crate::apple::core_data::collections::array_items(kept)
    };
    let greys = (0..GREY_STEPS)
        .map(|step| step as f32 / (GREY_STEPS - 1) as f32)
        .collect();
    let material = Material {
        greys,
        strength: 1.0,
        first: true,
    };
    for (blur, margin) in blurs.into_iter().zip(margins) {
        send_struct(blur, "setFrame:", margin);
        let shown = margin.size.width > 0.5 && margin.size.height > 0.5;
        runtime::send(blur, "setHidden:", &[usize::from(!shown)]);
        let layer = runtime::send(blur, "layer", &[]);
        show_material(layer, shown.then_some((BLUR_RADIUS, &material)));
    }
}
