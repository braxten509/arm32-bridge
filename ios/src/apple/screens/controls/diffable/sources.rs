//! `UICollectionViewDiffableDataSource` and `UITableViewDiffableDataSource`: a view shows the last snapshot applied.
//!
//! Used by `super::{register, outlines, reordering}`. Uses `super::{changing, snapshot}`, `core_data::{collections,
//! run_loop}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, making, the snapshot, applying, `show`, questions, and what a view asks.

use super::changing::{steps, Steps};
use super::snapshot::{self, forget_reloaded, make, values, Snapshot};
use super::{answer_of, outlines, refuse, NOT_FOUND};
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::get_id;
use crate::apple::screens::views::without_animation;
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const COLLECTION: &str = "UICollectionViewDiffableDataSource";
const TABLE: &str = "UITableViewDiffableDataSource";
/// The snapshot on screen; only this file changes it.
const SNAPSHOT: &str = "shownSnapshot";
/// `UITableViewRowAnimationAutomatic`
const AUTOMATIC: isize = 100;

const CLASSES: &[Described] = &[
    Described {
        name: COLLECTION,
        properties: &[
            ("_collectionView", Weak),
            ("_cellProvider", Copied),
            ("supplementaryViewProvider", Copied),
            ("reorderingHandlers", Copied),
            ("sectionSnapshotHandlers", Copied),
        ],
        ..BARE
    },
    Described {
        name: TABLE,
        properties: &[
            ("_tableView", Weak),
            ("_cellProvider", Copied),
            ("defaultRowAnimation", Whole(AUTOMATIC)),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    for class in [COLLECTION, TABLE] {
        methods(
            runtime::class_named(class),
            &[
                ("snapshot", snapshot as usize),
                ("applySnapshot:", apply_at_once as usize),
                ("applySnapshot:animatingDifferences:", apply as usize),
                ("applySnapshot:animatingDifferences:completion:", apply_then as usize),
                ("applySnapshotUsingReloadData:", reload as usize),
                ("applySnapshotUsingReloadData:completion:", reload_then as usize),
                ("sectionIdentifierForIndex:", section_at as usize),
                ("indexForSectionIdentifier:", index_of_section as usize),
                ("itemIdentifierForIndexPath:", item_at_path as usize),
                ("indexPathForItemIdentifier:", path_of_item as usize),
            ],
        );
    }
    methods(
        runtime::class_named(COLLECTION),
        &[
            ("initWithCollectionView:cellProvider:", init_with_collection as usize),
            ("numberOfSectionsInCollectionView:", section_count as usize),
            ("collectionView:numberOfItemsInSection:", item_count as usize),
            ("collectionView:cellForItemAtIndexPath:", cell as usize),
            (
                "collectionView:viewForSupplementaryElementOfKind:atIndexPath:",
                supplementary as usize,
            ),
        ],
    );
    methods(
        runtime::class_named(TABLE),
        &[
            ("initWithTableView:cellProvider:", init_with_table as usize),
            ("numberOfSectionsInTableView:", section_count as usize),
            ("tableView:numberOfRowsInSection:", item_count as usize),
            ("tableView:cellForRowAtIndexPath:", cell as usize),
        ],
    );
}

// ----- Making -----

fn begin(this: Id, setter: &str, view: Id, provider: usize) -> Id {
    runtime::send(this, setter, &[view]);
    runtime::send(this, "set_cellProvider:", &[provider]);
    runtime::send(view, "setDataSource:", &[this]);
    this
}

extern "C" fn init_with_collection(this: Id, _: Sel, view: Id, provider: usize) -> Id {
    begin(this, "set_collectionView:", view, provider)
}

extern "C" fn init_with_table(this: Id, _: Sel, view: Id, provider: usize) -> Id {
    begin(this, "set_tableView:", view, provider)
}

/// The view that shows the data, or 0, and whether it is a table.
fn view_of(this: Id) -> (Id, bool) {
    if runtime::responds(this, "_tableView") {
        (runtime::send(this, "_tableView", &[]), true)
    } else {
        (runtime::send(this, "_collectionView", &[]), false)
    }
}

// ----- The snapshot -----

/// What the view shows now.
pub(super) fn current(this: Id) -> &'static mut Snapshot {
    if get_id(this, SNAPSHOT) == 0 {
        put(this, counted::autorelease(make(&Snapshot::default())));
    }
    values(get_id(this, SNAPSHOT))
}

/// Remembers a snapshot nobody else changes as the one on screen.
pub(super) fn put(this: Id, new: Id) {
    forget_reloaded(values(new));
    counted::autorelease(counted::retain(get_id(this, SNAPSHOT)));
    property_set_object(this, SNAPSHOT, new);
}

extern "C" fn snapshot(this: Id, _: Sel) -> Id {
    counted::autorelease(make(current(this)))
}

// ----- Applying -----

extern "C-unwind" fn apply_at_once(this: Id, _: Sel, new: Id) {
    apply_any(this, new, Way::Still, 0);
}

extern "C-unwind" fn apply(this: Id, _: Sel, new: Id, animated: bool) {
    apply_any(this, new, Way::of(animated), 0);
}

extern "C-unwind" fn apply_then(this: Id, _: Sel, new: Id, animated: bool, done: usize) {
    apply_any(this, new, Way::of(animated), done);
}

extern "C-unwind" fn reload(this: Id, _: Sel, new: Id) {
    apply_any(this, new, Way::Reload, 0);
}

extern "C-unwind" fn reload_then(this: Id, _: Sel, new: Id, done: usize) {
    apply_any(this, new, Way::Reload, done);
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Way {
    Animated,
    /// The changes are made without being seen.
    Still,
    Reload,
}

impl Way {
    pub(super) fn of(animated: bool) -> Self {
        if animated {
            Way::Animated
        } else {
            Way::Still
        }
    }
}

fn apply_any(this: Id, new: Id, way: Way, done: usize) {
    if new == 0 {
        refuse("Invalid parameter not satisfying: snapshot");
    }
    let new = make(values(new));
    outlines::follow(this, values(new));
    show(this, new, way, done);
}

/// Shows a new snapshot, which this takes over, and calls the block once everything is at its place.
pub(super) fn show(this: Id, new: Id, way: Way, done: usize) {
    let done = DoneBlock::new(done, &[]);
    counted::retain(this);
    let work = move || {
        show_on_main(this, new, way, done);
        counted::release(new);
        counted::release(this);
    };
    if run_loop::is_main_thread() {
        return work();
    }
    // A program may work out its data on a thread of its own, but goes on only once it is shown.
    let (tell, wait) = std::sync::mpsc::channel();
    let work = Box::new(move || {
        work();
        let _ = tell.send(());
    });
    run_loop::post(Work::Native(work));
    let _ = wait.recv();
}

fn show_on_main(this: Id, new: Id, way: Way, done: Option<DoneBlock>) {
    let (view, is_table) = view_of(this);
    let call = move || {
        if let Some(done) = done {
            done.call();
        }
    };
    // Without its data source a view can't show the changes one by one.
    let is_ours = view != 0 && runtime::send(view, "dataSource", &[]) == this;
    if !is_ours {
        put(this, new);
        return call();
    }
    if way == Way::Reload || (way == Way::Still && current(this).sections.is_empty()) {
        put(this, new);
        runtime::send(view, "reloadData", &[]);
        return crate::apple::screens::controls::helpers::later(call);
    }
    let steps = steps(current(this), values(new));
    if steps.is_empty() {
        put(this, new);
        return crate::apple::screens::controls::helpers::later(call);
    }
    counted::retain(new);
    let updates = answer_block(Box::new(move |_| {
        put(this, new);
        counted::release(new);
        let animation = if is_table {
            runtime::send(this, "defaultRowAnimation", &[])
        } else {
            0
        };
        make_steps(view, is_table, animation, &steps);
    }));
    let end = answer_block(Box::new(move |_| call()));
    let run = || {
        runtime::send(view, "performBatchUpdates:completion:", &[updates, end]);
    };
    match way {
        Way::Animated => run(),
        _ => without_animation(run),
    }
    for block in [updates, end] {
        counted::release(block);
    }
}

fn set_of(places: &[usize]) -> Id {
    let set = runtime::send(runtime::class_named("NSMutableIndexSet"), "indexSet", &[]);
    for &place in places {
        runtime::send(set, "addIndex:", &[place]);
    }
    set
}

fn path_id(path: (usize, usize)) -> Id {
    let class = runtime::class_named("NSIndexPath");
    runtime::send(class, "indexPathForItem:inSection:", &[path.1, path.0])
}

/// Tells the view each step in its own words.
fn make_steps(view: Id, is_table: bool, animation: usize, steps: &Steps) {
    let tell = |collection: &str, table: &str, list: Id| {
        let name = if is_table { table } else { collection };
        // A collection view takes no animation and ignores the second word.
        runtime::send(view, name, &[list, animation]);
    };
    let sections = [
        (
            "deleteSections:",
            "deleteSections:withRowAnimation:",
            &steps.gone_sections,
        ),
        (
            "insertSections:",
            "insertSections:withRowAnimation:",
            &steps.new_sections,
        ),
        (
            "reloadSections:",
            "reloadSections:withRowAnimation:",
            &steps.reloaded_sections,
        ),
    ];
    for (collection, table, places) in sections {
        if !places.is_empty() {
            tell(collection, table, set_of(places));
        }
    }
    for &(from, to) in &steps.moved_sections {
        runtime::send(view, "moveSection:toSection:", &[from, to]);
    }
    let items = [
        (
            "deleteItemsAtIndexPaths:",
            "deleteRowsAtIndexPaths:withRowAnimation:",
            &steps.gone,
        ),
        (
            "insertItemsAtIndexPaths:",
            "insertRowsAtIndexPaths:withRowAnimation:",
            &steps.new,
        ),
        (
            "reloadItemsAtIndexPaths:",
            "reloadRowsAtIndexPaths:withRowAnimation:",
            &steps.reloaded,
        ),
        (
            "reconfigureItemsAtIndexPaths:",
            "reconfigureRowsAtIndexPaths:",
            &steps.refilled,
        ),
    ];
    for (collection, table, paths) in items {
        if !paths.is_empty() {
            let paths: Vec<Id> = paths.iter().map(|&path| path_id(path)).collect();
            tell(collection, table, collections::array_autoreleased(&paths));
        }
    }
    let name = if is_table {
        "moveRowAtIndexPath:toIndexPath:"
    } else {
        "moveItemAtIndexPath:toIndexPath:"
    };
    for &(from, to) in &steps.moved {
        runtime::send(view, name, &[path_id(from), path_id(to)]);
    }
}

// ----- Questions -----

extern "C" fn section_at(this: Id, _: Sel, place: usize) -> Id {
    current(this).sections.get(place).copied().unwrap_or(0)
}

extern "C" fn index_of_section(this: Id, _: Sel, section: Id) -> usize {
    current(this).section(section).unwrap_or(NOT_FOUND)
}

/// The identifier at a path, or 0.
pub(super) fn item_at(this: Id, path: Id) -> Id {
    if path == 0 || runtime::send(path, "length", &[]) != 2 {
        return 0;
    }
    let [section, item] = ["section", "item"].map(|name| runtime::send(path, name, &[]));
    let items = current(this).items.get(section);
    items.and_then(|items| items.get(item)).copied().unwrap_or(0)
}

extern "C" fn item_at_path(this: Id, _: Sel, path: Id) -> Id {
    item_at(this, path)
}

extern "C" fn path_of_item(this: Id, _: Sel, item: Id) -> Id {
    current(this).place(item).map_or(0, path_id)
}

// ----- What a view asks -----

extern "C" fn section_count(this: Id, _: Sel, _view: Id) -> usize {
    current(this).sections.len()
}

extern "C" fn item_count(this: Id, _: Sel, _view: Id, section: usize) -> usize {
    current(this).counts().get(section).copied().unwrap_or(0)
}

extern "C-unwind" fn cell(this: Id, _: Sel, view: Id, path: Id) -> Id {
    let (item, provider) = (item_at(this, path), property_get(this, "_cellProvider").unwrap_or(0));
    if item == 0 || provider == 0 {
        refuse(&format!(
            "No item identifier found at index path {}",
            string::describe(path)
        ));
    }
    answer_of(provider as usize, [view, path, item])
}

extern "C-unwind" fn supplementary(this: Id, _: Sel, view: Id, kind: Id, path: Id) -> Id {
    match runtime::send(this, "supplementaryViewProvider", &[]) {
        0 => refuse(&format!(
            "The diffable data source has no supplementaryViewProvider to give a view of kind {} at {}",
            string::describe(kind),
            string::describe(path)
        )),
        provider => answer_of(provider, [view, kind, path]),
    }
}

/// The snapshot class, for what makes one.
pub(super) fn plain(sections: &[Id], items: &[Vec<Id>]) -> Id {
    make(&snapshot::Snapshot::with(sections, items))
}
