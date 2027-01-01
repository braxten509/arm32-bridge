//! Snapshots standalone `CALayer` subtrees, replicators, layer styling, contents, and gravity.
//!
//! Used by `pictures::snapshot` when walking a view's backing layer and sublayers, and by layer
//! unit tests checking contents gravity, shape strokes, masks, shadows, and replicators.
//!
//! Uses `super::{cache, resolve, snapshot, types}`, `crate::apple::graphics::{animation, drawing,
//! geometry, layers}`, `crate::apple::media::media`, `crate::apple_objects::runtime`, and
//! `crate::apple::screens::views`.
//!
//! Main parts, in order: layer child/replicator expansion (`layer_children`), standalone layer
//! snapshots (`layer_node`, `layer_node_built`), layer styling (`dress`), layer content extraction
//! (`layer_content`), and `contentsGravity` rectangle layout (`gravity_rect`).

use std::sync::Arc;

use super::cache::{cached, reusable, with_caching, Classes, BUILT};
use super::resolve::{cut_path, CG_IMAGE_PREFIX, GRADIENT_PREFIX, IMAGE_PREFIX, SHAPE_PREFIX};
use super::snapshot::{coming_times, in_z_order, poses, presented, shown_now, snapshot, z_of, DELAY};
use super::types::{live_anim, Node, Pose, Shadow, Shown};
use crate::apple::graphics::animation;
use crate::apple::graphics::drawing;
use crate::apple::graphics::drawing::render::pieces;
use crate::apple::graphics::geometry::{concat_3d, Point, Rect, Size, IDENTITY_3D};
use crate::apple::graphics::layers::{self, Child, Drawn};
use crate::apple::graphics::metal;
use crate::apple::screens::views;
use crate::apple_objects::runtime::{self, Id};

/// What is drawn inside a layer: its view's subviews (`view`: 0 for a layer
/// of its own) and the layers the game added, in order; a replicator
/// layer's, once per copy.
pub(super) fn layer_children(layer: Id, view: Id, classes: &Classes, depth: usize) -> Vec<Arc<Node>> {
    if depth >= 64 {
        return Vec::new();
    }
    let nodes = || {
        in_z_order(
            if view != 0 {
                layers::view_children(view, layer)
            } else {
                layers::children(layer)
            }
            .into_iter()
            .map(|child| match child {
                Child::View(view) => (z_of(view), snapshot(view, classes, depth + 1)),
                Child::Layer(sublayer) => (layers::z_position(sublayer), layer_node(sublayer, classes, depth + 1)),
            })
            .collect(),
        )
    };
    if let Some(particles) = layers::particles(layer, shown_now(), &coming_times()) {
        return nodes().into_iter().chain([swarm_node(layer, &particles)]).collect();
    }
    if !Classes::is(layer, runtime::class_named("CAReplicatorLayer")) {
        return nodes();
    }
    let (copies, step, delay) = layers::replication(layer);
    // Each copy one instanceTransform further than the last, around the
    // replicator's middle, and instanceDelay later in time. Copies keep moving
    // after the base animation stops (removedOnCompletion = NO), so a
    // replicator counts as always changing: the tick must not skip it.
    let bounds = layers::bounds(layer);
    let mut turn = IDENTITY_3D;
    (0..copies)
        .map(|i| {
            let before = DELAY.with(|slot| slot.replace(slot.get() + i as f64 * delay));
            // (Built afresh: a copy's animations run its delay late.)
            let copy = Arc::new(Node {
                frame: bounds,
                bounds_origin: bounds.origin,
                transform: Some(turn),
                alpha: 1.0,
                changing: true,
                children: with_caching(false, nodes),
                ..Default::default()
            });
            DELAY.with(|slot| slot.set(before));
            turn = concat_3d(turn, step);
            copy
        })
        .collect()
}

/// An emitter layer's particles, each as a small node that moves by itself through the coming frames.
///
/// Particles start and end without anything being marked, so it always changes.
fn swarm_node(layer: Id, particles: &[Vec<Drawn>]) -> Arc<Node> {
    let bounds = layers::bounds(layer);
    Arc::new(Node {
        frame: bounds,
        alpha: 1.0,
        changing: true,
        bounds_origin: bounds.origin,
        children: particles
            .iter()
            .filter(|looks| !looks.is_empty())
            .map(|looks| Arc::new(particle_node(looks)))
            .collect(),
        ..Default::default()
    })
}

fn particle_node(looks: &[Drawn]) -> Node {
    let now = looks[0];
    // It is drawn at one size, and its transform makes it smaller, larger, and turns it.
    let (wide, high) = drawing::cg_size(now.picture).map_or((1.0, 1.0), |(w, h)| (w.max(1) as f64, h.max(1) as f64));
    let bounds = Rect::new(0.0, 0.0, wide, high);
    let pose = |look: &Drawn| {
        let (sine, cosine) = look.angle.sin_cos();
        let (across, down) = (look.size.0 / wide, look.size.1 / high);
        let mut transform = IDENTITY_3D;
        (transform.0[0], transform.0[1]) = (cosine * across, sine * across);
        (transform.0[4], transform.0[5]) = (-sine * down, cosine * down);
        Pose {
            origin: Point {
                x: look.place[0] - wide / 2.0,
                y: look.place[1] - high / 2.0,
            },
            transform,
            alpha: look.color[3],
            background: None,
            bounds,
        }
    };
    let [red, green, blue, _] = now.color;
    let picture = drawing::multiplied_picture(now.picture, [red, green, blue]);
    let first = pose(&now);
    Node {
        frame: Rect {
            origin: first.origin,
            size: bounds.size,
        },
        transform: Some(first.transform),
        alpha: first.alpha,
        pictures: vec![Shown {
            path: format!("{CG_IMAGE_PREFIX}{picture:x}"),
            mode: 0,
            size: (wide, high),
            rect: bounds,
            caps: None,
            tile: false,
            text: None,
            alpha: 1.0,
        }],
        motion: looks[1..].iter().map(pose).collect(),
        ..Default::default()
    }
}

/// A layer of its own (made by the game) as `flatten` reads it, taken from
/// the last commit when nothing in it changed.
pub(super) fn layer_node(layer: Id, classes: &Classes, depth: usize) -> Arc<Node> {
    cached(layer, depth).unwrap_or_else(|| {
        BUILT.with(|built| built.set(built.get() + 1));
        Arc::new(layer_node_built(layer, classes, depth))
    })
}

/// A layer's corners, border, shadow and mask. False when its mask isn't
/// known to belong to it (a change to the mask couldn't be followed up to
/// this layer, so its node is built again every commit).
pub(super) fn dress(node: &mut Node, layer: Id, classes: &Classes, depth: usize) -> bool {
    let looks = layers::looks(layer);
    node.radius = looks.corner_radius;
    node.square_corners = looks.square_corners;
    node.border = looks.border;
    node.shadow = looks.shadow.map(|(color, radius, offset, path)| Shadow {
        color,
        radius,
        offset,
        path: (path != 0).then(|| drawing::path_points(path)),
    });
    node.sublayer_transform = Some(layers::sublayer_transform(layer)).filter(|&transform| transform != IDENTITY_3D);
    node.effects = layers::effects(layer);
    if looks.mask != 0 && depth < 64 {
        node.mask = Some(layer_node(looks.mask, classes, depth + 1));
    }
    looks.mask == 0 || layers::mask_owner(looks.mask) == layer
}

/// The box a layer's patterned background fills.
fn sheet_box(layer: Id, size: Size) -> drawing::SheetBox {
    let looks = layers::looks(layer);
    drawing::SheetBox {
        size,
        radius: looks.corner_radius,
        square: looks.square_corners,
        border: looks.border,
    }
}

/// What a layer itself shows over its background: its contents (placed by
/// its `contentsGravity`), a gradient layer's colours, a shape layer's path.
/// `bounds`: the layer's bounds; `now`: the media time a running contents
/// animation is shown at.
pub(super) fn layer_content(layer: Id, bounds: Rect, classes: &Classes, now: f64) -> Vec<Shown> {
    let size = bounds.size;
    let plain = |path: String, rect: Rect| Shown {
        path,
        mode: 0,
        size: (rect.size.width, rect.size.height),
        rect,
        caps: None,
        tile: false,
        text: None,
        alpha: 1.0,
    };
    let mut out = Vec::new();
    if let Some(sheet) = drawing::pattern_sheet(layers::background(layer), &sheet_box(layer, size)) {
        let whole = Rect::new(0.0, 0.0, size.width, size.height);
        out.push(plain(format!("{CG_IMAGE_PREFIX}{sheet:x}"), whole));
    }
    if let Some(path) = pieces::phone_backdrop(layer) {
        out.push(plain(path, Rect::new(0.0, 0.0, size.width, size.height)));
    }
    // A running contents animation's picture of the moment (an image view
    // shows its own animation pictures, `snapshot`).
    let animated = animation::presented_contents_at(layer, now).filter(|_| {
        let view = layers::view_of(layer);
        view == 0 || !Classes::is(view, classes.image_view)
    });
    let contents = animated.unwrap_or_else(|| layers::contents(layer));
    // A UIImage as contents shows (some games set one); a CGImage at contentsScale pixels per point.
    // One that is see-through all over is left out: it would only count as something over a GPU layer.
    let is_image = contents != 0 && Classes::is(contents, classes.image);
    let see_through = if is_image {
        image_shows_nothing(contents)
    } else {
        drawing::shows_nothing(contents)
    };
    let own = if contents == 0 || see_through {
        None
    } else if is_image {
        let points = views::image_points(contents);
        Some((
            format!("{IMAGE_PREFIX}{contents:x}"),
            (points.width, points.height),
            None,
        ))
    } else {
        cg_contents(layer, contents)
    };
    if let Some((path, own, caps)) = own {
        out.push(Shown {
            size: own,
            caps,
            ..plain(
                path,
                gravity_rect(
                    &layers::contents_gravity(layer),
                    own,
                    size,
                    layers::contents_are_flipped(layer),
                ),
            )
        });
    }
    let whole = Rect {
        origin: Point::default(),
        size,
    };
    if let Some(path) = pieces::phone_picture(layer) {
        out.push(plain(path, whole));
    }
    if Classes::is(layer, classes.gradient_layer) {
        let stops = layers::gradient_stops(layer);
        if !stops.is_empty() {
            let (start, end) = layers::gradient_points(layer);
            let mut path = format!(
                "{GRADIENT_PREFIX}{},{},{},{},{},{}",
                size.width, size.height, start.x, start.y, end.x, end.y
            );
            for ([red, green, blue, alpha], at) in stops {
                path += &format!(";{red},{green},{blue},{alpha},{at}");
            }
            out.push(plain(path, whole));
        }
    }
    if let Some(look) = layers::text_layer_look(layer) {
        let area = Rect {
            origin: Point::default(),
            size: Size {
                width: look.size.0,
                height: look.size.1,
            },
        };
        out.push(Shown {
            text: Some(look),
            ..plain(String::new(), area)
        });
    }
    if Classes::is(layer, classes.shape_layer) {
        let (path, fill, stroke, even_odd) = layers::shape_look(layer);
        let line = layers::shape_line(layer);
        let width = line.width;
        let figures = if path == 0 {
            Vec::new()
        } else {
            drawing::path_points(path)
        };
        let points: Vec<&Point> = figures.iter().flatten().collect();
        let fill = drawing::color_rgba(fill).unwrap_or([0.0; 4]);
        let stroke = drawing::color_rgba(stroke).filter(|_| width > 0.0).unwrap_or([0.0; 4]);
        if !points.is_empty() {
            // The path may reach past the bounds (often a layer with no size
            // draws it all); a stroke reaches half its width past it, a miter
            // corner up to the miter limit times that, a square end √2 times.
            let corner = if line.join == 0 {
                line.miter_limit.max(std::f64::consts::SQRT_2)
            } else {
                std::f64::consts::SQRT_2
            };
            let reach = if stroke[3] > 0.0 { width / 2.0 * corner } else { 0.0 } + 1.0;
            let (min_x, max_x) = points
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
                    (low.min(point.x), high.max(point.x))
                });
            let (min_y, max_y) = points
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), point| {
                    (low.min(point.y), high.max(point.y))
                });
            let area = Rect::new(
                min_x - reach,
                min_y - reach,
                max_x - min_x + 2.0 * reach,
                max_y - min_y + 2.0 * reach,
            );
            let (phase, dashes) = line.dash.unwrap_or_default();
            let mut key = format!(
                "{SHAPE_PREFIX}{},{},{},{},{},{},{},{},{},{},{},{},{},{width},{},{},{},{phase}",
                area.origin.x,
                area.origin.y,
                area.size.width,
                area.size.height,
                even_odd as u8,
                fill[0],
                fill[1],
                fill[2],
                fill[3],
                stroke[0],
                stroke[1],
                stroke[2],
                stroke[3],
                line.cap,
                line.join,
                line.miter_limit
            );
            for length in dashes {
                key += &format!(",{length}");
            }
            for figure in &figures {
                key.push(';');
                key += &figure
                    .iter()
                    .map(|point| format!("{},{}", point.x, point.y))
                    .collect::<Vec<_>>()
                    .join(",");
            }
            out.push(plain(
                key,
                Rect {
                    origin: Point {
                        x: area.origin.x - bounds.origin.x,
                        y: area.origin.y - bounds.origin.y,
                    },
                    size: area.size,
                },
            ));
        }
    }
    out
}

/// Whether a `UIImage` is see-through all over. One whose file is not yet decoded is taken to show
/// something: decoding it only to look could cost more than the picture does.
pub(super) fn image_shows_nothing(image: Id) -> bool {
    let decoded = views::image_info(image).and_then(|info| info.cg.get());
    decoded.is_some_and(|&picture| drawing::shows_nothing(picture))
}

/// A `CGImage` as a layer's contents: its path, its size at `contentsScale` pixels per point and, where
/// `contentsCenter` cuts it, the points that keep their size (top, left, bottom, right).
fn cg_contents(layer: Id, contents: Id) -> Option<(String, (f64, f64), Option<[f64; 4]>)> {
    let scale = layers::contents_scale(layer);
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let (width, height) = drawing::cg_size(contents)?;
    let points = |pixels: usize| pixels as f64 / scale;
    Some(match layers::contents_stretch(layer, width, height) {
        Some(stretch) => (
            cut_path(contents, &stretch),
            (points(stretch.area[2]), points(stretch.area[3])),
            Some(stretch.caps.map(points)),
        ),
        None => (
            format!("{CG_IMAGE_PREFIX}{contents:x}"),
            (points(width), points(height)),
            None,
        ),
    })
}

/// Where contents of `own` size go in a layer of `size` for a `contentsGravity`.
/// `flipped`: `contentsAreFlipped` (an iOS layer whose geometry isn't flipped).
pub(super) fn gravity_rect(gravity: &str, own: (f64, f64), size: Size, flipped: bool) -> Rect {
    let ((w, h), (content_width, content_height)) = ((size.width, size.height), own);
    match gravity {
        "resizeAspect" | "resizeAspectFill" if content_width > 0.0 && content_height > 0.0 => {
            let scale = if gravity == "resizeAspect" {
                (w / content_width).min(h / content_height)
            } else {
                (w / content_width).max(h / content_height)
            };
            Rect::new(
                (w - content_width * scale) / 2.0,
                (h - content_height * scale) / 2.0,
                content_width * scale,
                content_height * scale,
            )
        }
        "center" | "top" | "bottom" | "left" | "right" | "topLeft" | "topRight" | "bottomLeft" | "bottomRight" => {
            let x = if gravity == "left" || gravity.ends_with("Left") {
                0.0
            } else if gravity == "right" || gravity.ends_with("Right") {
                w - content_width
            } else {
                (w - content_width) / 2.0
            };
            // Flipped contents (Apple's contentsGravity note) put "top" at the
            // visual bottom and "bottom" at the top; otherwise as named.
            let (top, bottom) = if flipped {
                (h - content_height, 0.0)
            } else {
                (0.0, h - content_height)
            };
            let y = if gravity.starts_with("top") {
                top
            } else if gravity.starts_with("bottom") {
                bottom
            } else {
                (h - content_height) / 2.0
            };
            Rect::new(x, y, content_width, content_height)
        }
        _ => Rect::new(0.0, 0.0, w, h),
    }
}

/// A layer of its own, built from scratch (no cache).
fn layer_node_built(layer: Id, classes: &Classes, depth: usize) -> Node {
    let anchor = layers::anchor(layer);
    let model = animation::model_of(layer);
    let (shown, motion) = presented(layer, model);
    // Its bounds as shown now (they ease after an implicit size change).
    let bounds = shown.bounds.unwrap_or_else(|| layers::bounds(layer));
    let size = bounds.size;
    let is_gpu = classes.is_gpu_layer(layer);
    let gpu_layer = if is_gpu { layer } else { 0 };
    let mut node = Node {
        id: layer,
        layer,
        frame: Rect {
            origin: Point {
                x: shown.position.x - size.width * anchor.x,
                y: shown.position.y - size.height * anchor.y,
            },
            size,
        },
        bounds_origin: bounds.origin,
        transform: Some(shown.transform),
        one_sided: !layers::double_sided(layer),
        rasterized: layers::rasterizes(layer),
        anchor: Some(anchor),
        hidden: layers::hidden(layer),
        alpha: shown.opacity,
        pictures: layer_content(layer, bounds, classes, shown_now()),
        // A pattern is a picture of its own, first of `pictures`.
        background: shown
            .background
            .filter(|_| !drawing::has_pattern(layers::background(layer))),
        video: crate::doors::graphics::layer_shows_video(layer),
        clips: layers::masks(layer),
        gl: is_gpu,
        gl_layer: gpu_layer,
        gl_opaque: is_gpu && metal::layer_frames::layer_is_opaque(gpu_layer),
        gl_frame: if is_gpu {
            metal::layer_frames::frame_for(gpu_layer)
        } else {
            None
        },
        children: layer_children(layer, 0, classes, depth),
        depth,
        motion: poses(motion, bounds, anchor),
        live: live_anim(layer, model, bounds, anchor),
        // A contents animation's pictures in the coming frames.
        picture_motion: if animation::animates_contents(layer) {
            coming_times()
                .into_iter()
                .map(|time| layer_content(layer, bounds, classes, time))
                .collect()
        } else {
            Vec::new()
        },
        ..Default::default()
    };
    let mask_owned = dress(&mut node, layer, classes, depth);
    let still = mask_owned && !animation::animating(layer) && !animation::animates_contents(layer);
    node.reusable = reusable(&node, still);
    node
}
