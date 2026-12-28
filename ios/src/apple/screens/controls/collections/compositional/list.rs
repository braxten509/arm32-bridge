//! `UICollectionLayoutListConfiguration`: a section or a whole layout that looks like a table.
//!
//! Used by `super::{register, sections}`. Uses `super::list_parts`, `controls::helpers`, `shared::described` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, the look of separators, and making a section and a layout.

use super::super::{FOOTER, HEADER};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::controls::helpers::{get_id, insets_property, side_room, Insets};
use crate::apple::screens::tables::usual_row_height;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// Under which name a section keeps the list settings it was made from.
pub(super) const SETTINGS: &str = "listConfiguration";
// `UICollectionLayoutListAppearance`
pub(super) const PLAIN: usize = 0;
pub(super) const GROUPED: usize = 1;
pub(super) const INSET_GROUPED: usize = 2;
pub(super) const SIDEBAR: usize = 3;
/// `UICollectionLayoutListHeaderModeSupplementary`, and the same for footers.
const BESIDE: usize = 1;
/// How high a row is until its cell has said so.
/// The same for a head or a foot.
const EDGE: f64 = 53.0 / 3.0;
/// Between the sections of a sidebar.
const SIDEBAR_GAP: f64 = 10.0;
/// How far above cells and separators heads and feet lie.
const ABOVE_ROWS: isize = 200;
/// `UICollectionLayoutListHeaderTopPadding` nobody set.
const AUTOMATIC: f64 = f64::MAX;

const TABLES: &[Described] = &[
    Described {
        name: "UIListSeparatorConfiguration",
        properties: &[
            ("listAppearance", Whole(0)),
            ("topSeparatorVisibility", Whole(0)),
            ("bottomSeparatorVisibility", Whole(0)),
            ("topSeparatorInsets", Whole(0)),
            ("bottomSeparatorInsets", Whole(0)),
            ("color", Strong),
            ("multipleSelectionColor", Strong),
            ("visualEffect", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UICollectionLayoutListConfiguration",
        properties: &[
            ("appearance", Whole(0)),
            ("showsSeparators", Flag(true)),
            ("separatorConfiguration", Copied),
            ("itemSeparatorHandler", Copied),
            ("backgroundColor", Strong),
            ("leadingSwipeActionsConfigurationProvider", Copied),
            ("trailingSwipeActionsConfigurationProvider", Copied),
            ("headerMode", Whole(0)),
            ("footerMode", Whole(0)),
            ("headerTopPadding", Real(AUTOMATIC)),
            ("contentHuggingElements", Whole(0)),
        ],
        ..BARE
    },
];

pub(super) fn register(registry: &mut Registry) {
    describe(TABLES);
    methods(
        runtime::class_named("UIListSeparatorConfiguration"),
        &[
            ("initWithListAppearance:", separators_for as usize),
            ("topSeparatorInsets", top_insets as usize),
            ("setTopSeparatorInsets:", set_top_insets as usize),
            ("bottomSeparatorInsets", bottom_insets as usize),
            ("setBottomSeparatorInsets:", set_bottom_insets as usize),
            ("color", color as usize),
            ("multipleSelectionColor", multiple_selection_color as usize),
        ],
    );
    methods(
        runtime::class_named("UICollectionLayoutListConfiguration"),
        &[
            ("initWithAppearance:", with_appearance as usize),
            ("separatorConfiguration", separators as usize),
        ],
    );
    class_methods(
        runtime::class_named("NSCollectionLayoutSection"),
        &[("sectionWithListConfiguration:layoutEnvironment:", section_for as usize)],
    );
    class_methods(
        runtime::class_named("UICollectionViewCompositionalLayout"),
        &[("layoutWithListConfiguration:", layout_for as usize)],
    );
    super::list_parts::register();
    registry.data("UIListSeparatorAutomaticInsets", leak(automatic_insets()));
}

// ----- The look of separators -----

insets_property!(top_insets, set_top_insets, "topSeparatorInsets");
insets_property!(bottom_insets, set_bottom_insets, "bottomSeparatorInsets");

/// `UIListSeparatorAutomaticInsets`: wherever the list would put a separator by itself.
pub(super) fn automatic_insets() -> Insets {
    Insets {
        top: f64::MAX,
        left: f64::MAX,
        bottom: f64::MAX,
        right: f64::MAX,
    }
}

extern "C" fn separators_for(this: Id, _: Sel, appearance: usize) -> Id {
    property_set(this, "listAppearance", appearance as u64);
    set_top_insets(this, 0, automatic_insets());
    set_bottom_insets(this, 0, automatic_insets());
    this
}

extern "C" fn color(this: Id, _: Sel) -> Id {
    match get_id(this, "color") {
        0 => runtime::send(runtime::class_named("UIColor"), "separatorColor", &[]),
        color => color,
    }
}

extern "C" fn multiple_selection_color(this: Id, _: Sel) -> Id {
    match get_id(this, "multipleSelectionColor") {
        0 => runtime::send(runtime::class_named("UIColor"), "separatorColor", &[]),
        color => color,
    }
}

// ----- A list's settings -----

extern "C" fn with_appearance(this: Id, _: Sel, appearance: usize) -> Id {
    property_set(this, "appearance", appearance as u64);
    property_set(this, "showsSeparators", u64::from(appearance != SIDEBAR));
    this
}

extern "C" fn separators(this: Id, _: Sel) -> Id {
    if get_id(this, "separatorConfiguration") == 0 {
        let made = runtime::send(runtime::class_named("UIListSeparatorConfiguration"), "alloc", &[]);
        let appearance = runtime::send(this, "appearance", &[]);
        let made = runtime::send(made, "initWithListAppearance:", &[appearance]);
        property_set_object(this, "separatorConfiguration", made);
        counted::release(made);
    }
    get_id(this, "separatorConfiguration")
}

// ----- A section and a layout -----

fn dimension(message: &str, value: f64) -> Id {
    let class = runtime::class_named("NSCollectionLayoutDimension");
    let (make, selector) = super::super::calls::method::<extern "C" fn(Id, Sel, f64) -> Id>(class, message)
        .expect("a dimension's own maker");
    make(class, selector, value)
}

/// As wide as there is room, and as high as its view would like.
fn row_size(high: f64) -> Id {
    let wide = dimension("fractionalWidthDimension:", 1.0);
    let high = dimension("estimatedDimension:", high);
    let class = runtime::class_named("NSCollectionLayoutSize");
    runtime::send(class, "sizeWithWidthDimension:heightDimension:", &[wide, high])
}

fn edge(kind: &str, alignment: usize, sticks: bool) -> Id {
    let class = runtime::class_named("NSCollectionLayoutBoundarySupplementaryItem");
    let message = "boundarySupplementaryItemWithLayoutSize:elementKind:alignment:";
    let made = runtime::send(class, message, &[row_size(EDGE), string::hand_out(kind), alignment]);
    property_set(made, "zIndex", ABOVE_ROWS as u64);
    property_set(made, "pinToVisibleBounds", sticks.into());
    made
}

/// Whether rows keep clear of the sides.
pub(super) fn is_inset(appearance: usize) -> bool {
    appearance >= INSET_GROUPED
}

/// How wide a list the environment of a section stands for; 0 if there is none.
fn width_in(environment: Id) -> f64 {
    if environment == 0 {
        return 0.0;
    }
    let size: Size = ask(runtime::send(environment, "container", &[]), "contentSize");
    size.width
}

extern "C" fn section_for(class: Class, _: Sel, settings: Id, environment: Id) -> Id {
    const TOP: usize = 1;
    const BOTTOM: usize = 5;
    let appearance = runtime::send(settings, "appearance", &[]);
    let size = row_size(usual_row_height());
    let item = runtime::send(
        runtime::class_named("NSCollectionLayoutItem"),
        "itemWithLayoutSize:",
        &[size],
    );
    let items = collections::array_autoreleased(&[item]);
    let group = runtime::send(
        runtime::class_named("NSCollectionLayoutGroup"),
        "horizontalGroupWithLayoutSize:subitems:",
        &[size, items],
    );
    let section = runtime::send(class, "sectionWithGroup:", &[group]);
    let mut edges = Vec::new();
    let is_plain = appearance == PLAIN;
    if runtime::send(settings, "headerMode", &[]) == BESIDE {
        edges.push(edge(HEADER, TOP, is_plain));
    }
    if runtime::send(settings, "footerMode", &[]) == BESIDE {
        edges.push(edge(FOOTER, BOTTOM, is_plain));
    }
    let edges = collections::array_autoreleased(&edges);
    runtime::send(section, "setBoundarySupplementaryItems:", &[edges]);
    let side = if is_inset(appearance) {
        side_room(width_in(environment))
    } else {
        0.0
    };
    let padding = property_get(settings, "headerTopPadding").map_or(AUTOMATIC, f64::from_bits);
    let insets = Insets {
        top: if padding == AUTOMATIC { 0.0 } else { padding },
        left: side,
        bottom: if appearance == SIDEBAR { SIDEBAR_GAP } else { 0.0 },
        right: side,
    };
    crate::apple::graphics::layers::send_struct(section, "setContentInsets:", insets);
    let copy = runtime::send(settings, "copy", &[]);
    property_set_object(section, SETTINGS, copy);
    counted::release(copy);
    section
}

/// A list's section for the room it gets.
pub(super) fn section_in(settings: Id, environment: Id) -> Id {
    section_for(
        runtime::class_named("NSCollectionLayoutSection"),
        0,
        settings,
        environment,
    )
}

/// The layout keeps the settings, as its sections depend on how wide the list is.
extern "C" fn layout_for(class: Class, _: Sel, settings: Id) -> Id {
    let made = runtime::send(class, "alloc", &[]);
    let made = runtime::send(made, "initWithSection:", &[section_in(settings, 0)]);
    let copy = runtime::send(settings, "copy", &[]);
    property_set_object(made, SETTINGS, copy);
    counted::release(copy);
    counted::autorelease(made)
}
