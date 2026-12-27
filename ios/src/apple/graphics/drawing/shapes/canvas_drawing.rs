//! Canvas outline rasterization, clipping, radial gradients, and CGContext path drawing functions.
//!
//! Used by `drawing/mod.rs`, `drawing/render`, `drawing/compose`, `drawing/text`, and `shapes`
//! registration for filling, stroking, clipping outlines, and Core Graphics path C entry points.
//! Uses `shapes::outline`, `shapes::stroke`, `shapes::paths`, and `drawing`'s `Canvas`.
//!
//! Main parts, in order: drawing-mode constants, `Canvas` outline and radial-gradient methods,
//! `register()`, and `CGContext` path construction, drawing, and gradient C entry points.

use std::f64::consts::SQRT_2;
use std::sync::Arc;

use crate::apple::graphics::geometry::{self, Point, Rect};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

use super::super::clip::Clip;
use super::super::pdf::{keep_shape, ShapePaint};
use super::super::{canvas, classes, complain, premultiply, scaled, state, Area, Blend, Canvas, Gradient};
use super::coverage::{coverage_within, whole_box, Cover};
use super::outline::Outline;
use super::paths::{path_state, StrokeStyle};
use super::stroke::{oriented_edges, stroke_polygons, Pen};

/// `CGPathDrawingMode` values.
const PATH_FILL: i32 = 0;
const PATH_EO_FILL: i32 = 1;
const PATH_STROKE: i32 = 2;
const PATH_FILL_STROKE: i32 = 3;
const PATH_EO_FILL_STROKE: i32 = 4;

/// `CGLineJoin::kCGLineJoinMiter`.
const LINE_JOIN_MITER: i32 = 0;

/// Minimum quadratic coefficient treated as non-linear in radial gradient solving.
const RADIAL_EPSILON: f64 = 1e-12;

/// `CGGradientDrawingOptions` bits.
const GRADIENT_EXTEND_START: u32 = 1;
const GRADIENT_EXTEND_END: u32 = 2;

impl Canvas {
    /// Returns a closure mapping user-space coordinates into device pixels through the CTM.
    pub(in crate::apple::graphics::drawing) fn to_device(&self) -> impl Fn((f64, f64)) -> (f64, f64) {
        let ctm = self.state.ctm;
        move |(x, y)| geometry::apply(ctm, x, y)
    }

    /// Fills `outline` with the current fill color using nonzero or even-odd winding.
    pub(in crate::apple::graphics::drawing) fn fill_outline(&mut self, outline: &Outline, even_odd: bool) {
        let cover = coverage_within(&outline.edges(), even_odd, &self.limits());
        self.paint_cover(&cover, self.state.fill);
    }

    /// The pixels filling (or stroking, with the pen's reach) `outline` can touch.
    pub(in crate::apple::graphics::drawing) fn outline_area(&self, outline: &Outline, stroked: bool) -> Area {
        let points = outline.figures.iter().flat_map(|figure| figure.points.iter());
        let (mut left, mut bottom, mut right, mut top) =
            (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in points {
            (left, bottom, right, top) = (left.min(x), bottom.min(y), right.max(x), top.max(y));
        }
        if left > right {
            return Area::NONE;
        }
        let mut margin = 1.0;
        if stroked {
            let ctm = self.state.ctm;
            // The pen's half width in device pixels (at most), times how far
            // a miter join or a square cap reaches past it.
            let stretch = (ctm.a * ctm.a + ctm.b * ctm.b + ctm.c * ctm.c + ctm.d * ctm.d).sqrt();
            let half = if self.state.line_width > 0.0 {
                self.state.line_width / 2.0 * stretch
            } else {
                0.5
            };
            let reach = if self.state.line_join == LINE_JOIN_MITER {
                self.state.miter_limit.max(SQRT_2)
            } else {
                SQRT_2
            };
            margin += half * reach;
        }
        self.area_around((left, bottom, right, top), margin)
    }

    /// Strokes a device-space outline as Quartz does: in user space (the
    /// CTM stretches the pen too), with the state's width, cap, join, miter
    /// limit and dash. A width of 0 is the thinnest line (one device pixel).
    pub(in crate::apple::graphics::drawing) fn stroke_outline(&mut self, outline: &Outline) {
        let ctm = self.state.ctm;
        let Some(inverse) = geometry::invert(ctm) else { return };
        let mut user = Outline::default();
        user.append(outline, &|(x, y)| geometry::apply(inverse, x, y));
        let width = self.state.line_width;
        let half = if width > 0.0 {
            width / 2.0
        } else {
            0.5 / (ctm.a * ctm.d - ctm.b * ctm.c).abs().sqrt()
        };
        let dash = self.state.dash.clone();
        let pen = Pen {
            half,
            cap: self.state.line_cap,
            join: self.state.line_join,
            miter_limit: self.state.miter_limit,
            dash: dash.as_deref(),
        };
        let polygons: Vec<Vec<(f64, f64)>> = stroke_polygons(&user, &pen)
            .into_iter()
            .map(|polygon| polygon.into_iter().map(|(x, y)| geometry::apply(ctm, x, y)).collect())
            .collect();
        let cover = coverage_within(&oriented_edges(&polygons), false, &self.limits());
        self.paint_cover(&cover, self.state.stroke);
    }

    /// Intersects the current clip mask with the coverage of `outline`.
    pub(in crate::apple::graphics::drawing) fn clip_to(&mut self, outline: &Outline, even_odd: bool) {
        let (edges, seen) = (outline.edges(), self.limits());
        let old = self.state.clip.as_ref();
        self.state.clip = Some(match whole_box(&edges, &seen) {
            Some(whole) => old.map_or_else(|| Clip::of_box(whole.clone()), |old| old.cut_to(&whole)),
            None => Clip::of_cover(&coverage_within(&edges, even_odd, &seen), old),
        });
    }

    /// The line settings strokes use from now on.
    pub(in crate::apple::graphics::drawing) fn set_stroke_style(&mut self, style: &StrokeStyle) {
        self.state.line_width = style.width.max(0.0);
        (self.state.line_cap, self.state.line_join, self.state.miter_limit) =
            (style.cap, style.join, style.miter_limit);
        self.state.dash = style
            .dash
            .clone()
            .filter(|(_, lengths)| {
                lengths.iter().any(|&length| length > 0.0) && lengths.iter().all(|&length| length >= 0.0)
            })
            .map(Arc::new);
    }

    /// Paints `color` (straight) where a shape covers.
    fn paint_cover(&mut self, cover: &Cover, color: [f64; 4]) {
        self.tile = self.state.tile_for(color);
        let color = scaled(premultiply(color), self.state.alpha as f32);
        let (across, up) = self.limits();
        let columns = across.start.max(cover.left)..across.end.min(cover.left + cover.width);
        for (row, shares) in cover.rows().filter(|(row, _)| up.contains(row)) {
            self.blend_row(row, columns.clone(), |column| {
                let share = shares[column - cover.left];
                (share > 0.0).then(|| (color, share.min(1.0)))
            });
        }
        self.tile = None;
    }

    fn draw_radial_gradient(
        &mut self,
        gradient: &Gradient,
        start_center: Point,
        start_radius: f64,
        end_center: Point,
        end_radius: f64,
        options: u32,
    ) {
        let Some(inverse) = geometry::invert(self.state.ctm) else {
            return;
        };
        let (delta_x, delta_y, delta_radius) = (
            end_center.x - start_center.x,
            end_center.y - start_center.y,
            end_radius - start_radius,
        );
        let quadratic_term = delta_x * delta_x + delta_y * delta_y - delta_radius * delta_radius;
        let alpha = self.state.alpha as f32;
        let (across, up) = self.limits();
        for y in up {
            for x in across.clone() {
                let (user_x, user_y) = geometry::apply(inverse, x as f64 + 0.5, y as f64 + 0.5);
                let (offset_x, offset_y) = (user_x - start_center.x, user_y - start_center.y);
                let linear_term = offset_x * delta_x + offset_y * delta_y + start_radius * delta_radius;
                let constant_term = offset_x * offset_x + offset_y * offset_y - start_radius * start_radius;
                // The biggest parameter whose circle passes through the point with a radius >= 0.
                let parameter = if quadratic_term.abs() < RADIAL_EPSILON {
                    if linear_term.abs() < RADIAL_EPSILON {
                        continue;
                    }
                    constant_term / (2.0 * linear_term)
                } else {
                    let discriminant = linear_term * linear_term - quadratic_term * constant_term;
                    if discriminant < 0.0 {
                        continue;
                    }
                    let root = discriminant.sqrt();
                    let (big, small) = (
                        (linear_term + root) / quadratic_term,
                        (linear_term - root) / quadratic_term,
                    );
                    let (big, small) = if big >= small { (big, small) } else { (small, big) };
                    if start_radius + big * delta_radius >= 0.0 {
                        big
                    } else if start_radius + small * delta_radius >= 0.0 {
                        small
                    } else {
                        continue;
                    }
                };
                let parameter = if parameter < 0.0 {
                    if options & GRADIENT_EXTEND_START == 0 {
                        continue;
                    }
                    0.0
                } else if parameter > 1.0 {
                    if options & GRADIENT_EXTEND_END == 0 {
                        continue;
                    }
                    1.0
                } else {
                    parameter
                };
                self.blend(
                    x,
                    y,
                    scaled(premultiply(gradient.at(parameter)), alpha),
                    1.0,
                    &Blend::Over,
                );
            }
        }
    }
}

/// Registers Core Graphics context path, shape, clipping, and radial-gradient functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGContextBeginPath", begin_path as usize),
        ("CGContextMoveToPoint", move_to_point as usize),
        ("CGContextAddLineToPoint", add_line_to_point as usize),
        ("CGContextClosePath", close_path as usize),
        ("CGContextAddRect", add_rect as usize),
        ("CGContextAddEllipseInRect", add_ellipse_in_rect as usize),
        ("CGContextAddArc", add_arc as usize),
        ("CGContextAddArcToPoint", add_arc_to_point as usize),
        ("CGContextAddPath", add_path as usize),
        ("CGContextDrawPath", draw_path as usize),
        ("CGContextFillPath", fill_path as usize),
        ("CGContextEOFillPath", eo_fill_path as usize),
        ("CGContextStrokePath", stroke_path as usize),
        ("CGContextClip", clip as usize),
        ("CGContextEOClip", eo_clip as usize),
        ("CGContextClipToRect", clip_to_rect as usize),
        ("CGContextResetClip", reset_clip as usize),
        ("CGContextFillEllipseInRect", fill_ellipse_in_rect as usize),
        ("CGContextStrokeEllipseInRect", stroke_ellipse_in_rect as usize),
        ("CGContextStrokeRect", stroke_rect as usize),
        ("CGContextStrokeLineSegments", stroke_line_segments as usize),
        ("CGContextDrawRadialGradient", draw_radial_gradient as usize),
    ] {
        registry.function(name, function);
    }
}

pub(super) extern "C" fn move_to_point(context: Id, x: f64, y: f64) {
    with_path("CGContextMoveToPoint", context, |surface, path| {
        path.move_to(surface.to_device()((x, y)))
    });
}

pub(super) extern "C" fn add_line_to_point(context: Id, x: f64, y: f64) {
    with_path("CGContextAddLineToPoint", context, |surface, path| {
        path.line_to(surface.to_device()((x, y)))
    });
}

pub(super) extern "C" fn add_rect(context: Id, rect: Rect) {
    with_path("CGContextAddRect", context, |surface, path| {
        path.rect(rect, &surface.to_device())
    });
}

pub(super) extern "C" fn fill_path(context: Id) {
    draw_path(context, PATH_FILL);
}

pub(super) extern "C" fn stroke_path(context: Id) {
    draw_path(context, PATH_STROKE);
}

/// Pairs of points, each pair its own line. The context's path goes first
/// (Quartz strokes them as a path of its own).
pub(super) extern "C" fn stroke_line_segments(context: Id, points: *const Point, count: usize) {
    with_path("CGContextStrokeLineSegments", context, |_, path| {
        *path = Outline::default()
    });
    if points.is_null() {
        return;
    }
    let points = unsafe { std::slice::from_raw_parts(points, count) }.to_vec();
    draw_shape("CGContextStrokeLineSegments", context, PATH_STROKE, |outline, map| {
        for pair in points.chunks_exact(2) {
            outline.move_to(map((pair[0].x, pair[0].y)));
            outline.line_to(map((pair[1].x, pair[1].y)));
        }
    });
}

/// The context's path, edited in place.
fn with_path(function: &str, context: Id, work: impl FnOnce(&mut Canvas, &mut Outline)) {
    if let Some(mut surface) = canvas(function, context) {
        let mut path = std::mem::take(&mut surface.path);
        work(&mut surface, &mut path);
        surface.path = path;
    }
}

extern "C" fn begin_path(context: Id) {
    with_path("CGContextBeginPath", context, |_, path| *path = Outline::default());
}

extern "C" fn close_path(context: Id) {
    with_path("CGContextClosePath", context, |_, path| path.close());
}

extern "C" fn add_ellipse_in_rect(context: Id, rect: Rect) {
    with_path("CGContextAddEllipseInRect", context, |surface, path| {
        path.ellipse(rect, &surface.to_device())
    });
}

extern "C" fn add_arc(context: Id, x: f64, y: f64, radius: f64, start: f64, end: f64, clockwise: i32) {
    with_path("CGContextAddArc", context, |surface, path| {
        path.arc((x, y), radius, start, end, clockwise != 0, &surface.to_device())
    });
}

extern "C" fn add_arc_to_point(context: Id, x1: f64, y1: f64, x2: f64, y2: f64, radius: f64) {
    with_path("CGContextAddArcToPoint", context, |surface, path| {
        let Some(inverse) = geometry::invert(surface.state.ctm) else {
            return;
        };
        path.arc_to_point((x1, y1), (x2, y2), radius, &surface.to_device(), &|(x, y)| {
            geometry::apply(inverse, x, y)
        });
    });
}

extern "C" fn add_path(context: Id, other: Id) {
    let Some(other) = path_state(other) else {
        complain("CGContextAddPath", "path", other);
        return;
    };
    let other = other.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    with_path("CGContextAddPath", context, |surface, path| {
        path.append(&other, &surface.to_device())
    });
}

/// Draws the context's path and starts a new one (CGContextDrawPath).
extern "C" fn draw_path(context: Id, mode: i32) {
    let paint = ShapePaint {
        fill: matches!(mode, PATH_FILL | PATH_EO_FILL | PATH_FILL_STROKE | PATH_EO_FILL_STROKE),
        even_odd: matches!(mode, PATH_EO_FILL | PATH_EO_FILL_STROKE),
        stroke: matches!(mode, PATH_STROKE | PATH_FILL_STROKE | PATH_EO_FILL_STROKE),
    };
    if keep_shape("CGContextDrawPath", context, paint, |surface| {
        std::mem::take(&mut surface.path)
    }) {
        return;
    }
    with_path("CGContextDrawPath", context, |surface, path| {
        let stroked = matches!(mode, PATH_STROKE | PATH_FILL_STROKE | PATH_EO_FILL_STROKE);
        surface.shadowed(
            |target| target.outline_area(path, stroked),
            |target, by| {
                let path = &path.moved(by);
                if matches!(mode, PATH_FILL | PATH_FILL_STROKE) {
                    target.fill_outline(path, false);
                }
                if matches!(mode, PATH_EO_FILL | PATH_EO_FILL_STROKE) {
                    target.fill_outline(path, true);
                }
                if matches!(mode, PATH_STROKE | PATH_FILL_STROKE | PATH_EO_FILL_STROKE) {
                    target.stroke_outline(path);
                }
            },
        );
        *path = Outline::default();
    });
}

extern "C" fn eo_fill_path(context: Id) {
    draw_path(context, PATH_EO_FILL);
}

extern "C" fn clip(context: Id) {
    with_path("CGContextClip", context, |surface, path| {
        surface.clip_to(path, false);
        *path = Outline::default();
    });
}

extern "C" fn eo_clip(context: Id) {
    with_path("CGContextEOClip", context, |surface, path| {
        surface.clip_to(path, true);
        *path = Outline::default();
    });
}

extern "C" fn clip_to_rect(context: Id, rect: Rect) {
    with_path("CGContextClipToRect", context, |surface, _| {
        let mut outline = Outline::default();
        outline.rect(rect, &surface.to_device());
        surface.clip_to(&outline, false);
    });
}

/// Drops every clip, so drawing reaches the whole context again.
extern "C" fn reset_clip(context: Id) {
    if let Some(mut surface) = canvas("CGContextResetClip", context) {
        surface.state.clip = None;
    }
}

/// Draws a shape of its own without touching the context's path.
fn draw_shape(function: &str, context: Id, mode: i32, build: impl Fn(&mut Outline, &dyn Fn((f64, f64)) -> (f64, f64))) {
    let paint = if mode == PATH_FILL {
        ShapePaint::FILL
    } else {
        ShapePaint::STROKE
    };
    let kept = keep_shape(function, context, paint, |surface| {
        let mut outline = Outline::default();
        build(&mut outline, &surface.to_device());
        outline
    });
    if kept {
        return;
    }
    if let Some(mut surface) = canvas(function, context) {
        let mut outline = Outline::default();
        build(&mut outline, &surface.to_device());
        surface.shadowed(
            |target| target.outline_area(&outline, mode != PATH_FILL),
            |target, by| {
                let outline = outline.moved(by);
                if mode == PATH_FILL {
                    target.fill_outline(&outline, false);
                } else {
                    target.stroke_outline(&outline);
                }
            },
        );
    }
}

extern "C" fn fill_ellipse_in_rect(context: Id, rect: Rect) {
    draw_shape("CGContextFillEllipseInRect", context, PATH_FILL, |outline, map| {
        outline.ellipse(rect, map)
    });
}

extern "C" fn stroke_ellipse_in_rect(context: Id, rect: Rect) {
    draw_shape("CGContextStrokeEllipseInRect", context, PATH_STROKE, |outline, map| {
        outline.ellipse(rect, map)
    });
}

extern "C" fn stroke_rect(context: Id, rect: Rect) {
    draw_shape("CGContextStrokeRect", context, PATH_STROKE, |outline, map| {
        outline.rect(rect, map)
    });
}

extern "C" fn draw_radial_gradient(
    context: Id,
    gradient: Id,
    start: Point,
    start_radius: f64,
    end: Point,
    end_radius: f64,
    options: u32,
) {
    let Some(gradient_data) = state::<Gradient>(gradient, classes().gradient) else {
        complain("CGContextDrawRadialGradient", "gradient", gradient);
        return;
    };
    if let Some(mut surface) = canvas("CGContextDrawRadialGradient", context) {
        surface.shadowed(Canvas::whole, |target, _| {
            target.draw_radial_gradient(gradient_data, start, start_radius, end, end_radius, options)
        });
    }
}
