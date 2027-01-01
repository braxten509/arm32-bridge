//! Reads a `CALayer`'s renderable state and transforms for `-[CALayer renderInContext:]`.
//!
//! Used by `super::draw` (to paint layers solely from gathered data) and `super::snapshot_cache`
//! (to fingerprint the exact same inputs so cached snapshots stay sound).
//!
//! Uses `crate::apple::graphics::{geometry, layers}`, `crate::apple::shared::bridge_hooks`,
//! `crate::fw::{controls, uikit}`, `crate::apple_objects::runtime`, and `super::super`.
//!
//! Main parts, in order: layer snapshot types (`Look`, `Own`, `After`, `GradientLook`,
//! `ShapeLook`), public-in-render gather and placement functions, and layer inspection helpers.

use crate::doors::graphics as doors;
use std::sync::{Arc, Mutex};

use super::super::{
    color_rgba, drawable, has_pattern, image_cg, path_points, shown_image, Bitmap, ShownImage, StrokeStyle, TextLook,
};
use super::control_pieces::pieces_of;
use super::draw::content_rect;
use crate::apple::graphics::drawing::render::pieces::Piece;
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform, IDENTITY};
use crate::apple::graphics::layers::{self, Child};
use crate::apple::graphics::metal;
use crate::apple::screens::views;
use crate::apple::shared::bridge_hooks;
use crate::apple_objects::runtime::{self, lock, Id};

/// Everything a layer shows of its own before drawing (`None` means hidden or transparent).
///
/// Drawing reads only `Look`, `After`, and the graphics context so the kept-snapshot print
/// covers every input that can change the output pixels.
pub(super) struct Look {
    pub(super) opacity: f64,
    pub(super) bounds: Rect,
    pub(super) corner_radius: f64,
    pub(super) square_corners: u8,
    /// Straight RGBA border color and width.
    pub(super) border: Option<([f64; 4], f64)>,
    /// Shadow color (with opacity in alpha), blur radius, and offset (no `shadowPath`).
    pub(super) shadow: Option<([f64; 4], f64, (f64, f64))>,
    pub(super) masks: bool,
    pub(super) background: Option<[f64; 4]>,
    /// The background color when it paints with a pattern, else 0.
    pub(super) pattern: Id,
    pub(super) own: Own,
}

/// What a layer draws under its sublayers besides its background color.
pub(super) enum Own {
    /// Its contents picture's pixels (`None` for a picture without pixels).
    Picture(Option<Arc<Bitmap>>),
    /// Contents that `contentsCenter` cuts in nine: where each part goes, and its pixels (x, y, width,
    /// height) of the picture.
    Stretched(Arc<Bitmap>, Vec<(Rect, [usize; 4])>),
    /// No contents: drawn via `-drawInContext:` (`game` is true when game code runs).
    Itself { game: bool },
}

/// Overlay content and sublayer placement read after `-drawInContext:` completes.
///
/// Covers gradient layers, shape layers, image views, label text, replicator copies,
/// `sublayerTransform`, and child layers in list order.
pub(super) struct After {
    pub(super) gradient: Option<GradientLook>,
    pub(super) shape: Option<ShapeLook>,
    pub(super) picture: Option<(ShownImage, Rect)>,
    pub(super) label: Option<(TextLook, Rect)>,
    /// Page dots, picker rows, typed text and progress bars.
    pub(super) pieces: Vec<Piece>,
    pub(super) copies: usize,
    pub(super) step: Transform,
    pub(super) inner: Transform,
    pub(super) children: Vec<Id>,
}

/// Gradient stops sorted by location plus start and end points in the layer's space.
pub(super) struct GradientLook {
    pub(super) stops: Vec<(f64, [f64; 4])>,
    pub(super) start: Point,
    pub(super) end: Point,
}

/// Shape layer path handle, sampled points (for fingerprinting), colors, and stroke style.
pub(super) struct ShapeLook {
    pub(super) path: Id,
    pub(super) figures: Vec<Vec<Point>>,
    pub(super) fill: Option<[f64; 4]>,
    pub(super) stroke: Option<[f64; 4]>,
    pub(super) style: StrokeStyle,
    pub(super) even_odd: bool,
}

/// Collects a layer's base visual properties, returning `None` when hidden or zero-opacity.
pub(super) fn gather(layer: Id) -> Option<Look> {
    if layers::hidden(layer) {
        return None;
    }
    let opacity = layers::opacity(layer);
    if opacity <= 0.0 {
        return None;
    }
    // The mask is not drawn: Apple's renderInContext: skips it as well.
    let layers::Looks {
        corner_radius,
        square_corners,
        border,
        shadow,
        mask: _,
    } = layers::looks(layer);
    let contents = layers::contents(layer);
    Some(Look {
        opacity,
        bounds: layers::bounds(layer),
        corner_radius,
        square_corners,
        border,
        shadow: shadow.map(|(color, radius, offset, _)| (color, radius, offset)),
        masks: layers::masks(layer),
        background: color_rgba(layers::background(layer)),
        pattern: Some(layers::background(layer))
            .filter(|&color| has_pattern(color))
            .unwrap_or(0),
        own: if contents != 0 {
            let picture = image_cg_or_self(contents);
            stretched(layer, picture, layers::bounds(layer)).unwrap_or_else(|| Own::Picture(drawable(picture)))
        } else if let Some(frame) = metal::shown_frame(layer) {
            Own::Picture(Some(Arc::new(frame)))
        } else {
            Own::Itself {
                game: game_draws(layer),
            }
        },
    })
}

/// The nine parts of contents that `contentsCenter` cuts, with where each goes in `bounds`.
fn stretched(layer: Id, picture: Id, bounds: Rect) -> Option<Own> {
    let bitmap = drawable(picture)?;
    let stretch = layers::contents_stretch(layer, bitmap.width, bitmap.height)?;
    let scale = layers::contents_scale(layer);
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let [top, left, bottom, right] = stretch.caps.map(|pixels| pixels as f64 / scale);
    let columns = edges(bounds.origin.x, bounds.size.width, left, right);
    let rows = edges(bounds.origin.y, bounds.size.height, top, bottom);
    let parts = (0..9)
        .filter_map(|part| {
            let (column, row) = (part % 3, part / 3);
            let (width, height) = (columns[column + 1] - columns[column], rows[row + 1] - rows[row]);
            let from = stretch.part(part);
            (width > 0.0 && height > 0.0 && from[2] > 0 && from[3] > 0)
                .then(|| (Rect::new(columns[column], rows[row], width, height), from))
        })
        .collect();
    Some(Own::Stretched(bitmap, parts))
}

/// Where one side's three parts begin and end: the outer ones keep their size, and share a side too short for both.
fn edges(start: f64, length: f64, first: f64, last: f64) -> [f64; 4] {
    let shrink = if first + last > length {
        length / (first + last)
    } else {
        1.0
    };
    [
        start,
        start + first * shrink,
        start + length - last * shrink,
        start + length,
    ]
}

/// Collects layer overlays (gradient, shape, image view, label), replication, and children.
pub(super) fn gather_after(layer: Id, bounds: Rect) -> After {
    let gradient = if is_kind(layer, "CAGradientLayer") {
        let stops = layers::gradient_stops(layer);
        (!stops.is_empty()).then(|| {
            let (start, end) = layers::gradient_points(layer);
            let point_in_bounds = |unit_point: Point| Point {
                x: bounds.origin.x + unit_point.x * bounds.size.width,
                y: bounds.origin.y + unit_point.y * bounds.size.height,
            };
            let mut sorted: Vec<(f64, [f64; 4])> =
                stops.into_iter().map(|(color, location)| (location, color)).collect();
            sorted.sort_by(|left, right| left.0.total_cmp(&right.0));
            GradientLook {
                stops: sorted,
                start: point_in_bounds(start),
                end: point_in_bounds(end),
            }
        })
    } else {
        None
    };
    let shape = if is_kind(layer, "CAShapeLayer") {
        let (path, fill, stroke, even_odd) = layers::shape_look(layer);
        let style = layers::shape_line(layer);
        (path != 0).then(|| ShapeLook {
            path,
            figures: path_points(path),
            fill: color_rgba(fill),
            stroke: color_rgba(stroke),
            style,
            even_odd,
        })
    } else {
        None
    };
    let view = layers::view_of(layer);
    // A button's background, picture, and title are subviews (pressed or disabled ones darkened).
    let picture = if view != 0 && is_kind(view, "UIImageView") {
        match doors::image_view_drawn(view, doors::image_view_shown(view)) {
            0 => None,
            picture => {
                let mode = views::property_get(view, "contentMode").unwrap_or(0) as i64;
                let size = views::image_points(picture);
                shown_image(picture).map(|shown| (shown, content_rect(bounds, (size.width, size.height), mode)))
            }
        }
    } else {
        None
    };
    // A label that draws itself already painted its text into its layer contents.
    let label = if view != 0 && is_kind(view, "UILabel") && !doors::draws_itself(view) {
        doors::label_look(view).map(|look| {
            let rect = Rect {
                origin: bounds.origin,
                size: Size {
                    width: look.size.0,
                    height: look.size.1,
                },
            };
            (look, rect)
        })
    } else {
        layers::text_layer_look(layer).map(|look| {
            let rect = Rect {
                origin: bounds.origin,
                size: Size {
                    width: look.size.0,
                    height: look.size.1,
                },
            };
            (look, rect)
        })
    };
    let (copies, step, _) = layers::replication(layer);
    // Each replicator copy steps around the replicator's center.
    let middle = Transform {
        tx: bounds.origin.x + bounds.size.width / 2.0,
        ty: bounds.origin.y + bounds.size.height / 2.0,
        ..IDENTITY
    };
    let step = geometry::concat(
        geometry::concat(geometry::invert(middle).unwrap_or(IDENTITY), layers::affine_of(step)),
        middle,
    );
    After {
        gradient,
        shape,
        picture,
        label,
        pieces: pieces_of(view, bounds),
        copies,
        step,
        inner: sublayer_step(layer, bounds),
        children: children(layer),
    }
}

/// Computes the transform from a layer's own space into its superlayer's space.
///
/// Applies bounds origin and anchor offset, then the layer's affine transform, then position.
pub(super) fn placement(layer: Id) -> Transform {
    let (bounds, anchor, position) = (layers::bounds(layer), layers::anchor(layer), layers::position(layer));
    let to_anchor = Transform {
        tx: -bounds.origin.x - bounds.size.width * anchor.x,
        ty: -bounds.origin.y - bounds.size.height * anchor.y,
        ..IDENTITY
    };
    let turn = layers::affine_of(layers::transform(layer));
    geometry::concat(
        geometry::concat(to_anchor, turn),
        Transform {
            tx: position.x,
            ty: position.y,
            ..IDENTITY
        },
    )
}

/// Reports whether drawing a content-less layer invokes code outside our default `CALayer`.
fn game_draws(layer: Id) -> bool {
    let selector = runtime::sel("drawInContext:");
    let calayer = runtime::class_named("CALayer");
    let default = if calayer == 0 {
        None
    } else {
        lock().lookup(calayer, selector)
    };
    let delegate = views::property_get(layer, "delegate").unwrap_or(0) as Id;
    match (runtime::imp_for(layer, selector), default) {
        (Some(implementation), Some(default)) if implementation == default && is_own_code(implementation) => {
            delegate != 0 && runtime::responds(delegate, "drawLayer:inContext:")
        }
        _ => true,
    }
}

/// Reports whether `implementation` lives in our own Rust binary and is not a guest trampoline.
fn is_own_code(implementation: usize) -> bool {
    static LAST: Mutex<(usize, bool)> = Mutex::new((0, false));
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if last.0 == implementation && implementation != 0 {
        return last.1;
    }
    let image_base = |address: usize| {
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        (unsafe { libc::dladdr(address as *const _, &mut info) } != 0)
            .then_some(info.dli_fbase as usize)
            .filter(|&base_address| base_address != 0)
    };
    let own = !bridge_hooks::is_trampoline(implementation)
        && image_base(implementation).is_some()
        && image_base(implementation) == image_base(super::render_layer as usize);
    *last = (implementation, own);
    own
}

pub(super) fn is_kind(object: Id, name: &str) -> bool {
    let class = runtime::class_named(name);
    let runtime_state = lock();
    object != 0 && class != 0 && runtime_state.is_subclass(runtime_state.class_of(object), class)
}

/// Lists child layers in back-to-front superlayer list order (ignoring `zPosition`).
fn children(layer: Id) -> Vec<Id> {
    let mut list: Vec<Id> = layers::children(layer)
        .into_iter()
        .map(|child| match child {
            Child::View(view) => runtime::send(view, "layer", &[]),
            Child::Layer(layer) => layer,
        })
        .collect();
    list.retain(|&child_layer| child_layer != 0);
    list
}

/// Converts a layer's `sublayerTransform` into a transform centered around its anchor point.
fn sublayer_step(layer: Id, bounds: Rect) -> Transform {
    let anchor = layers::anchor(layer);
    let pivot = Transform {
        tx: bounds.origin.x + bounds.size.width * anchor.x,
        ty: bounds.origin.y + bounds.size.height * anchor.y,
        ..IDENTITY
    };
    let turn = layers::affine_of(layers::sublayer_transform(layer));
    geometry::concat(
        geometry::concat(geometry::invert(pivot).unwrap_or(IDENTITY), turn),
        pivot,
    )
}

/// Unwraps a `UIImage` assigned to `layer.contents` into its `CGImage`, else returns `contents`.
fn image_cg_or_self(contents: Id) -> Id {
    if is_kind(contents, "UIImage") {
        image_cg(contents)
    } else {
        contents
    }
}
