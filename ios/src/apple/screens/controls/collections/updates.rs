//! Changes of a collection view's items: inserting, removing, moving and reloading, alone or many at once.
//!
//! Used by `super::{register, layout, state, diffable, reordering}`. Uses `super::{item_maps, showing, state, layout,
//! attributes, calls}`, `views::animate_here`, `core_data::collections` and `shared`.
//!
//! The data source has changed already when a change is told. So the counts are asked anew and checked, every
//! element finds its new place, and all of them move there together.
//!
//! Main parts, in order: `Change` and `Transition`, `register`, the messages, a batch, the change itself, its
//! animation, and where elements come from and go to.

use std::collections::HashMap;

use super::attributes;
use super::calls::{bounds_of, numbers_of, path_id, path_of, paths_of, point_for};
use super::item_maps::{Maps, Problem};
use super::state::{with, Shown};
use super::view::{layout_of, point_from_delegate, source_of};
use super::{layout, showing, Category, Element, NOT_FOUND};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::drag_and_drop::extra_rows;
use crate::apple::screens::views::{animate_here, may_animate};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{self, call_block, BlockHeader};

const SECONDS: f64 = 0.3;

/// One thing a program told: about an item (`[section, item]`) or a whole section (`[section]`).
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Change {
    /// Where it is after all changes.
    Insert(Vec<usize>),
    /// Where it was before all changes.
    Delete(Vec<usize>),
    Reload(Vec<usize>),
    Move(Vec<usize>, Vec<usize>),
    /// The cell stays and is only filled again.
    Refill(Vec<usize>),
}

/// A change under way: how the elements of before and after belong together.
pub(super) struct Transition {
    maps: Maps,
    /// What the layout said before, held.
    old: HashMap<Element, Id>,
}

const ITEM: &[Described] = &[Described {
    name: "UICollectionViewUpdateItem",
    properties: &[
        ("indexPathBeforeUpdate", Strong),
        ("indexPathAfterUpdate", Strong),
        ("updateAction", Whole(4)),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(ITEM);
    methods(
        runtime::class_named("UICollectionView"),
        &[
            ("reloadData", reload as usize),
            ("insertItemsAtIndexPaths:", insert_items as usize),
            ("deleteItemsAtIndexPaths:", delete_items as usize),
            ("reloadItemsAtIndexPaths:", reload_items as usize),
            ("reconfigureItemsAtIndexPaths:", refill_items as usize),
            ("moveItemAtIndexPath:toIndexPath:", move_item as usize),
            ("insertSections:", insert_sections as usize),
            ("deleteSections:", delete_sections as usize),
            ("reloadSections:", reload_sections as usize),
            ("moveSection:toSection:", move_section as usize),
            ("performBatchUpdates:completion:", batch as usize),
            ("hasUncommittedUpdates", has_changes as usize),
        ],
    );
}

// ----- The messages -----

extern "C" fn reload(this: Id, _: Sel) {
    extra_rows::forget(this);
    crate::apple::screens::controls::section_index::forget(this);
    showing::start_over(this);
}

extern "C-unwind" fn insert_items(this: Id, _: Sel, paths: Id) {
    add(this, paths_of(paths).into_iter().map(Change::Insert));
}

extern "C-unwind" fn delete_items(this: Id, _: Sel, paths: Id) {
    add(this, paths_of(paths).into_iter().map(Change::Delete));
}

extern "C-unwind" fn reload_items(this: Id, _: Sel, paths: Id) {
    add(this, paths_of(paths).into_iter().map(Change::Reload));
}

extern "C-unwind" fn refill_items(this: Id, _: Sel, paths: Id) {
    add(this, paths_of(paths).into_iter().map(Change::Refill));
}

extern "C-unwind" fn move_item(this: Id, _: Sel, from: Id, to: Id) {
    add(this, [Change::Move(path_of(from), path_of(to))]);
}

fn sections(set: Id) -> impl Iterator<Item = Vec<usize>> {
    numbers_of(set).into_iter().map(|section| vec![section])
}

extern "C-unwind" fn insert_sections(this: Id, _: Sel, set: Id) {
    add(this, sections(set).map(Change::Insert));
}

extern "C-unwind" fn delete_sections(this: Id, _: Sel, set: Id) {
    add(this, sections(set).map(Change::Delete));
}

extern "C-unwind" fn reload_sections(this: Id, _: Sel, set: Id) {
    add(this, sections(set).map(Change::Reload));
}

extern "C-unwind" fn move_section(this: Id, _: Sel, from: usize, to: usize) {
    add(this, [Change::Move(vec![from], vec![to])]);
}

extern "C" fn has_changes(this: Id, _: Sel) -> bool {
    with(this, |state| state.batches > 0 && !state.changes.is_empty())
}

/// Collects changes; outside of a batch they are made at once.
fn add(this: Id, new: impl IntoIterator<Item = Change>) {
    let new: Vec<Change> = new.into_iter().collect();
    let in_batch = with(this, |state| {
        state.changes.extend(new);
        state.batches > 0
    });
    if !in_batch {
        make_changes(this);
    }
}

// ----- A batch -----

extern "C-unwind" fn batch(this: Id, _: Sel, changes: usize, done: usize) {
    let work = || {
        if changes != 0 {
            unsafe { call_block(changes) };
        }
    };
    together(this, work, done);
}

/// Makes the changes of some work all at once.
pub(super) fn together(this: Id, work: impl FnOnce(), done: usize) {
    // The counts of before have to be known, as the block changes the data.
    if layout_of(this) != 0 && source_of(this) != 0 {
        showing::settle(this);
    }
    let done = match done {
        0 => 0,
        done => mach::block_copy(done as *mut _) as usize,
    };
    with(this, |state| {
        state.batches += 1;
        if done != 0 {
            state.completions.push(done);
        }
    });
    work();
    let is_last = with(this, |state| {
        state.batches -= 1;
        state.batches == 0
    });
    if is_last {
        make_changes(this);
    }
}

fn call_done(completions: Vec<usize>, finished: bool) {
    for block in completions {
        let header = block as *const BlockHeader;
        let call: extern "C" fn(usize, bool) = unsafe { std::mem::transmute((*header).invoke) };
        call(block, finished);
        mach::block_release(block as *mut _);
    }
}

// ----- The change itself -----

fn describe_counts(counts: &[usize]) -> String {
    let each: Vec<String> = counts.iter().map(usize::to_string).collect();
    let sections = if counts.len() == 1 { "section" } else { "sections" };
    format!(
        "{{ {} {sections} with item counts: [{}] }}",
        counts.len(),
        each.join(", ")
    )
}

fn describe_change(change: &Change) -> String {
    let place = |path: &[usize]| match path {
        [section] => format!("section ({section})"),
        [section, item] => format!("item ({section} - {item})"),
        _ => "nothing".into(),
    };
    match change {
        Change::Insert(path) => format!("Insert {}", place(path)),
        Change::Delete(path) => format!("Delete {}", place(path)),
        Change::Reload(path) => format!("Reload {}", place(path)),
        Change::Refill(path) => format!("Reconfigure {}", place(path)),
        Change::Move(from, to) => format!("Move {} to {}", place(from), place(to).replace("item ", "")),
    }
}

fn raise_wrong(old: &[usize], new: &[usize], changes: &[Change], problem: Problem) {
    let changes: Vec<String> = changes
        .iter()
        .map(|change| format!("\t{}", describe_change(change)))
        .collect();
    let why = match problem {
        Problem::Counts => {
            "the number of sections and/or items returned by the data source before and after performing the batch \
             updates are inconsistent with the updates."
        }
        Problem::Place => "an update names an item or a section that does not exist.",
    };
    let reason = format!(
        "Invalid batch updates detected: {why}\nData source before updates = {}\nData source after updates = \
         {}\nUpdates = [\n{}\n]",
        describe_counts(old),
        describe_counts(new),
        changes.join(",\n")
    );
    collections::raise_named("NSInternalInconsistencyException", reason);
}

/// Whether an item moves into a section that is itself new, or out of one that goes. An iPhone then shows
/// everything anew instead of refusing counts that do not fit.
fn moves_between_changed_sections(changes: &[Change]) -> bool {
    changes.iter().any(|change| match change {
        Change::Move(from, to) if from.len() == 2 && to.len() == 2 => {
            changes.contains(&Change::Insert(vec![to[0]])) || changes.contains(&Change::Delete(vec![from[0]]))
        }
        _ => false,
    })
}

/// Takes the view from what it showed to what the data source has now.
fn make_changes(this: Id) {
    let (changes, completions, old_counts) = with(this, |state| {
        let changes = std::mem::take(&mut state.changes);
        (changes, std::mem::take(&mut state.completions), state.counts.clone())
    });
    let (Some(old_counts), true) = (old_counts, layout_of(this) != 0) else {
        // Nothing was shown yet, so there is nothing to change from.
        with_extra_rows(this, Vec::new());
        showing::start_over(this);
        layout::soon(move || call_done(completions, true));
        return;
    };
    refill(this, &changes);
    let changes = with_extra_rows(this, changes);
    let is_plain = changes.is_empty();
    let new_counts = showing::ask_counts(this);
    let maps = match Maps::new(&old_counts, &new_counts, &changes) {
        Ok(maps) => maps,
        Err(Problem::Counts) if moves_between_changed_sections(&changes) => {
            showing::start_over(this);
            layout::soon(move || call_done(completions, true));
            return;
        }
        Err(problem) => {
            call_done(completions, false);
            raise_wrong(&old_counts, &new_counts, &changes, problem);
            return;
        }
    };
    finish_last(this);
    showing::forget_kept(this);
    learn_old(this, maps, new_counts);
    let layout = layout_of(this);
    let counts_changed = changes.iter().any(|change| !matches!(change, Change::Refill(_)));
    layout::invalidate_for_change(layout, counts_changed && !is_plain);
    with(this, |state| state.prepared = true);
    runtime::send(layout, "prepareLayout", &[]);
    showing::take_size(this);
    if !is_plain {
        runtime::send(layout, "prepareForCollectionViewUpdates:", &[items_id(&changes)]);
    }
    animate(this, layout, completions);
}

/// The changes with the paths on screen instead of the data source's, and those of rows only the list knows.
fn with_extra_rows(this: Id, changes: Vec<Change>) -> Vec<Change> {
    use extra_rows::Change as Told;
    let place = |path: &[usize]| (path[0], path[1]);
    let (mut told, mut others) = (Vec::new(), Vec::new());
    for change in changes {
        match &change {
            Change::Insert(path) if path.len() == 2 => told.push(Told::Insert(place(path))),
            Change::Delete(path) if path.len() == 2 => told.push(Told::Delete(place(path))),
            Change::Move(from, to) if from.len() == 2 => told.push(Told::Move(place(from), place(to))),
            Change::Reload(path) if path.len() == 2 => {
                let (section, item) = extra_rows::shown_before(this, place(path));
                others.push(Change::Reload(vec![section, item]));
            }
            _ => others.push(change),
        }
    }
    let path = |(section, item): extra_rows::Place| vec![section, item];
    let shown = extra_rows::made(this, &told).into_iter().map(|change| match change {
        Told::Insert(new) => Change::Insert(path(new)),
        Told::Delete(gone) => Change::Delete(path(gone)),
        Told::Move(from, to) => Change::Move(path(from), path(to)),
    });
    shown.chain(others).collect()
}

/// Moves an item on screen while a finger holds it, before the data source hears of it.
pub(super) fn move_shown(this: Id, from: &[usize], to: &[usize], context: Id) {
    let old = showing::counts(this);
    let mut new = old.clone();
    if from[0] >= new.len() || to[0] >= new.len() || new[from[0]] == 0 {
        return;
    }
    new[from[0]] -= 1;
    new[to[0]] += 1;
    let Ok(maps) = Maps::new(&old, &new, &[Change::Move(from.to_vec(), to.to_vec())]) else {
        return;
    };
    finish_last(this);
    showing::forget_kept(this);
    learn_old(this, maps, new);
    let layout = layout_of(this);
    runtime::send(layout, "invalidateLayoutWithContext:", &[context]);
    with(this, |state| state.prepared = true);
    runtime::send(layout, "prepareLayout", &[]);
    showing::take_size(this);
    animate(this, layout, Vec::new());
}

/// Has the data source fill cells again that stay where they are.
fn refill(this: Id, changes: &[Change]) {
    let source = source_of(this);
    for change in changes {
        let Change::Refill(path) = change else {
            continue;
        };
        let element = Element::beside(Category::Cell, "", path.clone());
        let shown = with(this, |state| {
            state.shown.iter().find(|shown| shown.element == element).cloned()
        });
        if let Some(shown) = shown {
            super::view::reuse_in_place(this, &element, shown.view, shown.attributes, source);
        }
    }
}

/// Remembers where everything was, and gives the views on screen the paths they have from now on.
fn learn_old(this: Id, maps: Maps, new_counts: Vec<usize>) {
    let layout = layout_of(this);
    layout::move_sizes(layout, &|element| maps.element_after(element));
    let known = with(this, |state| state.known.clone());
    let old: HashMap<Element, Id> = known
        .into_iter()
        .map(|attributes| (attributes::element_of(attributes), counted::retain(attributes)))
        .collect();
    with(this, |state| {
        state.chosen = state.chosen.iter().filter_map(|path| maps.after(path)).collect();
        state.highlighted = state.highlighted.take().and_then(|path| maps.after(&path));
        state.foretold.clear();
        state.counts = Some(new_counts);
        state.transition = Some(Transition { maps, old });
    });
}

fn items_id(changes: &[Change]) -> Id {
    let path = |path: &[usize]| match path {
        [section] => path_id(&[*section, NOT_FOUND]),
        path => path_id(path),
    };
    let items: Vec<Id> = changes
        .iter()
        .filter_map(|change| {
            let (action, before, after) = match change {
                Change::Insert(after) => (0, 0, path(after)),
                Change::Delete(before) => (1, path(before), 0),
                Change::Reload(place) => (2, path(place), path(place)),
                Change::Move(before, after) => (3, path(before), path(after)),
                Change::Refill(_) => return None,
            };
            let class = runtime::class_named("UICollectionViewUpdateItem");
            let item = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
            property_set_object(item, "indexPathBeforeUpdate", before);
            property_set_object(item, "indexPathAfterUpdate", after);
            property_set(item, "updateAction", action);
            Some(counted::autorelease(item))
        })
        .collect();
    collections::array_autoreleased(&items)
}

// ----- Its animation -----

/// Where the content shall start once all is in place: as before, unless the layout or the delegate wants another place.
fn target_offset(this: Id, layout: Id) -> Point {
    let now: Point = ask(this, "contentOffset");
    let wanted = point_for(layout, "targetContentOffsetForProposedContentOffset:", now);
    point_from_delegate(
        this,
        "collectionView:targetContentOffsetForProposedContentOffset:",
        wanted,
    )
}

/// Moves what stays, fades what comes and what goes.
fn animate(this: Id, layout: Id, completions: Vec<usize>) {
    let bounds = bounds_of(this);
    let offset = target_offset(this, layout);
    let mut target = bounds;
    target.origin = offset;
    let wanted = showing::wanted_in(this, target);
    let leaving = part_ways(this, &wanted);
    for (element, attributes) in &wanted {
        if super::state::view_for(this, element) == 0 {
            let first = asked(layout, "initial", "Appearing", element);
            let first = if first == 0 { *attributes } else { first };
            showing::bring(this, element, first);
        }
    }
    let ends: Vec<(Shown, Id)> = leaving
        .into_iter()
        .map(|shown| {
            let last = asked(layout, "final", "Disappearing", &shown.element);
            (shown, last)
        })
        .collect();
    let ending: Vec<Shown> = ends.iter().map(|(shown, _)| shown.clone()).collect();
    with(this, |state| state.leaving.extend(ending));
    let work = || {
        if offset != bounds.origin {
            send_struct(this, "setContentOffset:", offset);
        }
        for (shown, last) in &ends {
            if *last != 0 {
                showing::apply_again(shown.view, *last);
            }
        }
        for (element, attributes) in &wanted {
            showing::renew(this, element, *attributes);
        }
        runtime::send(layout, "finalizeCollectionViewUpdates", &[]);
    };
    counted::retain(this);
    let done: Box<dyn FnOnce(bool) + Send> = Box::new(move |finished| {
        finish_last(this);
        call_done(completions, finished);
        counted::release(this);
    });
    if may_animate() && runtime::send(this, "window", &[]) != 0 {
        animate_here(SECONDS, None, work, Some(done));
    } else {
        work();
        layout::soon(move || done(true));
    }
    end_transition(this);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Gives the views that stay their new paths; answers those that have to go.
fn part_ways(this: Id, wanted: &[(Element, Id)]) -> Vec<Shown> {
    with(this, |state| {
        let Some(transition) = &state.transition else {
            return Vec::new();
        };
        let (mut stay, mut go) = (Vec::new(), Vec::new());
        for mut shown in std::mem::take(&mut state.shown) {
            match transition.maps.element_after(&shown.element) {
                Some(after) if wanted.iter().any(|(element, _)| *element == after) => {
                    shown.element = after;
                    stay.push(shown);
                }
                _ => go.push(shown),
            }
        }
        state.shown = stay;
        go
    })
}

/// Asks the layout for the attributes with which an element comes or goes.
fn asked(layout: Id, when: &str, way: &str, element: &Element) -> Id {
    let path = path_id(&element.path);
    let kind = crate::apple::core_data::string::hand_out(&element.kind);
    let (what, arguments): (&str, Vec<usize>) = match element.category {
        Category::Cell => ("ItemAtIndexPath:", vec![path]),
        Category::Supplementary => ("SupplementaryElementOfKind:atIndexPath:", vec![kind, path]),
        Category::Decoration => ("DecorationElementOfKind:atIndexPath:", vec![kind, path]),
    };
    runtime::send(layout, &format!("{when}LayoutAttributesFor{way}{what}"), &arguments)
}

/// Puts away the views whose way out is over.
fn finish_last(this: Id) {
    let gone = with(this, |state| std::mem::take(&mut state.leaving));
    for shown in gone {
        showing::store(this, shown);
    }
}

fn end_transition(this: Id) {
    let transition = with(this, |state| state.transition.take());
    for attributes in transition
        .into_iter()
        .flat_map(|transition| transition.old.into_values())
    {
        counted::autorelease(attributes);
    }
}

// ----- Where elements come from and go to -----

/// How an element that comes on screen starts: from where it was before, or see-through at its place if it is new.
pub(super) fn first_attributes(view: Id, element: &Element) -> Id {
    if view == 0 {
        return 0;
    }
    let before = with(view, |state| {
        let transition = state.transition.as_ref()?;
        let old = transition.maps.element_before(element)?;
        Some(transition.old.get(&old).copied().unwrap_or(0))
    });
    match before {
        Some(0) => 0,
        Some(old) => attributes::copied(old, Some(&element.path), false),
        None => attributes::copied(showing::attributes_for(view, element), None, true),
    }
}

/// How an element that leaves the screen ends: at its new place, or see-through where it was if it is gone.
pub(super) fn last_attributes(view: Id, element: &Element) -> Id {
    if view == 0 {
        return 0;
    }
    let found = with(view, |state| {
        let transition = state.transition.as_ref()?;
        let old = transition.old.get(element).copied().unwrap_or(0);
        Some((transition.maps.element_after(element), old))
    });
    match found {
        None => 0,
        Some((None, old)) => attributes::copied(old, None, true),
        Some((Some(after), _)) => attributes::copied(showing::attributes_for(view, &after), Some(&element.path), false),
    }
}
