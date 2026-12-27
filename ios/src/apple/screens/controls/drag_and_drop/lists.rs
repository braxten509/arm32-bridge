//! Tables and collection views that give and take dragged things.
//!
//! Used by `super::{register, landing}`, `controls::collections` and `screens::tables`. Uses `super::{carrying,
//! extra_rows, interactions, items, landing, session}`, `controls::helpers`, `shared` and `apple_objects::runtime`.
//!
//! A list with a drag or drop delegate gets the two interactions, whose delegate is a `Carrier` object of ours. It
//! turns their questions into those about rows and items, opens a gap where the thing would land, and scrolls when
//! the finger is near an edge.
//!
//! Main parts, in order: `Kind`, `register`, joining in, giving, taking, the place below the finger, and dropping.

use super::extra_rows::{self, Look, Place, Row};
use super::interactions::{DRAG, DROP};
use super::{landing, session, Operation};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::clamp_content_offset;
use crate::apple::screens::controls::helpers::{get_flag, get_id, new_view_named, set_frame, tell};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CARRIER: &str = "_UIListCarrier";
/// On a dragged item: the list it comes from, and where the data source of that has it.
pub(super) const FROM: &str = "draggedFromList";
pub(super) const PATH: &str = "draggedFromPath";
/// On a list: its `Carrier`, whether something is being dragged from it or over it, and the number of the gap.
const OWN_CARRIER: &str = "listCarrier";
const GIVES: &str = "hasActiveDrag";
const TAKES: &str = "hasActiveDrop";
const GAP: &str = "dropGapNumber";
/// The cell that is highlighted because the thing would go into it, and what the program proposed last.
const LIT: &str = "dropLitCell";
const PROPOSAL: &str = "dropProposal";
const GOAL: &str = "dropGoalPath";

/// The two kinds of lists, which call the same things rows and items.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Table,
    Collection,
}

impl Kind {
    pub(super) fn of(list: Id) -> Self {
        if runtime::is_kind_of(list, runtime::class_named("UITableView")) {
            Kind::Table
        } else {
            Kind::Collection
        }
    }

    /// A message of the delegate, in which `Row` stands for what the list calls its things.
    fn message(self, rest: &str) -> String {
        match self {
            Kind::Table => format!("tableView:{rest}"),
            Kind::Collection => format!("collectionView:{}", rest.replace("Row", "Item")),
        }
    }

    pub(super) fn path(self, (section, row): Place) -> Id {
        let class = runtime::class_named("NSIndexPath");
        match self {
            Kind::Table => runtime::send(class, "indexPathForRow:inSection:", &[row, section]),
            Kind::Collection => runtime::send(class, "indexPathForItem:inSection:", &[row, section]),
        }
    }

    pub(super) fn parts(self, path: Id) -> Place {
        let at = |place: usize| runtime::send(path, "indexAtPosition:", &[place]);
        (at(0), at(1))
    }

    /// The frame of what shows at a place, in the list's own points.
    pub(super) fn place_on_screen(self, list: Id, place: Place) -> Rect {
        let path = self.path(place);
        match self {
            Kind::Table => {
                let selector = runtime::sel("rectForRowAtIndexPath:");
                runtime::imp_for(list, selector).map_or(Rect::default(), |function| {
                    let find: extern "C" fn(Id, Sel, Id) -> Rect = unsafe { std::mem::transmute(function) };
                    find(list, selector, path)
                })
            }
            Kind::Collection => match runtime::send(list, "layoutAttributesForItemAtIndexPath:", &[path]) {
                0 => Rect::default(),
                attributes => ask(attributes, "frame"),
            },
        }
    }

    pub(super) fn cell(self, list: Id, place: Place) -> Id {
        let message = match self {
            Kind::Table => "cellForRowAtIndexPath:",
            Kind::Collection => "cellForItemAtIndexPath:",
        };
        runtime::send(list, message, &[self.path(place)])
    }

    /// What shows at a point, if anything does.
    fn at(self, list: Id, point: Point) -> Option<Place> {
        let selector = runtime::sel(match self {
            Kind::Table => "indexPathForRowAtPoint:",
            Kind::Collection => "indexPathForItemAtPoint:",
        });
        let find = runtime::imp_for(list, selector)?;
        let find: extern "C" fn(Id, Sel, Point) -> Id = unsafe { std::mem::transmute(find) };
        let path = find(list, selector, point);
        (path != 0).then(|| self.parts(path))
    }

    pub(super) fn batch(self, list: Id, work: &mut dyn FnMut()) {
        match self {
            Kind::Table => {
                runtime::send(list, "beginUpdates", &[]);
                work();
                runtime::send(list, "endUpdates", &[]);
            }
            Kind::Collection => crate::apple::screens::controls::collections::change_together(list, work),
        }
    }

    pub(super) fn insert(self, list: Id, path: Id) {
        const FADE: usize = 0;
        let paths = collections::array_autoreleased(&[path]);
        match self {
            Kind::Table => runtime::send(list, "insertRowsAtIndexPaths:withRowAnimation:", &[paths, FADE]),
            Kind::Collection => runtime::send(list, "insertItemsAtIndexPaths:", &[paths]),
        };
    }
}

/// Has a list take on the extra rows that came or went.
pub(super) fn show_changes(list: Id) {
    Kind::of(list).batch(list, &mut || {});
}

pub(super) fn register() {
    for class in ["UITableView", "UICollectionView"] {
        methods(
            runtime::class_named(class),
            &[
                ("setDragDelegate:", set_drag_delegate as usize),
                ("setDropDelegate:", set_drop_delegate as usize),
                ("setDragInteractionEnabled:", set_enabled as usize),
                ("hasActiveDrag", gives as usize),
                ("hasActiveDrop", takes as usize),
            ],
        );
    }
    for class in ["UITableViewCell", "UICollectionViewCell"] {
        methods(
            runtime::class_named(class),
            &[("dragStateDidChange:", state_changed as usize)],
        );
    }
    let class = define_class(CARRIER, "NSObject", 8);
    methods(
        class,
        &[
            ("dragInteraction:itemsForBeginningSession:", items_at_finger as usize),
            (
                "dragInteraction:itemsForAddingToSession:withTouchAtPoint:",
                more_items as usize,
            ),
            ("dragInteraction:previewForLiftingItem:session:", preview as usize),
            ("dragInteraction:sessionAllowsMoveOperation:", may_move as usize),
            (
                "dragInteraction:sessionIsRestrictedToDraggingApplication:",
                stays_inside as usize,
            ),
            ("dragInteraction:sessionWillBegin:", drag_begins as usize),
            ("dragInteraction:session:didEndWithOperation:", drag_ended as usize),
            ("dropInteraction:canHandleSession:", can_take as usize),
            ("dropInteraction:sessionDidEnter:", drop_enters as usize),
            ("dropInteraction:sessionDidUpdate:", drop_moves as usize),
            ("dropInteraction:sessionDidExit:", drop_leaves as usize),
            ("dropInteraction:performDrop:", drop as usize),
            ("dropInteraction:sessionDidEnd:", drop_ended as usize),
        ],
    );
}

// ----- Joining in -----

/// The list's interaction of a class, made when it is needed.
fn interaction(list: Id, class: &'static str) -> Id {
    if get_id(list, class) == 0 {
        if get_id(list, OWN_CARRIER) == 0 {
            let carrier = runtime::send(runtime::class_named(CARRIER), "new", &[]);
            property_set(carrier, "list", list as u64);
            property_set_object(list, OWN_CARRIER, carrier);
            counted::release(carrier);
        }
        let made = runtime::send(runtime::class_named(class), "alloc", &[]);
        let made = runtime::send(made, "initWithDelegate:", &[get_id(list, OWN_CARRIER)]);
        property_set_object(list, class, made);
        runtime::send(list, "addInteraction:", &[made]);
        counted::release(made);
    }
    get_id(list, class)
}

extern "C" fn set_drag_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "dragDelegate", delegate as u64);
    if delegate != 0 {
        let enabled = runtime::send(this, "dragInteractionEnabled", &[]) & 0xFF;
        runtime::send(interaction(this, DRAG), "setEnabled:", &[enabled]);
        // A table lets go of what came from itself even without a delegate for it.
        interaction(this, DROP);
    }
}

extern "C" fn set_drop_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "dropDelegate", delegate as u64);
    if delegate != 0 {
        interaction(this, DROP);
    }
}

extern "C" fn set_enabled(this: Id, _: Sel, enabled: bool) {
    property_set(this, "dragInteractionEnabled", enabled.into());
    let known = get_id(this, DRAG);
    if known != 0 {
        runtime::send(known, "setEnabled:", &[enabled.into()]);
    }
}

extern "C" fn gives(this: Id, _: Sel) -> bool {
    get_flag(this, GIVES, false)
}

extern "C" fn takes(this: Id, _: Sel) -> bool {
    get_flag(this, TAKES, false)
}

/// The cell a thing was lifted from is faint while that is on its way.
extern "C" fn state_changed(this: Id, _: Sel, state: isize) {
    const DRAGGING: isize = 2;
    send_struct(this, "setAlpha:", if state == DRAGGING { 0.5 } else { 1.0f64 });
}

fn list_of(carrier: Id) -> Id {
    get_id(carrier, "list")
}

// ----- Giving -----

fn drag_delegate(list: Id) -> Id {
    get_id(list, "dragDelegate")
}

/// Asks the drag delegate something about the session; `usual` when it has no such method.
fn asked(carrier: Id, rest: &str, session: Id, usual: bool) -> bool {
    let list = list_of(carrier);
    let answer = tell(drag_delegate(list), &Kind::of(list).message(rest), &[list, session]);
    answer.map_or(usual, |answer| answer & 0xFF != 0)
}

/// The place of the data source below a point, unless an extra row is there.
fn own_place(list: Id, point: Point) -> Option<Place> {
    let place = Kind::of(list).at(list, point)?;
    extra_rows::standing_at(list, place).ok()
}

/// Remembers with each item which row it is.
fn mark(list: Id, items: Id, path: Id) -> Id {
    let all = if items == 0 {
        Vec::new()
    } else {
        collections::array_items(items)
    };
    for item in all {
        property_set(item, FROM, list as u64);
        property_set_object(item, PATH, path);
    }
    items
}

extern "C" fn items_at_finger(this: Id, _: Sel, _interaction: Id, session: Id) -> Id {
    let list = list_of(this);
    let kind = Kind::of(list);
    let Some(place) = own_place(list, session::place_in(session, list)) else {
        return 0;
    };
    let path = kind.path(place);
    let message = kind.message("itemsForBeginningDragSession:atIndexPath:");
    let items = tell(drag_delegate(list), &message, &[list, session, path]).unwrap_or(0);
    mark(list, items, path)
}

extern "C" fn more_items(this: Id, _: Sel, _interaction: Id, session: Id, point: Point) -> Id {
    let list = list_of(this);
    let kind = Kind::of(list);
    let message = kind.message("itemsForAddingToDragSession:atIndexPath:point:");
    let delegate = drag_delegate(list);
    let (Some(place), true) = (own_place(list, point), runtime::responds(delegate, &message)) else {
        return 0;
    };
    let path = kind.path(place);
    let selector = runtime::sel(&message);
    let items = runtime::imp_to_tell(delegate, selector).map_or(0, |function| {
        let ask: extern "C" fn(Id, Sel, Id, Id, Id, Point) -> Id = unsafe { std::mem::transmute(function) };
        ask(delegate, selector, list, session, path, point)
    });
    mark(list, items, path)
}

/// The cell the item stands for.
fn cell_of(item: Id) -> Id {
    let list = get_id(item, FROM);
    let kind = Kind::of(list);
    kind.cell(list, extra_rows::shown(list, kind.parts(get_id(item, PATH))))
}

extern "C" fn preview(this: Id, _: Sel, _interaction: Id, item: Id, _session: Id) -> Id {
    let list = list_of(this);
    let cell = cell_of(item);
    if cell == 0 {
        return 0;
    }
    let message = Kind::of(list).message("dragPreviewParametersForRowAtIndexPath:");
    let parameters = tell(drag_delegate(list), &message, &[list, get_id(item, PATH)]).unwrap_or(0);
    let made = runtime::send(runtime::class_named("UITargetedDragPreview"), "alloc", &[]);
    counted::autorelease(match parameters {
        0 => runtime::send(made, "initWithView:", &[cell]),
        parameters => runtime::send(made, "initWithView:parameters:", &[cell, parameters]),
    })
}

extern "C" fn may_move(this: Id, _: Sel, _interaction: Id, session: Id) -> bool {
    asked(this, "dragSessionAllowsMoveOperation:", session, true)
}

extern "C" fn stays_inside(this: Id, _: Sel, _interaction: Id, session: Id) -> bool {
    asked(this, "dragSessionIsRestrictedToDraggingApplication:", session, false)
}

/// Tells the cells the items come from how far the drag is: resting, lifted or on its way.
fn tell_cells(session: Id, state: usize) {
    for cell in session::items(session)
        .into_iter()
        .map(cell_of)
        .filter(|&cell| cell != 0)
    {
        runtime::send(cell, "dragStateDidChange:", &[state]);
    }
}

extern "C" fn drag_begins(this: Id, _: Sel, _interaction: Id, session: Id) {
    const DRAGGING: usize = 2;
    let list = list_of(this);
    property_set(list, GIVES, 1);
    tell_cells(session, DRAGGING);
    asked(this, "dragSessionWillBegin:", session, false);
}

extern "C" fn drag_ended(this: Id, _: Sel, _interaction: Id, session: Id, _operation: usize) {
    let list = list_of(this);
    let began = get_flag(list, GIVES, false);
    property_set(list, GIVES, 0);
    for cell in collections::array_items(runtime::send(list, "visibleCells", &[])) {
        runtime::send(cell, "dragStateDidChange:", &[0]);
    }
    if began {
        asked(this, "dragSessionDidEnd:", session, false);
    }
}

// ----- Taking -----

fn drop_delegate(list: Id) -> Id {
    get_id(list, "dropDelegate")
}

/// The one row of this table a session carries, if the data source can move rows and nobody else takes drops.
fn own_row(list: Id, session: Id) -> Option<Id> {
    let source = get_id(list, "dataSource");
    let message = "tableView:moveRowAtIndexPath:toIndexPath:";
    let can = Kind::of(list) == Kind::Table && source != 0 && runtime::responds(source, message);
    match session::items(session)[..] {
        [item] if can && get_id(item, FROM) == list => Some(get_id(item, PATH)),
        _ => None,
    }
}

extern "C" fn can_take(this: Id, _: Sel, _interaction: Id, session: Id) -> bool {
    let list = list_of(this);
    let delegate = drop_delegate(list);
    if delegate == 0 {
        return own_row(list, session).is_some();
    }
    let message = Kind::of(list).message("canHandleDropSession:");
    tell(delegate, &message, &[list, session]).is_none_or(|answer| answer & 0xFF != 0)
}

fn tell_drop(list: Id, rest: &str, session: Id) {
    tell(drop_delegate(list), &Kind::of(list).message(rest), &[list, session]);
}

extern "C" fn drop_enters(this: Id, _: Sel, _interaction: Id, session: Id) {
    let list = list_of(this);
    property_set(list, TAKES, 1);
    tell_drop(list, "dropSessionDidEnter:", session);
}

extern "C" fn drop_leaves(this: Id, _: Sel, _interaction: Id, session: Id) {
    let list = list_of(this);
    property_set(list, TAKES, 0);
    light(list, 0);
    if close_gap(list) {
        show_changes(list);
    }
    tell_drop(list, "dropSessionDidExit:", session);
}

extern "C" fn drop_ended(this: Id, _: Sel, _interaction: Id, session: Id) {
    let list = list_of(this);
    property_set(list, TAKES, 0);
    light(list, 0);
    tell_drop(list, "dropSessionDidEnd:", session);
}

// ----- The place below the finger -----

fn gap(list: Id) -> usize {
    property_get(list, GAP).unwrap_or(0) as usize
}

/// Takes the gap out; whether there was one. The list still has to be told.
fn close_gap(list: Id) -> bool {
    let number = gap(list);
    property_set(list, GAP, 0);
    number != 0 && extra_rows::remove(list, number).is_some()
}

/// Opens the gap before a row of the data source, instead of where it was.
fn open_gap(list: Id, place: Place, height: f64) {
    let old = extra_rows::place_of(list, gap(list));
    if old.is_some_and(|old| extra_rows::standing_at(list, old).is_err_and(|row| row.before == place)) {
        return;
    }
    close_gap(list);
    property_set(list, GAP, extra_rows::add(list, place, Look::Gap, height) as u64);
    show_changes(list);
}

/// Highlights the cell a thing would go into, and no other.
fn light(list: Id, cell: Id) {
    let old = get_id(list, LIT);
    if old == cell {
        return;
    }
    for (cell, lit) in [(old, 0), (cell, 1)] {
        if cell != 0 {
            runtime::send(cell, "setHighlighted:", &[lit]);
        }
    }
    property_set_object(list, LIT, cell);
}

/// Scrolls a little while the finger is near the upper or lower edge.
fn scroll_near_edge(list: Id, point: Point) {
    const EDGE: f64 = 40.0;
    const STEP: f64 = 8.0;
    let bounds: Rect = ask(list, "bounds");
    let mut offset = bounds.origin;
    if point.y - bounds.origin.y < EDGE {
        offset.y -= STEP;
    } else if bounds.origin.y + bounds.size.height - point.y < EDGE {
        offset.y += STEP;
    }
    let offset = clamp_content_offset(list, offset);
    if offset != bounds.origin {
        send_struct(list, "setContentOffset:", offset);
    }
}

/// Before which row a thing would land that is held over a row: behind the row once the gap is before it already.
fn beside(list: Id, over: Place) -> Place {
    let place = extra_rows::place_of(list, gap(list));
    let gap = place.and_then(|place| extra_rows::standing_at(list, place).err());
    match gap {
        Some(gap) if gap.before.0 == over.0 && gap.before.1 <= over.1 => (over.0, over.1 + 1),
        _ => over,
    }
}

/// The row of the data source below the finger, or where the gap is that is open there.
fn goal_below(list: Id, point: Point) -> Option<Place> {
    let place = Kind::of(list).at(list, point)?;
    Some(match extra_rows::standing_at(list, place) {
        Ok(over) => beside(list, over),
        Err(row) => row.before,
    })
}

/// How a proposal wants the thing to land: before the row, into it, or without showing anything.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    Nowhere,
    Before,
    Into,
}

fn way_of(list: Id, proposal: Id, point: Point) -> Way {
    let kind = Kind::of(list);
    match property_get(proposal, "intent").unwrap_or(0) {
        1 => Way::Before,
        2 => Way::Into,
        // `UITableViewDropIntentAutomatic`: into the row in its middle, beside it near its edges.
        3 => {
            let Some(place) = kind.at(list, point) else {
                return Way::Before;
            };
            let row = kind.place_on_screen(list, place);
            let down = (point.y - row.origin.y) / row.size.height.max(1.0);
            let is_gap = extra_rows::standing_at(list, place).is_err();
            if !is_gap && (0.25..0.75).contains(&down) {
                Way::Into
            } else {
                Way::Before
            }
        }
        _ => Way::Nowhere,
    }
}

fn new_proposal(kind: Kind, operation: Operation, intent: usize) -> Id {
    let class = match kind {
        Kind::Table => "UITableViewDropProposal",
        Kind::Collection => "UICollectionViewDropProposal",
    };
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    let message = "initWithDropOperation:intent:";
    counted::autorelease(runtime::send(made, message, &[operation as usize, intent]))
}

/// What the program wants to happen below the finger; a table's own row is moved, anything else copied.
fn proposal(list: Id, session: Id, goal: Option<Place>) -> Id {
    let kind = Kind::of(list);
    let delegate = drop_delegate(list);
    if delegate == 0 {
        return new_proposal(kind, Operation::Move, 1);
    }
    let path = goal.map_or(0, |goal| kind.path(goal));
    let message = kind.message("dropSessionDidUpdate:withDestinationIndexPath:");
    tell(delegate, &message, &[list, session, path]).unwrap_or_else(|| new_proposal(kind, Operation::Copy, 0))
}

extern "C" fn drop_moves(this: Id, _: Sel, _interaction: Id, session: Id) -> Id {
    let list = list_of(this);
    let kind = Kind::of(list);
    let point = session::place_in(session, list);
    scroll_near_edge(list, point);
    let point = session::place_in(session, list);
    let goal = goal_below(list, point);
    let proposal = proposal(list, session, goal);
    if proposal == 0 {
        return 0;
    }
    let operation = Operation::of(runtime::send(proposal, "operation", &[]));
    let way = if operation.is_done() {
        way_of(list, proposal, point)
    } else {
        Way::Nowhere
    };
    let into = match way {
        Way::Into => own_place(list, point),
        _ => None,
    };
    light(
        list,
        into.map_or(0, |place| kind.cell(list, extra_rows::shown(list, place))),
    );
    let goal = match (way, goal) {
        (Way::Before, Some(place)) => {
            open_gap(list, place, height_for(list, session));
            goal
        }
        (Way::Before, None) => goal,
        _ => {
            if close_gap(list) {
                show_changes(list);
            }
            into.or(goal)
        }
    };
    property_set_object(list, GOAL, goal.map_or(0, |goal| kind.path(goal)));
    property_set_object(list, PROPOSAL, proposal);
    proposal
}

/// A table's gap is as high as the row that is dragged, or as its usual rows.
fn height_for(list: Id, session: Id) -> f64 {
    let first = session::items(session).first().copied().unwrap_or(0);
    if first == 0 || get_id(first, FROM) != list {
        return 0.0;
    }
    let kind = Kind::of(list);
    let shown = extra_rows::shown(list, kind.parts(get_id(first, PATH)));
    kind.place_on_screen(list, shown).size.height
}

// ----- Dropping -----

extern "C" fn drop(this: Id, _: Sel, _interaction: Id, session: Id) {
    let list = list_of(this);
    let kind = Kind::of(list);
    let path = get_id(list, GOAL);
    let place = (path != 0).then(|| kind.parts(path));
    light(list, 0);
    let coordinator = landing::coordinator(list, session, place, get_id(list, PROPOSAL));
    // The change the program makes now closes the gap; only if it makes none, that takes a change of its own.
    close_gap(list);
    match (own_row(list, session), place) {
        (Some(from), Some(to)) if drop_delegate(list) == 0 => move_row(list, coordinator, kind.parts(from), to),
        _ => {
            let message = kind.message("performDropWithCoordinator:");
            tell(drop_delegate(list), &message, &[list, coordinator]);
        }
    }
    if extra_rows::is_due(list) {
        show_changes(list);
    }
}

/// Moves a row of a table whose data source can do it.
fn move_row(list: Id, coordinator: Id, from: Place, mut to: Place) {
    if from.0 == to.0 && from.1 < to.1 {
        to.1 -= 1;
    }
    let kind = Kind::of(list);
    let [from, to] = [from, to].map(|place| kind.path(place));
    let message = "tableView:moveRowAtIndexPath:toIndexPath:";
    tell(get_id(list, "dataSource"), message, &[list, from, to]);
    runtime::send(list, "moveRowAtIndexPath:toIndexPath:", &[from, to]);
    runtime::send(coordinator, "dropItem:toRowAtIndexPath:", &[0, to]);
}

/// The cell of an extra row.
pub(in crate::apple::screens) fn extra_cell(list: Id, row: Row, size: Rect) -> Id {
    match row.look {
        Look::Gap => {
            let class = match Kind::of(list) {
                Kind::Table => "UITableViewCell",
                Kind::Collection => "UICollectionViewCell",
            };
            let cell = counted::autorelease(new_view_named(class, size));
            set_frame(cell, size);
            runtime::send(cell, "setUserInteractionEnabled:", &[0]);
            cell
        }
        Look::Cell { identifier, .. } => {
            let path = Kind::of(list).path(row.before);
            let message = match Kind::of(list) {
                Kind::Table => "dequeueReusableCellWithIdentifier:forIndexPath:",
                Kind::Collection => "dequeueReusableCellWithReuseIdentifier:forIndexPath:",
            };
            let cell = runtime::send(list, message, &[identifier, path]);
            landing::fill(row.look, cell);
            cell
        }
    }
}
