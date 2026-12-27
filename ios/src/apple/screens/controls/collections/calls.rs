//! Small helpers of the collection view: index paths, messages whose arguments or answers are numbers, and texts.
//!
//! Used by everything in `super`. Uses `graphics::geometry`, `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: index paths, index sets, messages, texts and numbers.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Transform};
use crate::apple::shared::asking::ask;
use crate::apple_objects::runtime::{self, Id, Sel};

// ----- Index paths -----

/// An `NSIndexPath` of these numbers: section and item for a cell, one number for a view of the whole layout.
pub(in crate::apple::screens::controls) fn path_id(path: &[usize]) -> Id {
    let class = runtime::class_named("NSIndexPath");
    match path {
        [section, item] => runtime::send(class, "indexPathForItem:inSection:", &[*item, *section]),
        _ => runtime::send(
            class,
            "indexPathWithIndexes:length:",
            &[path.as_ptr() as usize, path.len()],
        ),
    }
}

pub(super) fn path_of(path: Id) -> Vec<usize> {
    if path == 0 {
        return Vec::new();
    }
    let long = runtime::send(path, "length", &[]);
    (0..long)
        .map(|place| runtime::send(path, "indexAtPosition:", &[place]))
        .collect()
}

pub(super) fn paths_of(list: Id) -> Vec<Vec<usize>> {
    if list == 0 {
        return Vec::new();
    }
    collections::array_items(list).into_iter().map(path_of).collect()
}

/// An autoreleased array of index paths.
pub(super) fn paths_id<'path>(paths: impl IntoIterator<Item = &'path Vec<usize>>) -> Id {
    let paths: Vec<Id> = paths.into_iter().map(|path| path_id(path)).collect();
    collections::array_autoreleased(&paths)
}

pub(super) fn path_text(path: Id, between: &str) -> String {
    let parts: Vec<String> = path_of(path).iter().map(usize::to_string).collect();
    parts.join(between)
}

/// The numbers in an `NSIndexSet`, smallest first.
pub(super) fn numbers_of(set: Id) -> Vec<usize> {
    let mut numbers = Vec::new();
    if set == 0 {
        return numbers;
    }
    let mut next = runtime::send(set, "firstIndex", &[]);
    while next != super::NOT_FOUND {
        numbers.push(next);
        next = runtime::send(set, "indexGreaterThanIndex:", &[next]);
    }
    numbers
}

// ----- Messages -----

/// The method `name` of `object` as the function it is, and its selector.
pub(super) fn method<Function: Copy>(object: Id, name: &str) -> Option<(Function, Sel)> {
    const { assert!(std::mem::size_of::<Function>() == std::mem::size_of::<usize>()) }
    if object == 0 {
        return None;
    }
    let selector = runtime::sel(name);
    let found = runtime::imp_to_tell(object, selector)?;
    Some((unsafe { std::mem::transmute_copy(&found) }, selector))
}

/// What `name`, which takes a rectangle, answers.
pub(super) fn with_rect(object: Id, name: &str, rect: Rect) -> usize {
    method::<extern "C" fn(Id, Sel, Rect) -> usize>(object, name)
        .map_or(0, |(function, selector)| function(object, selector, rect))
}

/// What `name`, which takes a point, answers; the point itself without such a method.
pub(super) fn point_for(object: Id, name: &str, point: Point) -> Point {
    method::<extern "C" fn(Id, Sel, Point) -> Point>(object, name)
        .map_or(point, |(function, selector)| function(object, selector, point))
}

/// Whether the object has a method of this name and it answers yes; `usual` when it has none.
pub(super) fn allows(object: Id, name: &str, arguments: &[usize], usual: bool) -> bool {
    match object != 0 && runtime::responds(object, name) {
        true => runtime::send(object, name, arguments) & 0xFF != 0,
        false => usual,
    }
}

/// Sends a message to a delegate that has a method for it, and gives its answer.
pub(super) fn tell(object: Id, name: &str, arguments: &[usize]) -> Option<usize> {
    crate::apple::screens::controls::helpers::tell(object, name, arguments)
}

/// Whether a view has a transform that moves it from its plain frame.
pub(super) fn is_turned(view: Id) -> bool {
    let transform: Transform = match method::<extern "C" fn(Id, Sel) -> Transform>(view, "transform") {
        Some((function, selector)) => function(view, selector),
        None => return false,
    };
    transform != crate::apple::graphics::geometry::IDENTITY
}

/// The part of a scroll view's content that shows.
pub(super) fn bounds_of(view: Id) -> Rect {
    ask(view, "bounds")
}

// ----- Texts and numbers -----

pub(super) fn texts_equal(first: Id, second: Id) -> bool {
    first == second || (first != 0 && second != 0 && string::get(first) == string::get(second))
}

/// A number as `description` writes it: no digits after the point that say nothing.
pub(super) fn short_number(value: f64) -> String {
    let text = format!("{value:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub(super) fn meets(first: Rect, second: Rect) -> bool {
    first.origin.x < second.origin.x + second.size.width
        && second.origin.x < first.origin.x + first.size.width
        && first.origin.y < second.origin.y + second.size.height
        && second.origin.y < first.origin.y + first.size.height
}

pub(super) fn holds(outer: Rect, inner: Rect) -> bool {
    inner.origin.x >= outer.origin.x
        && inner.origin.y >= outer.origin.y
        && inner.origin.x + inner.size.width <= outer.origin.x + outer.size.width
        && inner.origin.y + inner.size.height <= outer.origin.y + outer.size.height
}
