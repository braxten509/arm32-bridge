//! Dropping on a list: its coordinator, the items in it, placeholders, and where the picture lands.
//!
//! Used by `super::{register, lists, carrying}`. Uses `super::{extra_rows, session}`, `controls::{helpers, menus}`,
//! `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, the coordinator, `Landing`, dropping an item somewhere,
//! placeholders, and what a program does with one later.

use std::sync::Mutex;

use super::extra_rows::{self, Look, Place};
use super::lists::{self, Kind};
use super::{call_with, session};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::helpers::{get_float, get_id};
use crate::apple::screens::controls::menus::{place_in_window, Animator, ANIMATOR};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Pair, Real, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const COORDINATOR: &str = "_UIListDropCoordinator";
const ITEM: &str = "_UIListDropItem";
const CONTEXT: &str = "_UIListPlaceholderContext";
const NUMBER: &str = "extraRowNumber";

const CLASSES: &[Described] = &[
    Described {
        name: COORDINATOR,
        properties: &[
            ("list", Weak),
            ("items", Strong),
            ("destinationIndexPath", Strong),
            ("proposal", Strong),
            ("session", Strong),
        ],
        ..BARE
    },
    Described {
        name: ITEM,
        properties: &[
            ("dragItem", Strong),
            ("sourceIndexPath", Strong),
            ("previewSize", Pair("previewSize.height")),
        ],
        ..BARE
    },
    Described {
        name: CONTEXT,
        parent: ANIMATOR,
        properties: &[("dragItem", Strong), ("list", Weak), (NUMBER, Whole(0))],
        ..BARE
    },
    Described {
        name: "UICollectionViewPlaceholder",
        properties: &[
            ("insertionIndexPath", Strong),
            ("reuseIdentifier", Copied),
            ("cellUpdateHandler", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UICollectionViewDropPlaceholder",
        parent: "UICollectionViewPlaceholder",
        properties: &[("previewParametersProvider", Copied)],
        ..BARE
    },
    Described {
        name: "UITableViewPlaceholder",
        properties: &[
            ("insertionIndexPath", Strong),
            ("reuseIdentifier", Copied),
            ("rowHeight", Real(-1.0)),
            ("cellUpdateHandler", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UITableViewDropPlaceholder",
        parent: "UITableViewPlaceholder",
        properties: &[("previewParametersProvider", Copied)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named(COORDINATOR),
        &[
            ("dropItem:toItemAtIndexPath:", to_row as usize),
            ("dropItem:toRowAtIndexPath:", to_row as usize),
            ("dropItem:intoItemAtIndexPath:rect:", into_row as usize),
            ("dropItem:intoRowAtIndexPath:rect:", into_row as usize),
            ("dropItem:toTarget:", to_target as usize),
            ("dropItem:toPlaceholder:", to_placeholder as usize),
        ],
    );
    methods(
        runtime::class_named("UICollectionViewPlaceholder"),
        &[("initWithInsertionIndexPath:reuseIdentifier:", placeholder as usize)],
    );
    methods(
        runtime::class_named("UITableViewPlaceholder"),
        &[(
            "initWithInsertionIndexPath:reuseIdentifier:rowHeight:",
            placeholder_with_height as usize,
        )],
    );
    methods(
        runtime::class_named(CONTEXT),
        &[
            ("commitInsertionWithDataSourceUpdates:", commit as usize),
            ("deletePlaceholder", delete as usize),
            ("setNeedsCellUpdate", fill_again as usize),
        ],
    );
}

// ----- The coordinator -----

/// An object of one of the classes above with these properties, autoreleased.
fn made(class: &str, properties: &[(&'static str, Id)]) -> Id {
    let object = runtime::send(runtime::class_named(class), "new", &[]);
    for &(name, value) in properties {
        property_set_object(object, name, value);
    }
    counted::autorelease(object)
}

/// What a list's delegate gets when a session is dropped at a place of its data source, or at none.
pub(super) fn coordinator(list: Id, session: Id, place: Option<Place>, proposal: Id) -> Id {
    let kind = Kind::of(list);
    let items = session::items(session).into_iter().map(|item| {
        let source = if get_id(item, lists::FROM) == list {
            get_id(item, lists::PATH)
        } else {
            0
        };
        let made = made(ITEM, &[("dragItem", item), ("sourceIndexPath", source)]);
        if source != 0 {
            let size = kind
                .place_on_screen(list, extra_rows::shown(list, kind.parts(source)))
                .size;
            property_set(made, "previewSize", size.width.to_bits());
            property_set(made, "previewSize.height", size.height.to_bits());
        }
        made
    });
    let items = collections::array_autoreleased(&items.collect::<Vec<_>>());
    let path = place.map_or(0, |place| kind.path(place));
    let coordinator = made(
        COORDINATOR,
        &[
            ("items", items),
            ("destinationIndexPath", path),
            ("proposal", proposal),
            ("session", session),
        ],
    );
    property_set(coordinator, "list", list as u64);
    coordinator
}

// ----- Where the picture lands -----

#[derive(Clone, Copy, PartialEq, Debug)]
enum Goal {
    /// A row of the data source, whole.
    Row(Place),
    /// A part of a row, into which the picture shrinks.
    Into(Place, Rect),
    Extra(usize),
    /// The middle in a view.
    Target(Id, Point),
}

/// What a program chose for the picture while it took a drop: the list, the goal and the animators (held).
#[derive(Default)]
struct Landing {
    list: Id,
    goal: Option<Goal>,
    animators: Vec<Id>,
}

static LANDING: Mutex<Landing> = Mutex::new(Landing {
    list: 0,
    goal: None,
    animators: Vec::new(),
});

/// Where a dropped picture goes in the window, how large it is there, and the animators to run beside it.
pub(super) struct Landed {
    pub(super) place: Option<Rect>,
    pub(super) animators: Vec<Animator>,
}

pub(super) fn take() -> Landed {
    let landing = std::mem::take(&mut *LANDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    let place = landing.goal.and_then(|goal| goal_in_window(landing.list, goal));
    Landed {
        place,
        animators: landing.animators.into_iter().map(Animator).collect(),
    }
}

fn goal_in_window(list: Id, goal: Goal) -> Option<Rect> {
    let kind = Kind::of(list);
    runtime::send(list, "layoutIfNeeded", &[]);
    let (view, place) = match goal {
        Goal::Row(place) => (list, kind.place_on_screen(list, extra_rows::shown(list, place))),
        Goal::Extra(number) => (list, kind.place_on_screen(list, extra_rows::place_of(list, number)?)),
        Goal::Into(place, part) => {
            let mut row = kind.place_on_screen(list, extra_rows::shown(list, place));
            row.origin.x += part.origin.x;
            row.origin.y += part.origin.y;
            row.size = part.size;
            (list, row)
        }
        Goal::Target(view, middle) => (view, Rect::new(middle.x, middle.y, 0.0, 0.0)),
    };
    let (_, whole) = place_in_window(view)?;
    let bounds: Rect = ask(view, "bounds");
    Some(Rect {
        origin: Point {
            x: whole.origin.x + place.origin.x - bounds.origin.x,
            y: whole.origin.y + place.origin.y - bounds.origin.y,
        },
        size: place.size,
    })
}

// ----- Dropping an item somewhere -----

/// Remembers a goal for the first item, as all share one picture, and gives the animator that runs beside it.
fn land(this: Id, goal: Goal, animator: Id) -> Id {
    let mut landing = LANDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    landing.list = get_id(this, "list");
    landing.goal.get_or_insert(goal);
    landing.animators.push(counted::retain(animator));
    animator
}

fn new_animator() -> Id {
    counted::autorelease(Animator::new(0).0)
}

fn place_told(this: Id, path: Id) -> Place {
    Kind::of(get_id(this, "list")).parts(path)
}

extern "C" fn to_row(this: Id, _: Sel, _item: Id, path: Id) -> Id {
    land(this, Goal::Row(place_told(this, path)), new_animator())
}

extern "C" fn into_row(this: Id, _: Sel, _item: Id, path: Id, part: Rect) -> Id {
    land(this, Goal::Into(place_told(this, path), part), new_animator())
}

extern "C" fn to_target(this: Id, _: Sel, _item: Id, target: Id) -> Id {
    let goal = Goal::Target(get_id(target, "container"), ask(target, "center"));
    land(this, goal, new_animator())
}

// ----- Placeholders -----

extern "C" fn placeholder(this: Id, _: Sel, path: Id, identifier: Id) -> Id {
    property_set_object(this, "insertionIndexPath", path);
    let copy = runtime::send(identifier, "copy", &[]);
    property_set_object(this, "reuseIdentifier", copy);
    counted::release(copy);
    this
}

extern "C" fn placeholder_with_height(this: Id, selector: Sel, path: Id, identifier: Id, height: f64) -> Id {
    property_set(this, "rowHeight", height.to_bits());
    placeholder(this, selector, path, identifier)
}

extern "C" fn to_placeholder(this: Id, _: Sel, item: Id, placeholder: Id) -> Id {
    let list = get_id(this, "list");
    let path = get_id(placeholder, "insertionIndexPath");
    let look = Look::Cell {
        identifier: get_id(placeholder, "reuseIdentifier"),
        fill: get_id(placeholder, "cellUpdateHandler"),
    };
    let height = get_float(placeholder, "rowHeight", -1.0).max(0.0);
    let number = extra_rows::add(list, Kind::of(list).parts(path), look, height);
    lists::show_changes(list);
    let context = made(CONTEXT, &[("dragItem", item)]);
    property_set(context, "list", list as u64);
    property_set(context, NUMBER, number as u64);
    land(this, Goal::Extra(number), context)
}

// ----- What a program does with one later -----

fn row_of(context: Id) -> (Id, usize) {
    let number = property_get(context, NUMBER).unwrap_or(0) as usize;
    (get_id(context, "list"), number)
}

/// The data has come: the placeholder makes room for a row of the data source at its place.
extern "C" fn commit(this: Id, _: Sel, update: usize) -> bool {
    let (list, number) = row_of(this);
    let Some(row) = extra_rows::remove(list, number) else {
        return false;
    };
    let kind = Kind::of(list);
    let path = kind.path(row.before);
    kind.batch(list, &mut || {
        if update != 0 {
            call_with(update, path);
        }
        kind.insert(list, path);
    });
    true
}

extern "C" fn delete(this: Id, _: Sel) -> bool {
    let (list, number) = row_of(this);
    let known = extra_rows::remove(list, number).is_some();
    if known {
        lists::show_changes(list);
    }
    known
}

extern "C" fn fill_again(this: Id, _: Sel) {
    let (list, number) = row_of(this);
    let Some(place) = extra_rows::place_of(list, number) else {
        return;
    };
    let cell = Kind::of(list).cell(list, place);
    if let Some(row) = extra_rows::standing_at(list, place).err().filter(|_| cell != 0) {
        fill(row.look, cell);
    }
}

/// Has the program fill the cell of a placeholder.
pub(super) fn fill(look: Look, cell: Id) {
    if let Look::Cell { fill, .. } = look {
        if fill != 0 && cell != 0 {
            call_with(fill, cell);
        }
    }
}

/// The size a picture has when it is dropped into a part of a row: as much of itself as fits.
pub(super) fn fitted(picture: Size, room: Size) -> f64 {
    if room.width <= 0.0 || picture.width <= 0.0 || picture.height <= 0.0 {
        return 1.0;
    }
    (room.width / picture.width).min(room.height / picture.height).min(1.0)
}
