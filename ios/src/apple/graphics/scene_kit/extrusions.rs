//! Solid bodies made from flat outlines: `SCNShape` and the letters of `SCNText`.
//!
//! Used by `super::register`. Uses `super::{geometry, geometry_buffers, math, shape_pieces}`,
//! `crate::apple::graphics::{core_text, drawing}`, `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Slanted edges (`chamferRadius`) are kept but not made. A body lies half before and half behind z = 0.
//!
//! Main parts, in order: `register`, filling an outline, the body, and the methods of both classes.

use super::geometry::set_procedural_mesh;
use super::geometry_buffers::DecodedMesh;
use super::math::ScnVector3;
use super::shape_pieces::{read_f64, write_f64};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::core_text::{text_outlines, Cut, Setting, Way};
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Whole};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEPTH: &str = "scnBodyDepth";
/// Heights closer than this are one.
const SAME_HEIGHT: f64 = 1e-6;
/// The usual size of `SCNText`'s letters.
pub(super) const LETTER_SIZE: f64 = 12.0;

const SHAPE: &[Described] = &[Described {
    name: "SCNShape",
    parent: "SCNGeometry",
    properties: &[
        ("chamferRadius", Real(0.0)),
        ("chamferMode", Whole(0)),
        ("chamferProfile", Copied),
    ],
    ..BARE
}];

const TEXT: &[Described] = &[Described {
    name: "SCNText",
    properties: &[
        ("chamferRadius", Real(0.0)),
        ("chamferProfile", Copied),
        ("flatness", Real(1.0)),
        ("keptWrapped", Flag(false)),
        ("keptTruncation", Copied),
        ("keptAlignment", Copied),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(SHAPE);
    extend(TEXT);
    let shape = runtime::class_named("SCNShape");
    class_methods(shape, &[("shapeWithPath:extrusionDepth:", shape_with_path as usize)]);
    methods(
        shape,
        &[
            ("path", path as usize),
            ("setPath:", set_path as usize),
            ("extrusionDepth", shape_depth as usize),
            ("setExtrusionDepth:", set_shape_depth as usize),
        ],
    );
    methods(
        runtime::class_named("SCNText"),
        &[
            ("containerFrame", container as usize),
            ("setContainerFrame:", set_container as usize),
            ("textSize", text_size as usize),
            ("isWrapped", is_wrapped as usize),
            ("setWrapped:", set_wrapped as usize),
            ("alignmentMode", way as usize),
            ("setAlignmentMode:", set_way as usize),
            ("truncationMode", cut as usize),
            ("setTruncationMode:", set_cut as usize),
        ],
    );
}

type Outline = Vec<Vec<Point>>;

// ----- Filling an outline -----

/// Cuts what an outline holds into four-sided pieces with level tops and bottoms: `[left, right]` at the bottom,
/// then at the top. A figure within another is a hole.
fn pieces(outline: &Outline) -> Vec<[Point; 4]> {
    let mut edges = Vec::new();
    for figure in outline.iter().filter(|figure| figure.len() > 2) {
        let next = figure.iter().cycle().skip(1);
        for (from, to) in figure.iter().zip(next) {
            if (from.y - to.y).abs() > SAME_HEIGHT {
                edges.push(if from.y < to.y { (*from, *to) } else { (*to, *from) });
            }
        }
    }
    let mut heights: Vec<f64> = edges.iter().flat_map(|(low, high)| [low.y, high.y]).collect();
    heights.sort_by(f64::total_cmp);
    heights.dedup_by(|one, other| (*one - *other).abs() < SAME_HEIGHT);
    let mut found = Vec::new();
    for band in heights.windows(2) {
        let (bottom, top) = (band[0], band[1]);
        let middle = (bottom + top) / 2.0;
        let across = |(low, high): &(Point, Point), y: f64| {
            low.x + (high.x - low.x) * ((y - low.y) / (high.y - low.y)).clamp(0.0, 1.0)
        };
        let mut crossing: Vec<&(Point, Point)> = edges
            .iter()
            .filter(|(low, high)| low.y < middle && middle < high.y)
            .collect();
        crossing.sort_by(|one, other| across(one, middle).total_cmp(&across(other, middle)));
        for pair in crossing.chunks_exact(2) {
            let point = |edge, y| Point { x: across(edge, y), y };
            found.push([
                point(pair[0], bottom),
                point(pair[1], bottom),
                point(pair[0], top),
                point(pair[1], top),
            ]);
        }
    }
    found
}

/// Whether a figure goes around against the clock, seen from the front.
fn area_of(figure: &[Point]) -> f64 {
    let next = figure.iter().cycle().skip(1);
    figure
        .iter()
        .zip(next)
        .map(|(from, to)| from.x * to.y - to.x * from.y)
        .sum::<f64>()
}

/// How many other figures of the outline a figure lies in.
fn depth_in(outline: &Outline, place: usize) -> usize {
    let Some(at) = outline[place].first() else {
        return 0;
    };
    let holds = |figure: &Vec<Point>| {
        let next = figure.iter().cycle().skip(1);
        let crossed = figure.iter().zip(next).filter(|(from, to)| {
            (from.y > at.y) != (to.y > at.y) && at.x < from.x + (to.x - from.x) * (at.y - from.y) / (to.y - from.y)
        });
        crossed.count() % 2 == 1
    };
    outline
        .iter()
        .enumerate()
        .filter(|(other, figure)| *other != place && holds(figure))
        .count()
}

// ----- The body -----

struct Body {
    mesh: DecodedMesh,
    half: f32,
    /// The left bottom and the size of all outlines, for a picture on it.
    frame: (Point, Point),
}

impl Body {
    fn corner(&mut self, at: Point, z: f32, normal: ScnVector3) -> usize {
        let (low, size) = self.frame;
        self.mesh.positions.push(ScnVector3 {
            x: at.x as f32,
            y: at.y as f32,
            z,
        });
        self.mesh.normals.push(normal);
        self.mesh
            .texcoords
            .push([((at.x - low.x) / size.x) as f32, (1.0 - (at.y - low.y) / size.y) as f32]);
        self.mesh.positions.len() - 1
    }

    fn add(&mut self, outline: &Outline) {
        let half = self.half;
        for piece in pieces(outline) {
            for (element, z, way) in [(0, half, 1.0), (1, -half, -1.0)] {
                let normal = ScnVector3 { x: 0.0, y: 0.0, z: way };
                let [left, right, high_left, high_right] = piece.map(|at| self.corner(at, z, normal));
                let faces = if way > 0.0 {
                    [[left, right, high_right], [left, high_right, high_left]]
                } else {
                    [[right, left, high_left], [right, high_left, high_right]]
                };
                self.mesh.element_triangles[element].extend(faces);
            }
        }
        if half <= 0.0 {
            return;
        }
        for (place, figure) in outline.iter().enumerate().filter(|(_, figure)| figure.len() > 2) {
            // Seen from outside, the body is on the left of its edge; around a hole it is the other way.
            let hole = depth_in(outline, place) % 2 == 1;
            let turned = (area_of(figure) < 0.0) != hole;
            let next = figure.iter().cycle().skip(1);
            for (from, to) in figure.iter().zip(next) {
                let (from, to) = if turned { (*to, *from) } else { (*from, *to) };
                let (along, up) = (to.x - from.x, to.y - from.y);
                let length = along.hypot(up);
                if length < SAME_HEIGHT {
                    continue;
                }
                let normal = ScnVector3 {
                    x: (up / length) as f32,
                    y: (-along / length) as f32,
                    z: 0.0,
                };
                let [first, second, third, fourth] =
                    [(from, half), (from, -half), (to, -half), (to, half)].map(|(at, z)| self.corner(at, z, normal));
                self.mesh.element_triangles[2].extend([[first, second, third], [first, third, fourth]]);
            }
        }
    }
}

/// The front, the back and the sides of these outlines, each an element of its own.
fn body_of(outlines: &[Outline], depth: f64) -> DecodedMesh {
    let (mut low, mut high) = (
        Point {
            x: f64::MAX,
            y: f64::MAX,
        },
        Point {
            x: f64::MIN,
            y: f64::MIN,
        },
    );
    for at in outlines.iter().flatten().flatten() {
        low = Point {
            x: low.x.min(at.x),
            y: low.y.min(at.y),
        };
        high = Point {
            x: high.x.max(at.x),
            y: high.y.max(at.y),
        };
    }
    let size = Point {
        x: (high.x - low.x).max(SAME_HEIGHT),
        y: (high.y - low.y).max(SAME_HEIGHT),
    };
    let mut body = Body {
        mesh: DecodedMesh {
            element_triangles: vec![Vec::new(); 3],
            ..DecodedMesh::default()
        },
        half: (depth.max(0.0) / 2.0) as f32,
        frame: (low, size),
    };
    for outline in outlines {
        body.add(outline);
    }
    body.mesh
}

// ----- SCNShape -----

fn rebuild_shape(this: Id) {
    let curve = property_get(this, "path").unwrap_or(0) as Id;
    let picture = if curve == 0 {
        0
    } else {
        runtime::send(curve, "CGPath", &[])
    };
    let outline = if picture == 0 {
        Vec::new()
    } else {
        drawing::path_lines(picture)
    };
    set_procedural_mesh(this, body_of(&[outline], read_f64(this, DEPTH, 1.0)));
}

extern "C" fn shape_with_path(class: Class, _: Sel, path: Id, depth: f64) -> Id {
    let made = runtime::alloc_instance(class);
    property_set_object(made, "path", path);
    write_f64(made, DEPTH, depth);
    rebuild_shape(made);
    counted::autorelease(made)
}

extern "C" fn path(this: Id, _: Sel) -> Id {
    property_get(this, "path").unwrap_or(0) as Id
}

extern "C" fn set_path(this: Id, _: Sel, path: Id) {
    property_set_object(this, "path", path);
    rebuild_shape(this);
}

extern "C" fn shape_depth(this: Id, _: Sel) -> f64 {
    read_f64(this, DEPTH, 1.0)
}

extern "C" fn set_shape_depth(this: Id, _: Sel, depth: f64) {
    write_f64(this, DEPTH, depth);
    rebuild_shape(this);
}

// ----- SCNText -----

const FRAME: [&str; 4] = ["textLeft", "textBottom", "textWidth", "textHeight"];

extern "C" fn container(this: Id, _: Sel) -> Rect {
    let [x, y, width, height] = FRAME.map(|key| read_f64(this, key, 0.0));
    Rect::new(x, y, width, height)
}

extern "C" fn set_container(this: Id, _: Sel, frame: Rect) {
    let values = [frame.origin.x, frame.origin.y, frame.size.width, frame.size.height];
    for (key, value) in FRAME.into_iter().zip(values) {
        property_set(this, key, value.to_bits());
    }
    rebuild_text(this);
}

extern "C" fn text_size(this: Id, _: Sel) -> crate::apple::graphics::geometry::Size {
    let bounds = super::geometry::geometry_bounds(this).unwrap_or_default();
    crate::apple::graphics::geometry::Size {
        width: f64::from(bounds.maximum.x - bounds.minimum.x),
        height: f64::from(bounds.maximum.y - bounds.minimum.y),
    }
}

/// Makes the letters anew after the text, its font or its depth changed.
pub(super) fn rebuild_text(this: Id) {
    let held = |key: &'static str| property_get(this, key).unwrap_or(0) as Id;
    let (mut words, mut font) = (held("scnTextString"), held("scnTextFont"));
    if words != 0 && runtime::is_kind_of(words, runtime::class_named("NSAttributedString")) {
        if runtime::send(words, "length", &[]) > 0 {
            let looks = runtime::send(words, "attributesAtIndex:effectiveRange:", &[0, 0]);
            let own = collections::dictionary_get(looks, counted::autorelease(string::make("NSFont")));
            font = if own != 0 { own } else { font };
        }
        words = runtime::send(words, "string", &[]);
    }
    let text = if words == 0 { String::new() } else { string::get(words) };
    let frame = container(this, 0);
    let mode = |key: &str| match runtime::send(this, key, &[]) {
        0 => String::new(),
        mode => string::get(mode),
    };
    let setting = Setting {
        frame: (frame.size.width > 0.0 && frame.size.height > 0.0).then_some(frame),
        wraps: runtime::send(this, "isWrapped", &[]) & 0xFF != 0,
        way: match mode("alignmentMode").as_str() {
            "center" => Way::Center,
            "right" => Way::Right,
            "justified" => Way::Justified,
            _ => Way::Left,
        },
        cut: match mode("truncationMode").as_str() {
            "start" => Cut::Start,
            "middle" => Cut::Middle,
            "end" => Cut::End,
            _ => Cut::Never,
        },
    };
    let outlines = text_outlines(font, LETTER_SIZE, &text, &setting);
    set_procedural_mesh(this, body_of(&outlines, read_f64(this, "scnTextExtrusionDepth", 0.0)));
}

macro_rules! set_and_rebuild {
    ($($name:ident, $keep:literal, $value:ty;)*) => {$(
        extern "C" fn $name(this: Id, _: Sel, value: $value) {
            runtime::send(this, $keep, &[value as usize]);
            rebuild_text(this);
        }
    )*};
}
set_and_rebuild! {
    set_wrapped, "setKeptWrapped:", bool;
    set_way, "setKeptAlignment:", Id;
    set_cut, "setKeptTruncation:", Id;
}

extern "C" fn is_wrapped(this: Id, _: Sel) -> bool {
    runtime::send(this, "keptWrapped", &[]) & 0xFF != 0
}

extern "C" fn way(this: Id, _: Sel) -> Id {
    kept_or(this, "keptAlignment", "natural")
}

extern "C" fn cut(this: Id, _: Sel) -> Id {
    kept_or(this, "keptTruncation", "none")
}

fn kept_or(this: Id, key: &str, usual: &str) -> Id {
    match runtime::send(this, key, &[]) {
        0 => counted::autorelease(string::make(usual)),
        kept => kept,
    }
}
