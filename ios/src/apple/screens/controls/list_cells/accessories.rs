//! `UICellAccessory` and its kinds: an arrow, a checkmark, a button or a view of the program beside a row.
//!
//! Used by `super::{register, cell, views}`. Uses `shared`, `apple_objects::runtime` and `apple_system::mach`.
//!
//! Main parts, in order: `Kind`, the tables, `register`, making, what a kind stands for, and positions.

use crate::apple::core_data::collections;
use crate::apple::screens::controls::helpers::{get_flag, get_id};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{leak, Registry};

const BASE: &str = "UICellAccessory";
/// `UICellAccessoryStandardDimension`
pub(super) const STANDARD_WIDTH: f64 = -f64::MAX;
/// `UICellAccessoryDisplayedState`: always, only while the list is edited, only while it is not.
const ALWAYS: isize = 0;
const WHEN_EDITING: isize = 1;

/// The kinds, in the order they stand from the leading side to the trailing one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Delete,
    Insert,
    Multiselect,
    Custom,
    Label,
    PopUp,
    Detail,
    Checkmark,
    Outline,
    Disclosure,
    Reorder,
}

const KINDS: [(Kind, &str); 11] = [
    (Kind::Delete, "UICellAccessoryDelete"),
    (Kind::Insert, "UICellAccessoryInsert"),
    (Kind::Multiselect, "UICellAccessoryMultiselect"),
    (Kind::Custom, "UICellAccessoryCustomView"),
    (Kind::Label, "UICellAccessoryLabel"),
    (Kind::PopUp, "UICellAccessoryPopUpMenu"),
    (Kind::Detail, "UICellAccessoryDetail"),
    (Kind::Checkmark, "UICellAccessoryCheckmark"),
    (Kind::Outline, "UICellAccessoryOutlineDisclosure"),
    (Kind::Disclosure, "UICellAccessoryDisclosureIndicator"),
    (Kind::Reorder, "UICellAccessoryReorder"),
];

const fn accessory(name: &'static str, properties: &'static [(&'static str, PropertyKind)]) -> Described {
    Described {
        name,
        parent: BASE,
        properties,
        ..BARE
    }
}

type PropertyKind = crate::apple::shared::described::Kind;
const ACTION: (&str, PropertyKind) = ("actionHandler", Copied);
const BACKGROUND: (&str, PropertyKind) = ("backgroundColor", Strong);
const STANDARD_ROOM: (&str, PropertyKind) = ("reservedLayoutWidth", Real(STANDARD_WIDTH));

const CLASSES: &[Described] = &[
    Described {
        name: BASE,
        properties: &[
            ("displayedState", Whole(ALWAYS)),
            ("hidden", Flag(false)),
            ("reservedLayoutWidth", Real(0.0)),
            ("tintColor", Strong),
        ],
        ..BARE
    },
    accessory(
        KINDS[0].1,
        &[
            BACKGROUND,
            ACTION,
            STANDARD_ROOM,
            ("displayedState", Whole(WHEN_EDITING)),
        ],
    ),
    accessory(
        KINDS[1].1,
        &[
            BACKGROUND,
            ACTION,
            STANDARD_ROOM,
            ("displayedState", Whole(WHEN_EDITING)),
        ],
    ),
    accessory(
        KINDS[2].1,
        &[BACKGROUND, STANDARD_ROOM, ("displayedState", Whole(WHEN_EDITING))],
    ),
    accessory(
        KINDS[3].1,
        &[
            ("customView", Strong),
            ("placement", Whole(0)),
            ("maintainsFixedSize", Flag(false)),
            ("position", Copied),
            STANDARD_ROOM,
        ],
    ),
    accessory(
        KINDS[4].1,
        &[
            ("text", Copied),
            ("font", Strong),
            ("adjustsFontForContentSizeCategory", Flag(true)),
        ],
    ),
    accessory(
        KINDS[5].1,
        &[("menu", Copied), ("selectedElementDidChangeHandler", Copied)],
    ),
    accessory(KINDS[6].1, &[ACTION, STANDARD_ROOM]),
    accessory(KINDS[7].1, &[STANDARD_ROOM]),
    accessory(KINDS[8].1, &[ACTION, ("style", Whole(0))]),
    accessory(KINDS[9].1, &[]),
    accessory(
        KINDS[10].1,
        &[
            ("showsVerticalSeparator", Flag(true)),
            STANDARD_ROOM,
            ("displayedState", Whole(WHEN_EDITING)),
        ],
    ),
];

pub(super) fn register(registry: &mut Registry) {
    describe(CLASSES);
    methods(
        runtime::class_named(BASE),
        &[("isEqual:", is_equal as usize), ("hash", hash as usize)],
    );
    methods(
        runtime::class_named("UICellAccessoryCustomView"),
        &[("initWithCustomView:placement:", init_with_view as usize)],
    );
    methods(
        runtime::class_named("UICellAccessoryLabel"),
        &[("initWithText:", init_with_text as usize)],
    );
    methods(
        runtime::class_named("UICellAccessoryPopUpMenu"),
        &[("initWithMenu:", init_with_menu as usize)],
    );
    registry.data("UICellAccessoryStandardDimension", leak(STANDARD_WIDTH));
    registry.function(
        "UICellAccessoryPositionBeforeAccessoryOfClass",
        position_before as usize,
    );
    registry.function("UICellAccessoryPositionAfterAccessoryOfClass", position_after as usize);
}

// ----- Making -----

extern "C" fn init_with_view(this: Id, _: Sel, view: Id, placement: isize) -> Id {
    property_set_object(this, "customView", view);
    property_set(this, "placement", placement as u64);
    this
}

extern "C" fn init_with_text(this: Id, _: Sel, text: Id) -> Id {
    let copy = runtime::send(text, "copy", &[]);
    property_set_object(this, "text", copy);
    counted::release(copy);
    this
}

extern "C" fn init_with_menu(this: Id, _: Sel, menu: Id) -> Id {
    let copy = runtime::send(menu, "copy", &[]);
    property_set_object(this, "menu", copy);
    counted::release(copy);
    this
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other || other == 0 {
        return this == other;
    }
    let [one, two] = {
        let runtime = runtime::lock();
        [this, other].map(|object| runtime.class_of(object))
    };
    let lists = CLASSES.iter();
    let lists = lists.filter(|described| runtime::is_kind_of(this, runtime::class_named(described.name)));
    let names = lists.flat_map(|described| described.properties).map(|(name, _)| *name);
    let mut names = names.filter(|name| !name.ends_with("Handler") && *name != "position");
    one == two
        && names.all(|name| {
            let [one, two] = [this, other].map(|object| property_get(object, name).unwrap_or(0) as usize);
            // A text or menu may be another object with the same content.
            one == two
                || matches!(name, "text" | "menu" | "tintColor" | "font" | "backgroundColor")
                    && one != 0
                    && two != 0
                    && runtime::send(one, "isEqual:", &[two]) as u8 != 0
        })
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    runtime::lock().class_of(this)
}

// ----- What a kind stands for -----

impl Kind {
    pub(super) fn of(accessory: Id) -> Option<Self> {
        let known = KINDS.iter();
        let mut known = known.filter(|(_, class)| runtime::is_kind_of(accessory, runtime::class_named(class)));
        known.next().map(|(kind, _)| *kind)
    }

    pub(super) fn is_leading(self, accessory: Id) -> bool {
        match self {
            Kind::Delete | Kind::Insert | Kind::Multiselect => true,
            Kind::Custom => property_get(accessory, "placement").unwrap_or(0) == 0,
            _ => false,
        }
    }
}

/// Whether an accessory shows now.
pub(super) fn shows(accessory: Id, is_editing: bool) -> bool {
    let state = runtime::send(accessory, "displayedState", &[]) as isize;
    let fits = match state {
        ALWAYS => true,
        WHEN_EDITING => is_editing,
        _ => !is_editing,
    };
    fits && !get_flag(accessory, "hidden", false)
}

/// The accessories of one side that show now, from the leading side to the trailing one.
pub(super) fn of_side(all: &[Id], is_leading: bool, is_editing: bool) -> Vec<(Kind, Id)> {
    let known = all
        .iter()
        .filter_map(|&accessory| Some((Kind::of(accessory)?, accessory)));
    let mut side: Vec<(Kind, Id)> = known
        .filter(|&(kind, accessory)| kind.is_leading(accessory) == is_leading && shows(accessory, is_editing))
        .collect();
    side.sort_by_key(|(kind, _)| *kind as usize);
    let (custom, mut placed): (Vec<_>, Vec<_>) = side.into_iter().partition(|(kind, _)| *kind == Kind::Custom);
    let mut without_wish = 0;
    for (kind, accessory) in custom {
        let others: Vec<Id> = placed.iter().map(|(_, other)| *other).collect();
        // Without a wish they stand next to the row's contents, in the order the program gave.
        let usual = if is_leading { others.len() } else { without_wish };
        let place = match get_id(accessory, "position") {
            0 => {
                without_wish += 1;
                usual
            }
            block => place_from(block, &others).min(others.len()),
        };
        placed.insert(place, (kind, accessory));
    }
    placed
}

// ----- Positions -----

/// Where a program's block wants an accessory among the others.
fn place_from(block: usize, others: &[Id]) -> usize {
    // SAFETY: a `NSUInteger (^)(NSArray *)`.
    let invoke: extern "C" fn(usize, Id) -> usize =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    invoke(block, collections::array_autoreleased(others))
}

#[repr(C)]
struct Position {
    header: BlockHeader,
    class: Id,
    /// 1 to stand behind the other one.
    after: usize,
}

fn position(class: Id, after: usize) -> usize {
    /// A block that is never freed; there is one for each class a program names.
    const GLOBAL_BLOCK_FLAG: i32 = 1 << 28;
    leak(Position {
        header: BlockHeader {
            isa: crate::apple_system::mach::global_block_class(),
            flags: GLOBAL_BLOCK_FLAG,
            reserved: 0,
            invoke: place_beside as usize,
            descriptor: std::ptr::null(),
        },
        class,
        after,
    }) as usize
}

extern "C" fn position_before(class: Id) -> usize {
    position(class, 0)
}

extern "C" fn position_after(class: Id) -> usize {
    position(class, 1)
}

extern "C" fn place_beside(block: *const Position, others: Id) -> usize {
    let (class, after) = unsafe { ((*block).class, (*block).after) };
    let others = collections::array_items(others);
    let found = others.iter().position(|&other| runtime::is_kind_of(other, class));
    match found {
        Some(place) => place + after,
        // Without the other one: before nothing is the end, after nothing the beginning.
        None if after == 0 => others.len(),
        None => 0,
    }
}
