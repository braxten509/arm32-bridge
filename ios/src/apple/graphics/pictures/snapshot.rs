//! Snapshots `UIView` hierarchies into immutable `Node` trees with animation poses.
//!
//! Used by `pictures::cache`, `pictures::layers`, `pictures::verify`, and unit tests to convert
//! live UIKit views (images, labels, buttons, progress bars, text fields, tables, pickers) into
//! picture tree nodes.
//!
//! Uses `super::{cache, layers, resolve, types}`, `crate::apple::core_data::{progress, run_loop}`,
//! `crate::apple::graphics::{animation, drawing, geometry, layers}`, `crate::apple::media::media`,
//! `crate::apple_objects::runtime`, and `crate::fw::{controls, pickers, tables, typing, uikit}`.
//!
//! Main parts, in order: replicator delay thread-local, public snapshot/timing/ordering helpers
//! (`snapshot`, `coming_times`, `shown_now`, `presented`, `poses`, `in_z_order`, `z_of`), and
//! private view-building helpers (`snapshot_built`, `image_shown`, `text_shown`, `piece_shown`).

use crate::doors::graphics as doors;
use std::cell::Cell;
use std::sync::Arc;

use super::cache::{cached, label_look_kept, reusable, Classes, BUILT};
use super::layers as picture_layers;
use super::resolve::{color_path, DOT_PREFIX, IMAGE_PREFIX};
use super::types::{live_anim, Node, Pose, Shown, SAMPLING};
use crate::apple::core_data::{progress, run_loop};
use crate::apple::graphics::animation;
use crate::apple::graphics::drawing::render::pieces::Piece;
use crate::apple::graphics::drawing::{self, TextLook};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::{layers, metal};
use crate::apple::screens::views::{self, property_get, view_state};
use crate::apple_objects::runtime::{self, Id};

thread_local! {
    /// How far behind the clock the layers being listed run: a replicator's
    /// copy `i` runs its sublayers' animations `i * instanceDelay` late.
    pub(super) static DELAY: Cell<f64> = const { Cell::new(0.0) };
}

/// The view tree under `view` as `flatten` reads it (main thread), taken
/// from the last commit when nothing in it changed.
pub(super) fn snapshot(view: Id, classes: &Classes, depth: usize) -> Arc<Node> {
    cached(view, depth).unwrap_or_else(|| {
        BUILT.with(|built| built.set(built.get() + 1));
        Arc::new(snapshot_built(view, classes, depth))
    })
}

/// The media times of the coming frames after the first (see `Sampling`),
/// less a replicator copy's delay; none when they aren't worked out.
pub(super) fn coming_times() -> Vec<f64> {
    let late = DELAY.with(|delay| delay.get());
    SAMPLING
        .with(|sampling| sampling.get())
        .map_or_else(Vec::new, |sampling| {
            (1..sampling.count)
                .map(|frame_index| sampling.start + frame_index as f64 * sampling.step - late)
                .collect()
        })
}

/// The media time animations are shown at: the first sampled frame's (or
/// now), less a replicator copy's delay.
pub(super) fn shown_now() -> f64 {
    let late = DELAY.with(|delay| delay.get());
    SAMPLING
        .with(|sampling| sampling.get())
        .map_or_else(run_loop::media_time, |sampling| sampling.start)
        - late
}

/// Evaluates a layer's animated state now and for each coming sampled frame.
///
/// Applies running Core Animation animations over the layer's `model` values at the current time
/// and (while sampling, see `Sampling`) at each subsequent frame time.
pub(super) fn presented(layer: Id, model: animation::Shown) -> (animation::Shown, Vec<animation::Shown>) {
    if layer == 0 || !animation::animating(layer) {
        return (model, Vec::new());
    }
    let late = DELAY.with(|delay| delay.get());
    let at = |time: f64| animation::presented_at(layer, model, time - late);
    match SAMPLING.with(|sampling| sampling.get()) {
        Some(sampling) => (
            at(sampling.start),
            (1..sampling.count)
                .map(|frame_index| at(sampling.start + frame_index as f64 * sampling.step))
                .collect(),
        ),
        None => (at(run_loop::animation_time()), Vec::new()),
    }
}

/// Layer positions (at the anchor point) as frame origins, with the
/// bounds shown then (`bounds` while they don't animate).
pub(super) fn poses(motion: Vec<animation::Shown>, bounds: Rect, anchor: Point) -> Vec<Pose> {
    motion
        .into_iter()
        .map(|shown| {
            let bounds = shown.bounds.unwrap_or(bounds);
            let size = bounds.size;
            Pose {
                origin: Point {
                    x: shown.position.x - size.width * anchor.x,
                    y: shown.position.y - size.height * anchor.y,
                },
                transform: shown.transform,
                alpha: shown.opacity,
                background: shown.background,
                bounds,
            }
        })
        .collect()
}

/// Layers with a higher `zPosition` show in front of their siblings (a stable sort keeps the rest in order).
pub(super) fn in_z_order(mut children: Vec<(f64, Arc<Node>)>) -> Vec<Arc<Node>> {
    children.sort_by(|first, second| first.0.total_cmp(&second.0));
    children.into_iter().map(|(_, node)| node).collect()
}

/// A view's layer's `zPosition` (0 without a layer).
pub(super) fn z_of(view: Id) -> f64 {
    match view_state(view).layer {
        0 => 0.0,
        layer => layers::z_position(layer),
    }
}

/// The view tree under `view`, built from scratch (no cache).
fn snapshot_built(view: Id, classes: &Classes, depth: usize) -> Node {
    let _look = crate::doors::graphics::look_of(view);
    // Rows a table makes here missed this turn's layout pass: laid out now,
    // so buttons in them show their parts in this picture.
    if Classes::is(view, classes.table) && doors::ensure_rows(view) {
        runtime::send(view, "layoutIfNeeded", &[]);
    }
    let state = view_state(view);
    let bounds = Rect {
        origin: Point::default(),
        size: state.frame.size,
    };
    let mut pictures = Vec::new();
    let now = shown_now();
    // An animating image view's picture: where it is in `pictures`, and how it is placed.
    let mut animated_image = None;
    if Classes::is(view, classes.image_view) {
        let mode = property_get(view, "contentMode").unwrap_or(0) as i64;
        // While it animates (startAnimating), the animation picture of the moment.
        let image = match doors::image_view_animating_at(view, now) {
            Some(image) => {
                animated_image = Some((pictures.len(), mode));
                image
            }
            None => doors::image_view_shown(view),
        };
        // A button's part pressed or disabled is drawn darker (its draw mode).
        let drawn = doors::image_view_drawn(view, image);
        // A see-through picture is left out. An animating view keeps its place, where its frames are swapped in.
        if animated_image.is_some() || !picture_layers::image_shows_nothing(drawn) {
            pictures.extend(image_shown(drawn, mode, bounds));
        }
    }
    // A label that draws itself has its text in its layer's contents.
    if Classes::is(view, classes.label) && !doors::draws_itself(view) {
        pictures.extend(text_shown(
            label_look_kept(view, (bounds.size.width, bounds.size.height)),
            bounds,
        ));
    }
    // A button's parts are its subviews; a press may last one frame, so the
    // pictures it would show have their files started now.
    if Classes::is(view, classes.button) {
        doors::button_press_pictures(view).into_iter().for_each(start_files);
    }
    if Classes::is(view, classes.progress) {
        // The track over the bounds, the part done from the left: each its picture or colour.
        let ((track_image, track_color), (done_image, done_color)) = progress::parts(view);
        let done = Rect {
            size: Size {
                width: bounds.size.width * progress::shown_progress(view),
                ..bounds.size
            },
            ..bounds
        };
        for (image, color, plain, rect) in [
            (track_image, track_color, progress::TRACK, bounds),
            (done_image, done_color, progress::DONE, done),
        ] {
            if rect.size.width <= 0.0 {
                continue;
            }
            match image_shown(image, 0, rect) {
                Some(shown) => pictures.push(shown),
                None => pictures.push(Shown {
                    path: color_path(drawing::color_rgba(color).unwrap_or(plain)),
                    mode: 0,
                    size: (1.0, 1.0),
                    rect,
                    caps: None,
                    tile: false,
                    text: None,
                    alpha: 1.0,
                }),
            }
        }
    }
    let mut background = drawing::color_rgba(property_get(view, "background").unwrap_or(0) as Id);
    if Classes::is(view, classes.text_field) {
        pictures.extend(doors::field_pieces(view, bounds).into_iter().filter_map(piece_shown));
    }
    if Classes::is(view, classes.cell) {
        background = doors::cell_fill(view).or(background);
    }
    let picker_pieces = doors::picker_pieces(view);
    let changing = picker_pieces.is_some()
        || Classes::is(view, classes.table)
        || Classes::is(view, classes.text_field)
        || Classes::is(view, classes.progress);
    if let Some(pieces) = picker_pieces {
        pictures.extend(pieces.into_iter().filter_map(piece_shown));
    }
    let alpha = property_get(view, "alpha").map(f64::from_bits).unwrap_or(1.0);
    let anchor = if state.layer == 0 {
        Point { x: 0.5, y: 0.5 }
    } else {
        layers::anchor(state.layer)
    };
    // The model position (from the model size): an animated size grows
    // about it, as Core Animation draws bounds around the position.
    let model_size = state.frame.size;
    let position = Point {
        x: state.frame.origin.x + model_size.width * anchor.x,
        y: state.frame.origin.y + model_size.height * anchor.y,
    };
    let transform = if state.layer == 0 {
        layers::affine_to_3d(state.transform)
    } else {
        layers::transform(state.layer)
    };
    let mut model = animation::Shown::new(alpha, position, transform, background);
    // A UIView block's size change animates the view's bounds (fw/uikit.rs);
    // its colour change goes through `background`.
    if state.layer != 0 {
        model.bounds = Some(Rect {
            origin: state.bounds_origin,
            size: model_size,
        });
    }
    let (shown, motion) = presented(state.layer, model);
    let size = shown.bounds.map_or(model_size, |shown_bounds| shown_bounds.size);
    let bounds_origin = shown
        .bounds
        .map_or(state.bounds_origin, |shown_bounds| shown_bounds.origin);
    // A contents animation's pictures in the coming frames (worked out ahead
    // while the game thread may be busy), its own and an image view's.
    let mut picture_motion = Vec::new();
    if state.layer != 0 {
        let layer_bounds = Rect {
            origin: bounds_origin,
            size,
        };
        let animates = animation::animates_contents(state.layer);
        if animates {
            for time in coming_times() {
                let mut own = picture_layers::layer_content(state.layer, layer_bounds, classes, time);
                let mut mine = pictures.clone();
                if let Some((at, mode)) = animated_image {
                    let image =
                        doors::image_view_animating_at(view, time).unwrap_or_else(|| doors::image_view_shown(view));
                    let image = doors::image_view_drawn(view, image);
                    if let (Some(shown), Some(slot)) = (image_shown(image, mode, bounds), mine.get_mut(at)) {
                        *slot = shown;
                    }
                }
                own.append(&mut mine);
                picture_motion.push(own);
            }
        }
        // What its layer shows (contents, a gradient or shape layer's) comes first.
        let mut own = picture_layers::layer_content(state.layer, layer_bounds, classes, now);
        own.append(&mut pictures);
        pictures = own;
    }
    let children = if depth >= 64 {
        Vec::new()
    } else if state.layer != 0 {
        picture_layers::layer_children(state.layer, view, classes, depth)
    } else {
        in_z_order(
            state
                .subviews
                .iter()
                .map(|&child| (z_of(child), snapshot(child, classes, depth + 1)))
                .collect(),
        )
    };
    let is_gpu = state.layer != 0 && classes.is_gpu_layer(state.layer);
    let gpu_layer = if is_gpu { state.layer } else { 0 };
    let mut node = Node {
        id: view,
        layer: state.layer,
        frame: Rect {
            origin: Point {
                x: shown.position.x - size.width * anchor.x,
                y: shown.position.y - size.height * anchor.y,
            },
            size,
        },
        bounds_origin,
        transform: Some(shown.transform),
        one_sided: state.layer != 0 && !layers::double_sided(state.layer),
        rasterized: state.layer != 0 && layers::rasterizes(state.layer),
        anchor: Some(anchor),
        hidden: property_get(view, "hidden").unwrap_or(0) != 0,
        alpha: shown.opacity,
        pictures,
        video: doors::shows_video(view),
        changing,
        gl: is_gpu,
        gl_layer: gpu_layer,
        gl_opaque: is_gpu && metal::layer_frames::layer_is_opaque(gpu_layer),
        gl_frame: if is_gpu {
            metal::layer_frames::frame_for(gpu_layer)
        } else {
            None
        },
        background: shown.background,
        clips: property_get(view, "clips").unwrap_or(0) != 0,
        children,
        depth,
        motion: poses(
            motion,
            Rect {
                origin: state.bounds_origin,
                size,
            },
            anchor,
        ),
        picture_motion,
        live: live_anim(
            state.layer,
            model,
            Rect {
                origin: state.bounds_origin,
                size,
            },
            anchor,
        ),
        ticking: animated_image.is_some() || Classes::is(view, classes.cell),
        ..Default::default()
    };
    let mask_owned = state.layer == 0 || picture_layers::dress(&mut node, state.layer, classes, depth);
    // Animations, an image view's animation pictures and a table cell's
    // selection change it without a mark.
    let still = mask_owned
        && animated_image.is_none()
        && !Classes::is(view, classes.cell)
        && (state.layer == 0 || !(animation::animating(state.layer) || animation::animates_contents(state.layer)));
    node.reusable = reusable(&node, still);
    node
}

/// A `UIImage` shown in `rect` with a content mode (`None` for no image).
fn image_shown(image: Id, mode: i64, rect: Rect) -> Option<Shown> {
    let info = views::image_info(image)?;
    let size = views::image_points(image);
    // The file is found (or made) only for pictures that end up shown; see `resolve`.
    Some(Shown {
        path: format!("{IMAGE_PREFIX}{image:x}"),
        mode,
        size: (size.width, size.height),
        rect,
        caps: info.caps,
        tile: info.tile,
        text: None,
        alpha: 1.0,
    })
}

/// Starts making the files a picture will be drawn from (its parts when it
/// is stretchable), so it can show the moment it is needed.
fn start_files(image: Id) {
    match views::image_info(image).map(|info| info.caps) {
        Some(Some(_)) => drop(drawing::picture_part_file(image, 0)),
        Some(None) => drop(drawing::picture_file(image)),
        None => {}
    }
}

/// Text drawn over `rect` (`None` for no text).
fn text_shown(look: Option<TextLook>, rect: Rect) -> Option<Shown> {
    let look = look?;
    Some(Shown {
        path: String::new(),
        mode: 0,
        size: look.size,
        rect,
        caps: None,
        tile: false,
        text: Some(look),
        alpha: 1.0,
    })
}

/// A page control's or picker's piece as a picture.
fn piece_shown(piece: Piece) -> Option<Shown> {
    let plain = |path: String, rect: Rect| Shown {
        path,
        mode: 0,
        size: (1.0, 1.0),
        rect,
        caps: None,
        tile: false,
        text: None,
        alpha: 1.0,
    };
    Some(match piece {
        Piece::Picture(picture, rect) => return image_shown(picture, 0, rect),
        Piece::File(path, rect) => plain(path, rect),
        Piece::Color(color, rect) => plain(color_path(color), rect),
        Piece::Dot(color, rect) => {
            let stretch = (rect.size.width / rect.size.height.max(1.0)).max(1.0);
            let width = (drawing::DOT_PIXELS as f64 * stretch).round();
            let [red, green, blue, alpha] = color;
            plain(format!("{DOT_PREFIX}{red},{green},{blue},{alpha},{width}"), rect)
        }
        Piece::Text(look, rect) => Shown {
            path: String::new(),
            mode: 0,
            size: look.size,
            rect,
            caps: None,
            tile: false,
            text: Some(look),
            alpha: 1.0,
        },
    })
}
