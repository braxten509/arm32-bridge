//! Layer visual properties, shadow/border/mask tracking, and drawing-context hooks.
//!
//! Used by `super::register`, `super::{hierarchy, subclasses}`, `graphics::{drawing, pictures,
//! animation}`. Uses `super::{actions, state}`, `super::super::{drawing, geometry}`,
//! `crate::apple::core_data::string`, `crate::apple::shared::{object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default constants and path/mask tracking tables, `Looks` struct, public
//! visual getters (`opacity`, `hidden`, `masks`, `background`, `contents`, `looks`, `path_holders`,
//! `mask_owner`), `register`, shared `hold_path` helper, and Objective-C appearance methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::super::drawing;
use super::super::geometry::Size;
use super::actions::{begin_change, end_change};
use super::state::{get_f64, view_of};
use crate::apple::core_data::string;
use crate::apple::shared::object::{methods, tells_itself};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEFAULT_SHADOW_RADIUS: f64 = 3.0;
const DEFAULT_SHADOW_OFFSET_Y: f64 = -3.0;
/// `kCALayerMinXMinYCorner` and the other corners, as seen on iOS, where y goes down.
pub const TOP_LEFT: u8 = 1;
pub const TOP_RIGHT: u8 = 2;
pub const BOTTOM_LEFT: u8 = 4;
pub const BOTTOM_RIGHT: u8 = 8;
const ALL_CORNERS: u8 = TOP_LEFT | TOP_RIGHT | BOTTOM_LEFT | BOTTOM_RIGHT;
const OPAQUE_BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

/// Maps each `CGPath` to the layers holding it (shape paths and shadow paths) so in-place edits mark them dirty.
static PATH_HOLDERS: Mutex<Option<HashMap<Id, Vec<(Id, &'static str)>>>> = Mutex::new(None);
/// Avoids locking `PATH_HOLDERS` on every `CGPath` point edit when no layer references a path.
static HAS_PATH_HOLDERS: AtomicBool = AtomicBool::new(false);

/// Maps a mask layer back to the layer that owns it so mask edits invalidate the owner in `pictures`.
static MASK_OWNERS: Mutex<Option<HashMap<Id, Id>>> = Mutex::new(None);

/// How a layer's rounded edge, border, shadow, and mask look (using Core Animation's defaults until set).
#[derive(Clone, Debug, PartialEq)]
pub struct Looks {
    pub corner_radius: f64,
    /// The corners that stay square (`CACornerMask`'s bits, see `TOP_LEFT`).
    pub square_corners: u8,
    /// Colour (straight RGBA) and width, when visible.
    pub border: Option<([f64; 4], f64)>,
    /// Colour (with `shadowOpacity` baked into alpha), blur radius, offset, and `shadowPath` (`0` for none).
    pub shadow: Option<([f64; 4], f64, (f64, f64), Id)>,
    pub mask: Id,
}

/// Returns the layers currently referencing `path` as a shape path or shadow path.
pub fn path_holders(path: Id) -> Vec<Id> {
    if !HAS_PATH_HOLDERS.load(Ordering::Acquire) {
        return Vec::new();
    }
    PATH_HOLDERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|holders| holders.get(&path))
        .map_or_else(Vec::new, |list| list.iter().map(|&(layer, _)| layer).collect())
}

/// Returns the layer whose `mask` property is `mask`, or `0` if none is known.
pub fn mask_owner(mask: Id) -> Id {
    MASK_OWNERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|owners| owners.get(&mask))
        .copied()
        .unwrap_or(0)
}

/// Reports whether `layer`'s contents are drawn flipped vertically (`!isGeometryFlipped`).
pub fn contents_are_flipped(layer: Id) -> bool {
    layer_contents_are_flipped(layer, 0)
}

/// Returns the layer's opacity (`0.0..=1.0`, delegating to a backing view's `alpha`).
pub fn opacity(layer: Id) -> f64 {
    layer_opacity(layer, 0) as f64
}

/// Reports whether the layer (or its backing view) is hidden.
pub fn hidden(layer: Id) -> bool {
    layer_hidden(layer, 0)
}

/// Reports whether the layer clips sublayers to its bounds (`masksToBounds` / `clipsToBounds`).
pub fn masks(layer: Id) -> bool {
    layer_masks(layer, 0)
}

/// Returns the layer's background `CGColor` / `UIColor` (`0` if unset).
pub fn background(layer: Id) -> Id {
    layer_background(layer, 0)
}

/// Returns what the layer's `contents` shows (`0` if unset): for an `IOSurface`, its picture.
pub fn contents(layer: Id) -> Id {
    match property_get(layer, "surfacePicture") {
        Some(picture) if picture != 0 => picture as Id,
        _ => layer_contents(layer, 0),
    }
}

extern "C" fn layer_contents(this: Id, _: Sel) -> Id {
    property_get(this, "contents").unwrap_or(0) as Id
}

/// Returns `contentsGravity`'s name (`"resize"` until set by the app).
pub fn contents_gravity(layer: Id) -> String {
    match layer_contents_gravity(layer, 0) {
        0 => "resize".into(),
        name => string::get(name),
    }
}

extern "C" fn layer_gravity_name(this: Id, selector: Sel) -> Id {
    match layer_contents_gravity(this, selector) {
        0 => string::make("resize"),
        name => name,
    }
}

/// How a layer shows outside its time, and how its corners bend: words Apple starts with.
extern "C" fn layer_fill_mode(this: Id, selector: Sel) -> Id {
    match kept_fill_mode(this, selector) {
        0 => string::make("removed"),
        name => name,
    }
}

extern "C" fn layer_corner_curve(this: Id, selector: Sel) -> Id {
    match kept_corner_curve(this, selector) {
        0 => string::make("continuous"),
        name => name,
    }
}

define_property!(kept_fill_mode, layer_set_fill_mode, "layerFillMode", copy, 0);
define_property!(kept_corner_curve, layer_set_corner_curve, "layerCornerCurve", copy, 0);

/// Returns the layer's `contentsScale`.
pub fn contents_scale(layer: Id) -> f64 {
    layer_contents_scale(layer, 0)
}

/// Reports whether the layer shows when rotated away from the viewer (`isDoubleSided`).
pub fn double_sided(layer: Id) -> bool {
    layer_double_sided(layer, 0)
}

/// Reports whether the layer rasterizes as a group (`shouldRasterize`).
pub fn rasterizes(layer: Id) -> bool {
    layer_rasterizes(layer, 0)
}

/// Reads the layer's corner radius, border, shadow, and mask settings as one snapshot.
pub fn looks(layer: Id) -> Looks {
    // Borders and shadows default to opaque black until explicitly set (`nil` clears them).
    let colour = |key: &'static str| match property_get(layer, key) {
        None => Some(OPAQUE_BLACK),
        Some(color) => drawing::color_rgba(color as Id),
    };
    let width = layer_border_width(layer, 0);
    let border = colour("borderColor")
        .filter(|color| width > 0.0 && color[3] > 0.0)
        .map(|color| (color, width));
    let shadow_alpha = layer_shadow_opacity(layer, 0) as f64;
    let shadow = colour("shadowColor")
        .map(|[red, green, blue, alpha]| [red, green, blue, alpha * shadow_alpha.clamp(0.0, 1.0)])
        .filter(|color| color[3] > 0.0)
        .map(|color| {
            let offset = layer_shadow_offset(layer, 0);
            (
                color,
                layer_shadow_radius(layer, 0).max(0.0),
                (offset.width, offset.height),
                layer_shadow_path(layer, 0),
            )
        });
    let square_corners = !(layer_masked_corners(layer, 0) as u8) & ALL_CORNERS;
    Looks {
        corner_radius: match square_corners {
            ALL_CORNERS => 0.0,
            _ => layer_corner_radius(layer, 0).max(0.0),
        },
        square_corners,
        border,
        shadow,
        mask: layer_mask(layer, 0),
    }
}

/// Registers `CALayer` visual properties, shadow/mask hooks, and `-renderInContext:` / `-drawInContext:`.
pub(super) fn register(layer: Class) {
    tells_itself(layer, &["contentsScale"]);
    methods(
        layer,
        &[
            ("opacity", layer_opacity as usize),
            ("setOpacity:", layer_set_opacity as usize),
            ("isHidden", layer_hidden as usize),
            ("setHidden:", layer_set_hidden as usize),
            ("backgroundColor", layer_background as usize),
            ("setBackgroundColor:", layer_set_background as usize),
            ("masksToBounds", layer_masks as usize),
            ("setMasksToBounds:", layer_set_masks as usize),
            ("cornerRadius", layer_corner_radius as usize),
            ("setCornerRadius:", layer_set_corner_radius as usize),
            ("maskedCorners", layer_masked_corners as usize),
            ("setMaskedCorners:", layer_set_masked_corners as usize),
            ("borderWidth", layer_border_width as usize),
            ("setBorderWidth:", layer_set_border_width as usize),
            ("borderColor", layer_border_color as usize),
            ("setBorderColor:", layer_set_border_color as usize),
            ("shadowOpacity", layer_shadow_opacity as usize),
            ("setShadowOpacity:", layer_set_shadow_opacity as usize),
            ("shadowRadius", layer_shadow_radius as usize),
            ("setShadowRadius:", layer_set_shadow_radius as usize),
            ("shadowOffset", layer_shadow_offset as usize),
            ("setShadowOffset:", layer_set_shadow_offset as usize),
            ("shadowColor", layer_shadow_color as usize),
            ("setShadowColor:", layer_set_shadow_color as usize),
            ("shadowPath", layer_shadow_path as usize),
            ("setShadowPath:", layer_set_shadow_path as usize),
            ("shouldRasterize", layer_rasterizes as usize),
            ("setShouldRasterize:", layer_set_rasterizes as usize),
            ("rasterizationScale", layer_rasterization_scale as usize),
            ("setRasterizationScale:", layer_set_rasterization_scale as usize),
            ("mask", layer_mask as usize),
            ("setMask:", layer_set_mask as usize),
            ("contents", layer_contents as usize),
            ("setContents:", super::display::set_contents as usize),
            ("contentsGravity", layer_gravity_name as usize),
            ("setContentsGravity:", layer_set_contents_gravity as usize),
            ("fillMode", layer_fill_mode as usize),
            ("setFillMode:", layer_set_fill_mode as usize),
            ("cornerCurve", layer_corner_curve as usize),
            ("setCornerCurve:", layer_set_corner_curve as usize),
            ("contentsScale", layer_contents_scale as usize),
            ("setContentsScale:", layer_set_contents_scale as usize),
            ("isGeometryFlipped", layer_geometry_flipped as usize),
            ("setGeometryFlipped:", layer_set_geometry_flipped as usize),
            ("contentsAreFlipped", layer_contents_are_flipped as usize),
            ("name", layer_name as usize),
            ("setName:", layer_set_name as usize),
            ("isDoubleSided", layer_double_sided as usize),
            ("setDoubleSided:", layer_set_double_sided as usize),
            ("needsDisplayOnBoundsChange", layer_bounds_redraw as usize),
            ("setNeedsDisplayOnBoundsChange:", layer_set_bounds_redraw as usize),
            ("renderInContext:", layer_render_in_context as usize),
            ("drawInContext:", layer_draw_in_context as usize),
        ],
    );
}

/// Records that `layer` now holds `path` under `key`, detaching any previously held path.
pub(super) fn hold_path(layer: Id, key: &'static str, path: Id) {
    let previous = property_get(layer, key).unwrap_or(0) as Id;
    let mut holders = PATH_HOLDERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let holders = holders.get_or_insert_with(HashMap::new);
    if let Some(list) = holders.get_mut(&previous) {
        list.retain(|&held| held != (layer, key));
        if list.is_empty() {
            holders.remove(&previous);
        }
    }
    if path != 0 {
        holders.entry(path).or_default().push((layer, key));
    }
    HAS_PATH_HOLDERS.store(!holders.is_empty(), Ordering::Release);
}

pub(super) extern "C" fn layer_opacity(this: Id, _: Sel) -> f32 {
    match view_of(this) {
        0 => property_get(this, "opacity").map(f64::from_bits).unwrap_or(1.0) as f32,
        view => property_get(view, "alpha").map(f64::from_bits).unwrap_or(1.0) as f32,
    }
}

pub(super) extern "C" fn layer_set_opacity(this: Id, _: Sel, value: f32) {
    let clamped = (value as f64).clamp(0.0, 1.0);
    let action = begin_change(this, "opacity");
    match view_of(this) {
        0 => property_set(this, "opacity", clamped.to_bits()),
        view => property_set(view, "alpha", clamped.to_bits()),
    }
    end_change(this, "opacity", action);
}

extern "C" fn layer_hidden(this: Id, _: Sel) -> bool {
    let owner = match view_of(this) {
        0 => this,
        view => view,
    };
    property_get(owner, "hidden").unwrap_or(0) != 0
}

extern "C" fn layer_set_hidden(this: Id, _: Sel, value: u8) {
    let owner = match view_of(this) {
        0 => this,
        view => view,
    };
    property_set(owner, "hidden", (value != 0) as u64);
}

/// `CGColor` values are stored as `UIColor` objects (which `drawing` reads directly).
extern "C" fn layer_background(this: Id, _: Sel) -> Id {
    match view_of(this) {
        0 => property_get(this, "backgroundColor").unwrap_or(0) as Id,
        view => property_get(view, "background").unwrap_or(0) as Id,
    }
}

extern "C" fn layer_set_background(this: Id, _: Sel, color: Id) {
    let action = begin_change(this, "backgroundColor");
    match view_of(this) {
        0 => property_set_object(this, "backgroundColor", color),
        view => property_set_object(view, "background", color),
    }
    end_change(this, "backgroundColor", action);
}

extern "C" fn layer_masks(this: Id, _: Sel) -> bool {
    let owner = match view_of(this) {
        0 => this,
        view => view,
    };
    property_get(owner, "clips").unwrap_or(0) != 0
}

/// `masksToBounds` maps directly onto a backing view's `clipsToBounds`.
extern "C" fn layer_set_masks(this: Id, _: Sel, value: u8) {
    let owner = match view_of(this) {
        0 => this,
        view => view,
    };
    property_set(owner, "clips", (value != 0) as u64);
}

define_property!(layer_corner_radius, layer_set_corner_radius, "cornerRadius", f64, 0.0);
define_property!(
    layer_masked_corners,
    layer_set_masked_corners,
    "maskedCorners",
    isize,
    ALL_CORNERS as isize
);
define_property!(layer_border_width, layer_set_border_width, "borderWidth", f64, 0.0);
define_property!(layer_border_color, layer_set_border_color, "borderColor", id, 0);
define_property!(
    layer_shadow_opacity,
    layer_set_shadow_opacity,
    "shadowOpacity",
    f32,
    0.0
);
define_property!(
    layer_shadow_radius,
    layer_set_shadow_radius,
    "shadowRadius",
    f64,
    DEFAULT_SHADOW_RADIUS
);
define_property!(layer_shadow_color, layer_set_shadow_color, "shadowColor", id, 0);
define_property!(layer_shadow_path, layer_store_shadow_path, "shadowPath", id, 0);
define_property!(layer_rasterizes, layer_set_rasterizes, "shouldRasterize", bool, false);
define_property!(
    layer_rasterization_scale,
    layer_set_rasterization_scale,
    "rasterizationScale",
    f64,
    1.0
);
define_property!(
    layer_contents_gravity,
    layer_set_contents_gravity,
    "contentsGravity",
    id,
    0
);
extern "C" fn layer_contents_scale(this: Id, _: Sel) -> f64 {
    property_get(this, "contentsScale").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn layer_set_contents_scale(this: Id, _: Sel, value: f64) {
    super::geometry::notify_change(this, &["contentsScale"], || {
        property_set(this, "contentsScale", value.to_bits());
    });
}
define_property!(
    layer_geometry_flipped,
    layer_set_geometry_flipped,
    "geometryFlipped",
    bool,
    false
);
define_property!(layer_name, layer_set_name, "name", id, 0);
define_property!(layer_double_sided, layer_set_double_sided, "doubleSided", bool, true);
define_property!(
    layer_bounds_redraw,
    layer_set_bounds_redraw,
    "needsDisplayOnBoundsChange",
    bool,
    false
);

extern "C" fn layer_set_shadow_path(this: Id, selector: Sel, path: Id) {
    hold_path(this, "shadowPath", path);
    layer_store_shadow_path(this, selector, path);
}

extern "C" fn layer_set_mask(this: Id, _: Sel, mask: Id) {
    property_set_object(this, "mask", mask);
    if mask != 0 {
        MASK_OWNERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(mask, this);
    }
}

extern "C" fn layer_mask(this: Id, _: Sel) -> Id {
    property_get(this, "mask").unwrap_or(0) as Id
}

/// On iOS a layer's contents are drawn flipped unless `geometryFlipped` is set.
extern "C" fn layer_contents_are_flipped(this: Id, _: Sel) -> bool {
    !layer_geometry_flipped(this, 0)
}

extern "C" fn layer_shadow_offset(this: Id, _: Sel) -> Size {
    Size {
        width: get_f64(this, "shadowOffsetX", 0.0),
        height: get_f64(this, "shadowOffsetY", DEFAULT_SHADOW_OFFSET_Y),
    }
}

extern "C" fn layer_set_shadow_offset(this: Id, _: Sel, size: Size) {
    property_set(this, "shadowOffsetX", size.width.to_bits());
    property_set(this, "shadowOffsetY", size.height.to_bits());
}

/// `-renderInContext:` renders the layer tree into `context` via `drawing::render_layer`.
extern "C" fn layer_render_in_context(this: Id, _: Sel, context: Id) {
    drawing::render_layer(context, this);
}

/// `CALayer`'s default `-drawInContext:` delegates to `-drawLayer:inContext:` if implemented.
extern "C" fn layer_draw_in_context(this: Id, _: Sel, context: Id) {
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, "drawLayer:inContext:") {
        runtime::send(delegate, "drawLayer:inContext:", &[this, context]);
    }
}
