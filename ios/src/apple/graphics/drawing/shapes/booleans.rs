//! `CGPath`'s set operations: union, intersection, subtraction, the line variants and their relatives.
//!
//! Used by `super::register`. Uses `path_regions` for the geometry, `path_extras` for the paths'
//! outlines and `core_data::collections` for the array of components.
//!
//! Main parts, in order: `register`, the area operations, the line operations, then components,
//! flattening and `CGPathIntersectsPath`.

use super::outline::Outline;
use super::path_extras::{clone_outline, path_from_outline};
use super::path_regions::{clip_line, combine, flattened, touches, Keep, Loop};
use crate::apple::core_data::collections;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// Loops that go around less than this are slivers left by rounding.
const SMALLEST_AREA: f64 = 1e-6;

/// Registers the set operations.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CGPathCreateCopyByNormalizing", normalize as usize),
        ("CGPathCreateCopyByUnioningPath", union as usize),
        ("CGPathCreateCopyByIntersectingPath", intersect as usize),
        ("CGPathCreateCopyBySubtractingPath", subtract as usize),
        ("CGPathCreateCopyBySymmetricDifferenceOfPath", differ as usize),
        ("CGPathCreateCopyOfLineBySubtractingPath", subtract_line as usize),
        ("CGPathCreateCopyOfLineByIntersectingPath", intersect_line as usize),
        ("CGPathCreateSeparateComponents", separate as usize),
        ("CGPathCreateCopyByFlattening", flatten as usize),
        ("CGPathIntersectsPath", intersects as usize),
    ] {
        registry.function(name, function);
    }
}

fn written(loops: &[Loop]) -> Id {
    let mut outline = Outline::default();
    for part in loops {
        part.write(&mut outline);
    }
    path_from_outline(outline)
}

fn area_loops(first: &Outline, second: &Outline, even_odd: bool, keep: Keep) -> Vec<Loop> {
    let mut loops = combine(first, second, even_odd, keep);
    loops.retain(|part| part.turning_area().abs() > SMALLEST_AREA);
    loops
}

/// The area `keep` picks from two paths; 0 when either is no path.
fn area_of(path: Id, other: Id, even_odd: bool, keep: Keep) -> Id {
    match (clone_outline(path), clone_outline(other)) {
        (Some(first), Some(second)) => written(&area_loops(&first, &second, even_odd, keep)),
        _ => 0,
    }
}

extern "C" fn normalize(path: Id, even_odd: bool) -> Id {
    match clone_outline(path) {
        Some(outline) => written(&area_loops(&outline, &Outline::default(), even_odd, |first, _| first)),
        None => 0,
    }
}

extern "C" fn union(path: Id, other: Id, even_odd: bool) -> Id {
    area_of(path, other, even_odd, |first, second| first || second)
}

extern "C" fn intersect(path: Id, other: Id, even_odd: bool) -> Id {
    area_of(path, other, even_odd, |first, second| first && second)
}

extern "C" fn subtract(path: Id, other: Id, even_odd: bool) -> Id {
    area_of(path, other, even_odd, |first, second| first && !second)
}

extern "C" fn differ(path: Id, other: Id, even_odd: bool) -> Id {
    area_of(path, other, even_odd, |first, second| first != second)
}

fn line_of(path: Id, mask: Id, even_odd: bool, wants_inside: bool) -> Id {
    match (clone_outline(path), clone_outline(mask)) {
        (Some(line), Some(area)) => written(&clip_line(&line, &area, even_odd, wants_inside)),
        _ => 0,
    }
}

extern "C" fn subtract_line(path: Id, mask: Id, even_odd: bool) -> Id {
    line_of(path, mask, even_odd, false)
}

extern "C" fn intersect_line(path: Id, mask: Id, even_odd: bool) -> Id {
    line_of(path, mask, even_odd, true)
}

/// One path for each piece of the area, each with its holes, as a retained `CFArray`.
extern "C" fn separate(path: Id, even_odd: bool) -> Id {
    let Some(outline) = clone_outline(path) else {
        return 0;
    };
    let loops = area_loops(&outline, &Outline::default(), even_odd, |first, _| first);
    let (outers, holes): (Vec<Loop>, Vec<Loop>) = loops.into_iter().partition(|part| part.turning_area() > 0.0);
    let mut components: Vec<Vec<&Loop>> = outers.iter().map(|outer| vec![outer]).collect();
    for hole in &holes {
        let Some(&first) = hole.points.first() else {
            continue;
        };
        let second = hole.points.get(1).copied().unwrap_or(first);
        let middle = ((first.0 + second.0) / 2.0, (first.1 + second.1) / 2.0);
        // The smallest piece around a hole is the one it is cut out of.
        let around = outers.iter().enumerate().filter(|(_, outer)| outer.surrounds(middle));
        let smallest = around.min_by(|left, right| left.1.turning_area().total_cmp(&right.1.turning_area()));
        if let Some((index, _)) = smallest {
            components[index].push(hole);
        }
    }
    let paths: Vec<Id> = components
        .iter()
        .map(|parts| {
            let mut outline = Outline::default();
            for part in parts {
                part.write(&mut outline);
            }
            path_from_outline(outline)
        })
        .collect();
    collections::array_from(&paths)
}

extern "C" fn flatten(path: Id, tolerance: f64) -> Id {
    match clone_outline(path) {
        Some(outline) => path_from_outline(flattened(&outline, tolerance)),
        None => 0,
    }
}

extern "C" fn intersects(path: Id, other: Id, even_odd: bool) -> bool {
    let (Some(first), Some(second)) = (clone_outline(path), clone_outline(other)) else {
        return false;
    };
    touches(&first, &second) || !area_loops(&first, &second, even_odd, |one, two| one && two).is_empty()
}
