//! The open icons that stand for iPhone symbol names: the tables, and an icon's outlines as paths.
//!
//! Used by `super::reading` and `super::painting`. Uses `names.tsv`, `icons.tsv` (made by
//! `tools/generate_symbol_icons.py`), `words.txt`, and `super::super::shapes`.
//!
//! Main parts, in order: the tables, finding a name, tracing an outline, and its box.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use super::super::{path_close, path_curve, path_line, path_move};
use crate::apple::graphics::geometry::Point;
use crate::apple_objects::runtime::Id;

/// How many steps of a path make the side of the square.
const STEPS: f64 = 960.0;

pub(super) struct Icon {
    pub(super) outlines: Vec<&'static str>,
    /// The same as one full shape, for the names with `fill`; often there is none.
    pub(super) filled: Vec<&'static str>,
}

pub(super) enum Stand {
    Drawn(&'static Icon),
    Letters(&'static str),
}

pub(super) struct Named {
    pub(super) stand: Stand,
    /// The outlines that light up one after the other as a variable value grows.
    pub(super) lights: Vec<Vec<usize>>,
}

fn lines(table: &'static str) -> impl Iterator<Item = std::str::Split<'static, char>> {
    table
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.split('\t'))
}

fn icons() -> &'static HashMap<&'static str, Icon> {
    static ICONS: OnceLock<HashMap<&'static str, Icon>> = OnceLock::new();
    let paths = |text: Option<&'static str>| text.map_or_else(Vec::new, |text| text.split('|').collect());
    ICONS.get_or_init(|| {
        lines(include_str!("icons.tsv"))
            .filter_map(|mut parts| {
                let name = parts.next()?;
                let icon = Icon {
                    outlines: paths(parts.next()),
                    filled: paths(parts.next()),
                };
                Some((name, icon))
            })
            .collect()
    })
}

/// What stands for exactly this symbol name.
pub(super) fn named(name: &str) -> Option<&'static Named> {
    static NAMES: OnceLock<HashMap<&'static str, Named>> = OnceLock::new();
    let lights = |text: &'static str| {
        text.split(' ')
            .map(|step| step.split('+').filter_map(|place| place.parse().ok()).collect())
            .collect()
    };
    let names = NAMES.get_or_init(|| {
        lines(include_str!("names.tsv"))
            .filter_map(|mut parts| {
                let (name, stand) = (parts.next()?, parts.next()?);
                let stand = match stand.strip_prefix("letter:") {
                    Some(text) => Stand::Letters(text),
                    None => Stand::Drawn(icons().get(stand)?),
                };
                let lights = parts.next().map_or_else(Vec::new, lights);
                Some((name, Named { stand, lights }))
            })
            .collect()
    });
    names.get(name)
}

/// Whether Apple's symbol names have this word: a name with any other is one of the app's own.
pub(super) fn is_word(word: &str) -> bool {
    static WORDS: OnceLock<HashSet<&'static str>> = OnceLock::new();
    WORDS
        .get_or_init(|| include_str!("words.txt").split_whitespace().collect())
        .contains(word)
}

/// The letters of an outline with their numbers: whole steps, a sign or a blank between them.
fn commands(outline: &str) -> impl Iterator<Item = (char, Vec<f64>)> + '_ {
    let mut rest = outline;
    std::iter::from_fn(move || {
        let letter = rest.chars().next()?;
        let after = &rest[letter.len_utf8()..];
        let end = after
            .find(|letter: char| letter.is_ascii_uppercase())
            .unwrap_or(after.len());
        rest = &after[end..];
        let mut numbers = Vec::new();
        let mut start = 0;
        let text = &after[..end];
        for (place, letter) in text.char_indices().chain([(end, ' ')]) {
            if (letter == ' ' || letter == '-') && place > start {
                numbers.extend(text[start..place].trim().parse::<f64>().ok());
                start = place;
            }
        }
        Some((letter, numbers))
    })
}

/// Goes along an outline in a square of side 1, telling each command and its points.
fn follow(outline: &str, mut each: impl FnMut(char, &[(f64, f64)])) {
    let (mut here, mut begin) = ((0.0, 0.0), (0.0, 0.0));
    for (letter, numbers) in commands(outline) {
        let points: Vec<(f64, f64)> = numbers
            .chunks_exact(2)
            .map(|pair| (here.0 + pair[0] / STEPS, here.1 + pair[1] / STEPS))
            .collect();
        each(letter, &points);
        here = points.last().copied().unwrap_or(begin);
        if letter == 'M' {
            begin = here;
        }
    }
}

/// Adds an outline to a path; `at` turns places in the square into the picture's points.
pub(super) fn trace(path: Id, outline: &str, at: &dyn Fn((f64, f64)) -> Point) {
    follow(outline, |letter, points| match (letter, points) {
        ('M', [point]) => path_move(path, at(*point)),
        ('L', [point]) => path_line(path, at(*point)),
        ('C', [first, second, end]) => path_curve(path, at(*first), at(*second), at(*end)),
        ('Z', _) => path_close(path),
        _ => {}
    });
}

/// How far an outline reaches, and whether it goes around something.
#[derive(Clone, Copy)]
pub(super) struct Reach {
    from: (f64, f64),
    to: (f64, f64),
    pub(super) is_around: bool,
}

impl Reach {
    pub(super) fn of(outline: &str) -> Reach {
        let mut reach = Reach {
            from: (1.0, 1.0),
            to: (0.0, 0.0),
            is_around: false,
        };
        let mut ends = Vec::new();
        let mut is_closed = false;
        follow(outline, |letter, points| {
            is_closed |= letter == 'Z';
            // The handles of a curve lie outside it, by little in these drawings.
            ends.extend(points.last().copied());
        });
        for &(x, y) in &ends {
            reach.from = (reach.from.0.min(x), reach.from.1.min(y));
            reach.to = (reach.to.0.max(x), reach.to.1.max(y));
        }
        if let (Some(first), Some(last)) = (ends.first(), ends.last()) {
            // Many icons leave out a straight side that another outline draws.
            const NEAR: f64 = 0.02;
            let is_straight = (first.0 - last.0).abs() < NEAR || (first.1 - last.1).abs() < NEAR;
            reach.is_around = is_closed || (is_straight && ends.len() > 3 && reach.size() > 0.1);
        }
        reach
    }

    pub(super) fn size(&self) -> f64 {
        (self.to.0 - self.from.0).max(0.0) * (self.to.1 - self.from.1).max(0.0)
    }

    pub(super) fn holds(&self, other: &Reach) -> bool {
        self.from.0 < other.from.0 && self.from.1 < other.from.1 && self.to.0 > other.to.0 && self.to.1 > other.to.1
    }
}
