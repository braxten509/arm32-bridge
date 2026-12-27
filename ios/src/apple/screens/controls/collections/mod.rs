//! `UICollectionView`: a scrolling view whose cells a data source gives and a layout places.
//!
//! Used by `super::register` and `super::menus::lists`. Uses `super::helpers`, `screens::views`, `graphics`,
//! `core_data`, `shared` and `apple_objects::runtime`.
//!
//! A layout answers attributes for the elements in a rectangle; `showing` brings views for those on screen and
//! gives the others back to be used again. `updates` moves everything from one state of the data to the next.
//!
//! Main parts, in order: `Category` and `Element`, `register`, and the names games link against.

mod attributes;
mod calls;
mod cells;
mod choosing;
mod compositional;
mod controller;
mod flow;
mod flow_lines;
mod item_maps;
mod layout;
mod new_layouts;
mod registrations;
mod reordering;
mod showing;
mod state;
mod telling;
mod updates;
mod view;

pub(super) use calls::path_id;
pub(super) use compositional::{RowLook, RowPlace};

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Point;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// `NSNotFound`
const NOT_FOUND: usize = isize::MAX as usize;
const HEADER: &str = "UICollectionElementKindSectionHeader";
const FOOTER: &str = "UICollectionElementKindSectionFooter";

/// `UICollectionElementCategory`
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
enum Category {
    Cell,
    Supplementary,
    Decoration,
}

impl Category {
    fn of(number: usize) -> Self {
        match number {
            0 => Category::Cell,
            1 => Category::Supplementary,
            _ => Category::Decoration,
        }
    }
}

/// One thing a collection view can show: a cell, a view beside the cells, or decoration of the layout.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
struct Element {
    category: Category,
    /// Empty for cells.
    kind: String,
    /// Section and item, or a single number for what belongs to the whole layout.
    path: Vec<usize>,
}

impl Element {
    fn cell(section: usize, item: usize) -> Self {
        Element {
            category: Category::Cell,
            kind: String::new(),
            path: vec![section, item],
        }
    }

    fn beside(category: Category, kind: &str, path: Vec<usize>) -> Self {
        let kind = kind.to_string();
        Element { category, kind, path }
    }
}

/// The block of a list's settings that gives a row its actions at one side, or 0.
pub(super) fn swipe_provider(view: Id, path: Id, is_leading: bool) -> usize {
    let section = calls::path_of(path).first().copied().unwrap_or(0);
    compositional::swipe_provider(view, section, is_leading)
}

/// The place of a row in the list its section is, if it is one.
pub(super) fn row_place(view: Id, path: &[usize]) -> Option<RowPlace> {
    compositional::row_place(view, path)
}

/// Makes the changes some work tells all at once.
pub(super) fn change_together(view: Id, work: &mut dyn FnMut()) {
    updates::together(view, work, 0);
}

/// Where the content shall rest once a finger lets go, as the layout wants it; any other view keeps its target.
pub(super) fn target_after_dragging(view: Id, target: Point, velocity: Point) -> Point {
    if !runtime::is_kind_of(view, runtime::class_named("UICollectionView")) {
        return target;
    }
    let layout = view::layout_of(view);
    let message = "targetContentOffsetForProposedContentOffset:withScrollingVelocity:";
    type Choose = extern "C" fn(Id, Sel, Point, Point) -> Point;
    calls::method::<Choose>(layout, message)
        .map_or(target, |(choose, selector)| choose(layout, selector, target, velocity))
}

/// Tells the lines around a list cell that its text begins somewhere else now.
pub(super) fn text_moved(view: Id, cell: Id, path: Id) -> bool {
    compositional::text_moved(view, cell, &calls::path_of(path))
}

pub(super) fn register(registry: &mut Registry) {
    attributes::register();
    cells::register();
    layout::register();
    flow::register();
    compositional::register(registry);
    view::register();
    updates::register();
    choosing::register();
    reordering::register();
    registrations::register();
    new_layouts::register();
    controller::register();
    for name in [HEADER, FOOTER] {
        registry.data(name, leak(string::make(name)));
    }
    registry.data("UICollectionViewFlowLayoutAutomaticSize", leak(flow::AUTOMATIC));
}
