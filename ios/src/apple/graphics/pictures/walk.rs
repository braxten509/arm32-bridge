//! Tree flattening: walks `Node` hierarchies into back-to-front screen-placed `Picture` lists.
//!
//! Used by `pictures::tick`, `pictures::live`, `pictures::transitions`, `pictures::verify`,
//! `drawing::compose` (`screen_box`, `meet`), and unit tests.
//!
//! Uses `super::{encode, resolve, transitions, types}`, `crate::apple::graphics::{geometry,
//! layers}`, and `crate::apple::screens::views`.
//!
//! Main parts, in order: facing constant and thread-local group/still state, public flattening
//! and geometry helpers (`flatten`, `screen_box`, `meet`), frame/place helpers, and `walk_node`.

use crate::doors::graphics as doors;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use super::encode::push_number;
use super::resolve::{box_path, color_path, parts};
use super::transitions::{with_old_pictures, TRANSITIONS};
use super::types::{
    mark_picture, moved, phone_anim, with_marked, Corner, Group, Node, Picture, Pose, Proj, Shadow, Shown, CUT_MARK,
    END_MARK, GL_CONTENTS, GROUP_MARK, MARKED, MASK_MARK, TRANSITION_END_MARK, TRANSITION_MARK, UNCUT_MARK,
};
use crate::apple::graphics::geometry::{concat_3d, Point, Rect, Transform, Transform3D};
use crate::apple::graphics::layers::affine_to_3d;

/// The turn (3x3, a point a row on the left) of the window's plane: none.
pub(super) const FACING_VIEWER: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

thread_local! {
    /// How many groups (drawn together on this side) `walk` is inside: no cut inside one.
    static IN_GROUP: Cell<usize> = const { Cell::new(0) };
    /// Thread-local live-scene still-layer cache and recorder.
    pub(super) static STILL: RefCell<Still> = RefCell::new(Still::default());
}

/// `IOS_PHONE_ANIM=1`: a live scene's still layers drawn as one picture
/// (`live::Scene::build`), by node address: what `walk` shows for each.
pub(super) type StillPictures = HashMap<usize, Vec<Picture>>;

/// Thread-local state for reusing or recording still offscreen layers during a walk.
#[derive(Default)]
pub(super) struct Still {
    /// While a scene's frame is walked: its still layers' pictures, shown as made.
    pub(super) shown: Option<Arc<StillPictures>>,
    /// While a scene is built: the still layers to note, and what was walked for each.
    pub(super) record: Option<(Vec<usize>, Vec<(usize, Vec<Picture>)>)>,
}

/// The pictures under `node` (a window, at the screen's top-left, turned
/// as an old app's window is: `doors::window_turn`), back to front.
pub fn flatten(node: &Node) -> Vec<Picture> {
    let mut out = Vec::new();
    // A window clips nothing (its own clipsToBounds aside), the screen does:
    // on an iPhone 5 a 320x480 window still shows its views below 480. The
    // area reaches over the window too; past the screen the phone cuts it.
    let (wide, high, _) = doors::screen_points();
    let area = Rect::new(
        0.0,
        0.0,
        wide.max(node.frame.size.width),
        high.max(node.frame.size.height),
    );
    walk(
        node,
        0,
        doors::window_turn().map(|turn| (Proj::affine(turn), None)),
        FACING_VIEWER,
        1.0,
        area,
        None,
        &mut out,
    );
    out
}

/// The pictures under `node` alone, from its own top left corner and as far as `area` reaches.
pub(super) fn walk_alone(node: &Node, area: Rect) -> Vec<Picture> {
    let mut out = Vec::new();
    walk(node, 0, None, FACING_VIEWER, 1.0, area, None, &mut out);
    out
}

/// The screen area (axis-aligned) a rect in some view's own points covers.
pub(crate) fn screen_box(place: Transform, rect: Rect) -> Rect {
    let corners = [
        (0.0, 0.0),
        (rect.size.width, 0.0),
        (0.0, rect.size.height),
        (rect.size.width, rect.size.height),
    ]
    .map(|(x, y)| (rect.origin.x + x, rect.origin.y + y))
    .map(|(x, y)| {
        (
            place.a * x + place.c * y + place.tx,
            place.b * x + place.d * y + place.ty,
        )
    });
    let (left, right) = (
        corners.iter().map(|corner| corner.0).fold(f64::INFINITY, f64::min),
        corners.iter().map(|corner| corner.0).fold(f64::NEG_INFINITY, f64::max),
    );
    let (top, bottom) = (
        corners.iter().map(|corner| corner.1).fold(f64::INFINITY, f64::min),
        corners.iter().map(|corner| corner.1).fold(f64::NEG_INFINITY, f64::max),
    );
    Rect::new(left, top, right - left, bottom - top)
}

/// Where two areas meet (no size when they don't).
pub(crate) fn meet(first: Rect, second: Rect) -> Rect {
    let (left, top) = (first.origin.x.max(second.origin.x), first.origin.y.max(second.origin.y));
    let right = (first.origin.x + first.size.width).min(second.origin.x + second.size.width);
    let bottom = (first.origin.y + first.size.height).min(second.origin.y + second.size.height);
    Rect::new(left, top, (right - left).max(0.0), (bottom - top).max(0.0))
}

/// `flatten` in coming frame `frame_index` (see `Sampling`).
pub(super) fn flatten_at(node: &Node, frame_index: usize) -> Vec<Picture> {
    let (wide, high, _) = doors::screen_points();
    let area = Rect::new(
        0.0,
        0.0,
        wide.max(node.frame.size.width),
        high.max(node.frame.size.height),
    );
    let mut out = Vec::new();
    walk(
        node,
        frame_index,
        doors::window_turn().map(|turn| (Proj::affine(turn), None)),
        FACING_VIEWER,
        1.0,
        area,
        None,
        &mut out,
    );
    out
}

/// The pictures of each coming frame (see `Sampling`) of the windows, a
/// running transition's layer's between its marks with its old pictures.
pub(super) fn frames(windows: &[Arc<Node>], count: usize) -> Vec<Vec<Picture>> {
    let transitions = TRANSITIONS.with(|items| items.borrow().clone());
    let layers = transitions.iter().map(|transition| transition.layer).collect();
    with_marked(layers, || {
        (0..count.max(1))
            .map(|frame_index| {
                with_old_pictures(
                    windows
                        .iter()
                        .flat_map(|window| flatten_at(window, frame_index))
                        .collect(),
                    &transitions,
                )
            })
            .collect()
    })
}

/// A node's own points (its bounds) to screen points, posed as `pose`, in
/// `parent` (see `walk`): it turns and scales around its anchor point (the
/// middle unless moved), flattened into its parent with its perspective.
pub(super) fn own_place(node: &Node, pose: &Pose, parent: Option<(Proj, Option<Transform3D>)>) -> Proj {
    let (size, bounds_origin) = (pose.bounds.size, pose.bounds.origin);
    let anchor = node.anchor.unwrap_or(Point { x: 0.5, y: 0.5 });
    match parent {
        None => Proj::affine(moved(-bounds_origin.x, -bounds_origin.y)),
        Some((parent, step)) => {
            let centre = (
                pose.origin.x + size.width * anchor.x,
                pose.origin.y + size.height * anchor.y,
            );
            let to_middle = moved(
                -bounds_origin.x - size.width * anchor.x,
                -bounds_origin.y - size.height * anchor.y,
            );
            let local = concat_3d(
                concat_3d(affine_to_3d(to_middle), pose.transform),
                affine_to_3d(moved(centre.0, centre.1)),
            );
            Proj::of_3d(step.map_or(local, |step| concat_3d(local, step))).then(parent)
        }
    }
}

/// A node's own `sublayerTransform` about its anchor point, for what is inside it.
pub(super) fn inner_step(node: &Node, pose: &Pose) -> Option<Transform3D> {
    let (size, bounds_origin) = (pose.bounds.size, pose.bounds.origin);
    let anchor = node.anchor.unwrap_or(Point { x: 0.5, y: 0.5 });
    node.sublayer_transform.map(|sublayer_transform| {
        let at = (
            bounds_origin.x + size.width * anchor.x,
            bounds_origin.y + size.height * anchor.y,
        );
        concat_3d(
            concat_3d(affine_to_3d(moved(-at.0, -at.1)), sublayer_transform),
            affine_to_3d(moved(at.0, at.1)),
        )
    })
}

/// Runs `make` with `shown` as the still layers' pictures (`Still::shown`).
pub(super) fn with_still<T>(shown: Option<Arc<StillPictures>>, make: impl FnOnce() -> T) -> T {
    let before = STILL.with(|still| std::mem::replace(&mut still.borrow_mut().shown, shown));
    let made = make();
    STILL.with(|still| still.borrow_mut().shown = before);
    made
}

/// Walks `node` into `out`, reusing or recording pre-baked still layers when configured.
///
/// `parent` maps the parent's own points to screen points (`None` for the window) along with its
/// `sublayerTransform` step; `facing` combines 3D rotations/scales so back-face culling knows
/// which way the plane faces; `clip` is the screen area the node may draw in.
#[allow(clippy::too_many_arguments)]
pub(super) fn walk(
    node: &Node,
    frame_index: usize,
    parent: Option<(Proj, Option<Transform3D>)>,
    facing: [f64; 9],
    parent_alpha: f64,
    clip: Rect,
    corner: Option<Corner>,
    out: &mut Vec<Picture>,
) {
    // A live scene's still layer drawn as one picture: as the scene made it.
    let key = node as *const Node as usize;
    let (made, recording) = STILL.with(|still| {
        let still = still.borrow();
        (
            still.shown.as_ref().and_then(|shown| shown.get(&key).cloned()),
            still.record.as_ref().is_some_and(|(keys, _)| keys.contains(&key)),
        )
    });
    if let Some(made) = made {
        out.extend(made);
        return;
    }
    let start = out.len();
    walk_node(node, frame_index, parent, facing, parent_alpha, clip, corner, out);
    if recording {
        let walked = out[start..].to_vec();
        STILL.with(|still| {
            still
                .borrow_mut()
                .record
                .as_mut()
                .map(|(_, spans)| spans.push((key, walked)))
        });
    }
}

/// The parts of `area` outside `hole` (a part of it): the bands above and
/// below it, then left and right of it, the empty ones left out.
fn outside(area: Rect, hole: Rect) -> Vec<Rect> {
    let (left, top) = (area.origin.x, area.origin.y);
    let (right, bottom) = (left + area.size.width, top + area.size.height);
    let (hole_left, hole_top) = (hole.origin.x, hole.origin.y);
    let (hole_right, hole_bottom) = (hole_left + hole.size.width, hole_top + hole.size.height);
    [
        Rect::new(left, top, area.size.width, hole_top - top),
        Rect::new(left, hole_bottom, area.size.width, bottom - hole_bottom),
        Rect::new(left, hole_top, hole_left - left, hole.size.height),
        Rect::new(hole_right, hole_top, right - hole_right, hole.size.height),
    ]
    .into_iter()
    .filter(|band| band.size.width > 0.0 && band.size.height > 0.0)
    .collect()
}

/// Emits marks, backgrounds, contents, children, borders, and masks for one `Node`.
#[allow(clippy::too_many_arguments)]
fn walk_node(
    node: &Node,
    frame_index: usize,
    parent: Option<(Proj, Option<Transform3D>)>,
    facing: [f64; 9],
    parent_alpha: f64,
    clip: Rect,
    corner: Option<Corner>,
    out: &mut Vec<Picture>,
) {
    let pose = node.pose(frame_index);
    let alpha = parent_alpha * pose.alpha;
    let (size, bounds_origin) = (pose.bounds.size, pose.bounds.origin);
    // Its transform in its parent's points, the parent's sublayerTransform
    // after it (still in 3D, so a perspective there applies to its turns).
    let turn = match parent {
        Some((_, Some(step))) => concat_3d(pose.transform, step),
        _ => pose.transform,
    };
    let own = own_place(node, &pose, parent);
    // A layer a transition runs on: its pictures (none when hidden: it may
    // be fading out) between marks.
    let marked = node.layer != 0 && MARKED.with(|layers| layers.borrow().contains(&node.layer));
    if marked {
        let place = Proj::affine(moved(bounds_origin.x, bounds_origin.y)).then(own).flat();
        // Its clip is what clips it from around it, and its own bounds when
        // it masks to them: that stays put while the transition moves it.
        let still = if node.clips {
            meet(
                clip,
                own.screen_box(Rect {
                    origin: bounds_origin,
                    size,
                }),
            )
        } else {
            clip
        };
        out.push(Picture {
            path: format!("{TRANSITION_MARK}:{:x}", node.layer),
            place,
            area: (size.width, size.height),
            alpha: 1.0,
            mode: 0,
            size: (size.width, size.height),
            text: None,
            clip: still,
            group: None,
            corner: None,
            perspective: None,
        });
    }
    if node.hidden || alpha <= 0.01 {
        if marked {
            out.push(Picture {
                path: TRANSITION_END_MARK.into(),
                ..mark_picture(clip)
            });
        }
        return;
    }
    let inner = inner_step(node, &pose);
    // Which way its plane faces: its normal's z after its own and its
    // parents' 3D turns (a mirror in its plane still faces the viewer).
    let matrix = turn.0;
    let facing: [f64; 9] = std::array::from_fn(|i| {
        let (row, column) = (i / 3, i % 3);
        (0..3)
            .map(|inner_index| matrix[row * 4 + inner_index] * facing[inner_index * 3 + column])
            .sum()
    });
    // Turned away, a one-sided layer (doubleSided NO) doesn't draw its own
    // background, contents and border; its sublayers decide for themselves.
    let turned_away = node.one_sided && facing[8] < 0.0;
    let flat = own.flat();
    let visible = Rect {
        origin: bounds_origin,
        size,
    };
    if node.video || node.gl {
        // What is under its box is covered (the video or GL picture is drawn
        // under every UIKit picture); what is beside it stays, a picture
        // partly under it cut to the parts outside.
        let covered = meet(screen_box(flat, visible), clip);
        let pictures = std::mem::take(out);
        for picture in pictures {
            let shown = meet(
                screen_box(picture.place, Rect::new(0.0, 0.0, picture.area.0, picture.area.1)),
                picture.clip,
            );
            let met = meet(shown, covered);
            if met.size.width <= 0.0 || met.size.height <= 0.0 || picture.path.starts_with(TRANSITION_MARK) {
                out.push(picture);
            } else if ![GROUP_MARK, MASK_MARK, END_MARK].contains(&picture.path.as_str()) {
                out.extend(outside(shown, met).into_iter().map(|piece| Picture {
                    clip: piece,
                    ..picture.clone()
                }));
            }
        }
    }
    // A GL view's last frame, when one is kept for its transition's old side:
    // drawn where the view is, under its UIKit pictures, as Core Animation
    // draws the CAEAGLLayer's contents.
    if node.gl {
        if let Some(path) = GL_CONTENTS.with(|contents| {
            contents
                .borrow()
                .as_ref()
                .filter(|(layer, _)| *layer == node.gl_layer)
                .map(|(_, path)| path.clone())
        }) {
            let (place, perspective) = Proj::affine(moved(bounds_origin.x, bounds_origin.y))
                .then(own)
                .for_picture();
            out.push(Picture {
                path,
                place,
                area: (size.width, size.height),
                alpha,
                mode: 0,
                size: (size.width, size.height),
                text: None,
                clip,
                group: None,
                corner,
                perspective,
            });
        }
    }
    // A rasterized layer is drawn as one picture and faded as a whole: what
    // is inside is drawn at full strength into it.
    let has_effects = !node.effects.is_empty() || node.mixes_inside();
    let faded = (node.rasterized || has_effects) && pose.alpha < 1.0;
    let inner_alpha = if faded { 1.0 } else { alpha };
    // Round corners alone are cut where the pictures are shown (`Corner`);
    // drawn together (after resolve, by drawing/compose.rs) when cut to
    // turned bounds or round ones inside round ones, masked, shadowed or rasterized and faded.
    let turned = flat.b.abs() > 1e-9 || flat.c.abs() > 1e-9 || !own.is_affine();
    let rounded = node.clips
        && node.radius > 0.0
        && !turned
        && node.mask.is_none()
        && node.shadow.is_none()
        && corner.is_none()
        && !faded
        && !has_effects
        && Corner::can_leave_square(node.square_corners);
    // IOS_PHONE_ANIM=1: turned, clipping to plain bounds only, cut on the phone (`CUT_MARK`).
    let cut = node.clips
        && turned
        && node.radius <= 0.0
        && node.mask.is_none()
        && node.shadow.is_none()
        && !faded
        && !has_effects
        && IN_GROUP.with(|depth| depth.get()) == 0
        && phone_anim();
    let group = (!cut
        && (node.clips && (node.radius > 0.0 && !rounded || turned)
            || node.mask.is_some()
            || node.shadow.is_some()
            || has_effects
            || faded))
        .then(|| Group {
            place: own.for_picture().0,
            perspective: own.for_picture().1,
            bounds: visible,
            clips: node.clips,
            radius: node.radius,
            square_corners: node.square_corners,
            masked: node.mask.is_some(),
            shadow: node.shadow.clone().map(|shadow| Shadow {
                color: [
                    shadow.color[0],
                    shadow.color[1],
                    shadow.color[2],
                    shadow.color[3] * inner_alpha,
                ],
                ..shadow
            }),
            opacity: if faded { alpha } else { 1.0 },
            effects: node.effects.clone(),
        });
    let mark = |path: &str, group: Option<Group>| Picture {
        path: path.into(),
        place: flat,
        area: (size.width, size.height),
        alpha,
        mode: 0,
        size: (size.width, size.height),
        text: None,
        clip,
        group: group.map(Box::new),
        corner,
        perspective: None,
    };
    let grouped = group.is_some();
    if let Some(group) = group {
        out.push(mark(GROUP_MARK, Some(group)));
        IN_GROUP.with(|depth| depth.set(depth.get() + 1));
    }
    if cut {
        let mut path = CUT_MARK.to_string();
        let (w, h) = (size.width, size.height);
        for (x, y) in [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)] {
            let (x, y) = own.apply(bounds_origin.x + x, bounds_origin.y + y);
            for value in [x, y] {
                path.push('\t');
                push_number(&mut path, value);
            }
        }
        out.push(mark(&path, None));
    }
    let clip = if node.clips {
        meet(clip, own.screen_box(visible))
    } else {
        clip
    };
    let corner = if rounded {
        Some(Corner::of_layer(visible, node.radius, node.square_corners, flat))
    } else {
        corner
    };
    let over_bounds = |path: String| Shown {
        path,
        mode: 0,
        size: (1.0, 1.0),
        rect: Rect {
            origin: Point::default(),
            size,
        },
        caps: None,
        tile: false,
        text: None,
        alpha: 1.0,
    };
    // The background colour first, under what the view shows (the GL picture covers a GL view's).
    let background = pose.background.filter(|color| color[3] > 0.0 && !node.gl).map(|color| {
        if node.radius > 0.0 {
            over_bounds(box_path(node, size, color, None))
        } else {
            over_bounds(color_path(color))
        }
    });
    let border = node
        .border
        .map(|border| over_bounds(box_path(node, size, [0.0; 4], Some(border))));
    let draw = |shown: &Shown, out: &mut Vec<Picture>| {
        for (path, rect, picture_size, cut) in parts(shown) {
            if rect.size.width > 0.0 && rect.size.height > 0.0 {
                let place =
                    Proj::affine(moved(bounds_origin.x + rect.origin.x, bounds_origin.y + rect.origin.y)).then(own);
                // A tile reaching past its stretch is cut off at its end.
                let clip = match cut {
                    Some(area) => meet(
                        clip,
                        own.screen_box(Rect {
                            origin: Point {
                                x: bounds_origin.x + area.origin.x,
                                y: bounds_origin.y + area.origin.y,
                            },
                            size: area.size,
                        }),
                    ),
                    None => clip,
                };
                let seen = meet(
                    place.screen_box(Rect {
                        origin: Point::default(),
                        size: rect.size,
                    }),
                    clip,
                );
                if seen.size.width <= 0.0 || seen.size.height <= 0.0 {
                    continue; // wholly clipped away
                }
                let text = shown.text.clone();
                let alpha = inner_alpha * shown.alpha;
                let (place, perspective) = place.for_picture();
                out.push(Picture {
                    path,
                    place,
                    area: (rect.size.width, rect.size.height),
                    alpha,
                    mode: shown.mode,
                    size: picture_size,
                    text,
                    clip,
                    group: None,
                    corner,
                    perspective,
                });
            }
        }
    };
    // Core Animation's order: background, contents, sublayers, the border on top.
    if !turned_away {
        for shown in background.iter().chain(node.pictures_at(frame_index)) {
            draw(shown, out);
        }
    }
    for child in &node.children {
        walk(
            child,
            frame_index,
            Some((own, inner)),
            facing,
            inner_alpha,
            clip,
            corner,
            out,
        );
    }
    if let Some(border) = border.as_ref().filter(|_| !turned_away) {
        draw(border, out);
    }
    if cut {
        out.push(mark(UNCUT_MARK, None));
    }
    if grouped {
        if let Some(mask) = &node.mask {
            out.push(mark(MASK_MARK, None));
            // The mask counts by its own opacity alone, wherever the layer's clip is.
            walk(
                mask,
                frame_index,
                Some((own, None)),
                facing,
                1.0,
                Rect::new(-1e9, -1e9, 2e9, 2e9),
                None,
                out,
            );
        }
        out.push(mark(END_MARK, None));
        IN_GROUP.with(|depth| depth.set(depth.get() - 1));
    }
    if marked {
        out.push(Picture {
            path: TRANSITION_END_MARK.into(),
            ..mark_picture(clip)
        });
    }
}
