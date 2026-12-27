//! What a collection view tells its delegate and data source while elements come and go.
//!
//! Used by `super::showing`. Uses `super::{calls, reordering, showing, state, view}`, `core_data::string` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: elements that come, elements that went, and what is soon needed.

use super::calls::{path_id, paths_id, tell};
use super::showing::wanted_in;
use super::state::{with, Shown};
use super::view::tell_delegate;
use super::{reordering, Category, Element};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple_objects::runtime::{self, Id};

// ----- Elements that come and go -----

/// The path a delegate hears of an element; `None` for one the data source does not know.
fn told_path(this: Id, element: &Element) -> Option<Id> {
    let path = match element.category {
        Category::Cell => reordering::place_in_source(this, &element.path).ok()?,
        _ => element.path.clone(),
    };
    Some(path_id(&path))
}

pub(super) fn tell_will_show(this: Id, shown: &Shown) {
    let Some(path) = told_path(this, &shown.element) else {
        return;
    };
    match shown.element.category {
        Category::Cell => {
            let message = "collectionView:willDisplayCell:forItemAtIndexPath:";
            tell_delegate(this, message, &[shown.view, path]);
        }
        Category::Supplementary => {
            let kind = string::hand_out(&shown.element.kind);
            let message = "collectionView:willDisplaySupplementaryView:forElementKind:atIndexPath:";
            tell_delegate(this, message, &[shown.view, kind, path]);
        }
        Category::Decoration => {}
    }
}

pub(super) fn tell_ended(this: Id, shown: &Shown) {
    let Some(path) = told_path(this, &shown.element) else {
        return;
    };
    match shown.element.category {
        Category::Cell => {
            let message = "collectionView:didEndDisplayingCell:forItemAtIndexPath:";
            tell_delegate(this, message, &[shown.view, path]);
        }
        Category::Supplementary => {
            let kind = string::hand_out(&shown.element.kind);
            let message = "collectionView:didEndDisplayingSupplementaryView:forElementOfKind:atIndexPath:";
            tell_delegate(this, message, &[shown.view, kind, path]);
        }
        Category::Decoration => {}
    }
}

// ----- What is soon needed -----

/// Tells the data source which items come next in the direction of a scroll, and which no longer do.
pub(super) fn tell_soon_needed(this: Id, old: Rect, new: Rect) {
    let source = runtime::send(this, "prefetchDataSource", &[]);
    let (right, down) = (new.origin.x - old.origin.x, new.origin.y - old.origin.y);
    if source == 0 || (right == 0.0 && down == 0.0) || runtime::send(this, "isPrefetchingEnabled", &[]) & 0xFF == 0 {
        return;
    }
    let step = |move_by: f64, long: f64| if move_by == 0.0 { 0.0 } else { long * move_by.signum() };
    let next = Rect::new(
        new.origin.x + step(right, new.size.width),
        new.origin.y + step(down, new.size.height),
        new.size.width,
        new.size.height,
    );
    let cells = |bounds: Rect| -> Vec<Vec<usize>> {
        let wanted = wanted_in(this, bounds).into_iter();
        let cells = wanted.filter(|(element, _)| element.category == Category::Cell);
        cells.map(|(element, _)| element.path).collect()
    };
    let (soon, now) = (cells(next), cells(new));
    let (start, stop) = with(this, |state| {
        let start: Vec<Vec<usize>> = soon
            .iter()
            .filter(|path| !now.contains(path) && !state.foretold.contains(*path))
            .cloned()
            .collect();
        let near = |path: &Vec<usize>| soon.contains(path) || now.contains(path);
        let stop: Vec<Vec<usize>> = state.foretold.iter().filter(|path| !near(path)).cloned().collect();
        state.foretold = soon.into_iter().filter(|path| !now.contains(path)).collect();
        (start, stop)
    });
    if !start.is_empty() {
        let message = "collectionView:prefetchItemsAtIndexPaths:";
        tell(source, message, &[this, paths_id(&start)]);
    }
    if !stop.is_empty() {
        let message = "collectionView:cancelPrefetchingForItemsAtIndexPaths:";
        tell(source, message, &[this, paths_id(&stop)]);
    }
}
