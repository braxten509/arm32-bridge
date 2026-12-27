//! The plain shapes in and around symbols: `circle`, `square`, `triangle`, `shield`, and which part of one is full.
//!
//! Used by `super::reading` by name and `super::painting`. Uses `super::icons` for two of the shapes and
//! `super::super::shapes`.
//!
//! Main parts, in order: `Form`, its outline and the room in it, and `Part`.

use super::super::{new_path, path_close, path_line, path_move, path_oval, path_rounded_rect};
use super::icons::{named, trace, Stand};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple_objects::runtime::Id;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Form {
    Circle,
    Square,
    /// A square with rounder corners, as app icons have.
    App,
    Rectangle,
    TallRectangle,
    Capsule,
    TallCapsule,
    Oval,
    TallOval,
    Diamond,
    Triangle,
    Pentagon,
    Hexagon,
    Octagon,
    Shield,
    Seal,
}

/// How much of the square's side the flatter shapes leave out.
const FLAT: f64 = 0.24;

impl Form {
    pub(super) fn named(word: &str) -> Option<Form> {
        Some(match word {
            "circle" => Form::Circle,
            "square" => Form::Square,
            "app" => Form::App,
            "rectangle" => Form::Rectangle,
            "capsule" => Form::Capsule,
            "oval" => Form::Oval,
            "diamond" => Form::Diamond,
            "triangle" => Form::Triangle,
            "pentagon" => Form::Pentagon,
            "hexagon" => Form::Hexagon,
            "octagon" => Form::Octagon,
            "shield" => Form::Shield,
            "seal" => Form::Seal,
            _ => return None,
        })
    }

    /// The same upright, for `portrait`.
    pub(super) fn standing(self) -> Form {
        match self {
            Form::Rectangle => Form::TallRectangle,
            Form::Capsule => Form::TallCapsule,
            Form::Oval => Form::TallOval,
            other => other,
        }
    }

    /// Where it lies in a square of side 1.
    pub(super) fn room(self) -> Rect {
        match self {
            Form::Rectangle | Form::Capsule | Form::Oval => Rect::new(0.0, FLAT / 2.0, 1.0, 1.0 - FLAT),
            Form::TallRectangle | Form::TallCapsule | Form::TallOval => Rect::new(FLAT / 2.0, 0.0, 1.0 - FLAT, 1.0),
            _ => Rect::new(0.0, 0.0, 1.0, 1.0),
        }
    }

    /// The corner and the size of the square for what stands inside.
    pub(super) fn inner(self) -> (f64, f64, f64) {
        let (lower, part) = match self {
            // A triangle has its room lower down.
            Form::Triangle => (0.09, 0.5),
            Form::Shield => (-0.03, 0.5),
            _ => (0.0, 0.54),
        };
        ((1.0 - part) / 2.0, (1.0 - part) / 2.0 + lower, part)
    }

    /// An owned path of the shape, `less` of the square's side smaller all around.
    pub(super) fn path(self, less: f64, at: &dyn Fn((f64, f64)) -> Point) -> Id {
        let path = new_path();
        let room = self.room();
        let (from, to) = (
            at((room.origin.x + less, room.origin.y + less)),
            at((
                room.origin.x + room.size.width - less,
                room.origin.y + room.size.height - less,
            )),
        );
        let rect = Rect::new(from.x, from.y, to.x - from.x, to.y - from.y);
        let shorter = rect.size.width.min(rect.size.height);
        let corners = |count: usize, first: f64| -> Vec<(f64, f64)> {
            let corner = |number: usize| {
                let turn = (first + number as f64 / count as f64) * std::f64::consts::TAU;
                (0.5 + turn.cos() * (0.5 - less), 0.5 + turn.sin() * (0.5 - less))
            };
            (0..count).map(corner).collect()
        };
        let points = match self {
            Form::Circle | Form::Oval | Form::TallOval => {
                path_oval(path, rect);
                return path;
            }
            Form::Shield | Form::Seal => {
                let name = if self == Form::Shield { "shield" } else { "seal" };
                if let Some(Stand::Drawn(icon)) = named(name).map(|known| &known.stand) {
                    // The icons keep some room at the sides of their square, which a frame shall not have.
                    const WIDER: f64 = 1.16;
                    let wider = |(x, y): (f64, f64)| at((0.5 + (x - 0.5) * WIDER, 0.5 + (y - 0.5) * WIDER));
                    trace(path, icon.outlines[0], &wider);
                }
                return path;
            }
            Form::Triangle => vec![(0.5, 0.05 + less), (1.0 - less, 0.94 - less), (less, 0.94 - less)],
            Form::Diamond => corners(4, 0.0),
            Form::Pentagon => corners(5, -0.25),
            Form::Hexagon => corners(6, 0.0),
            Form::Octagon => corners(8, 1.0 / 16.0),
            _ => {
                let corner = match self {
                    Form::Capsule | Form::TallCapsule => 0.5,
                    Form::App => 0.28,
                    _ => 0.18,
                };
                path_rounded_rect(path, rect, corner * shorter);
                return path;
            }
        };
        path_move(path, at(points[0]));
        points[1..].iter().for_each(|&point| path_line(path, at(point)));
        path_close(path);
        path
    }
}

/// Which part of a shape is full: `lefthalf.filled`, `bottomthird.inset.filled`.
pub(super) struct Part {
    pub(super) from: (f64, f64),
    pub(super) to: (f64, f64),
    /// The full part keeps away from the shape's line.
    pub(super) is_inset: bool,
}

pub(super) fn part_of(words: &[&str]) -> Option<Part> {
    /// How the words for a side begin, and whether they mean the sides or the height.
    const SIDES: [(&str, bool, bool); 6] = [
        ("left", true, true),
        ("leading", true, true),
        ("right", true, false),
        ("trailing", true, false),
        ("top", false, true),
        ("bottom", false, false),
    ];
    let mut part = Part {
        from: (0.0, 0.0),
        to: (1.0, 1.0),
        is_inset: words.contains(&"inset"),
    };
    let mut is_part = part.is_inset;
    for word in words.iter().skip(1) {
        let mut rest = *word;
        let mut limits = Vec::new();
        while let Some((begin, across, is_first)) = SIDES.iter().find(|side| rest.starts_with(side.0)) {
            rest = &rest[begin.len()..];
            limits.push((*across, *is_first));
        }
        let much = match (rest, limits.len()) {
            ("half", 1) => 0.5,
            ("third", 1) => 1.0 / 3.0,
            ("" | "quarter", 2) => 0.5,
            _ if *word == "center" => {
                (part.from, part.to) = ((0.25, 0.25), (0.75, 0.75));
                is_part = true;
                continue;
            }
            _ => continue,
        };
        is_part = true;
        for (across, is_first) in limits {
            let (from, to) = if is_first { (0.0, much) } else { (1.0 - much, 1.0) };
            if across {
                (part.from.0, part.to.0) = (from, to);
            } else {
                (part.from.1, part.to.1) = (from, to);
            }
        }
    }
    is_part.then_some(part)
}
