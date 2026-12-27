//! What cells and headings do with configurations: show their contents and background, and follow their state.
//!
//! Used by `super::register`, `controls::collections` and `screens::tables`. Uses `super::{background,
//! background_view, content, states}`, `controls::helpers`, `shared` and `apple_objects::runtime`.
//!
//! A cell keeps what its program set. Each time its state changes, once before it is laid out, it makes the version
//! for that state and gives it to the views.
//!
//! Main parts, in order: `Host`, `register`, contents, background, the state, and updating.

use super::states::{of_view, CELL_STATE, VIEW_STATE};
use super::{background, background_view, content};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::collections::{RowLook, RowPlace};
use crate::apple::screens::controls::helpers::{frame_of, get_flag, get_id, new_view_named, set_frame};
use crate::apple::shared::counted;
use crate::apple::shared::described::add_properties;
use crate::apple::shared::described::Kind::{Copied, Flag};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const CONTENT: &str = "contentConfiguration";
const BACKGROUND: &str = "backgroundConfiguration";
const VIEW: &str = "contentView";
/// Which look a cell got from the list it stands in.
const LOOK: &str = "listRowLook";
/// Set once the program chose what is behind the cell.
const OWN_BACKGROUND: &str = "ownBackground";
const BACKGROUND_VIEW: &str = "configuredBackgroundView";
const NEEDS: &str = "needsUpdateConfiguration";

/// The classes that show configurations.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Host {
    CollectionCell,
    TableCell,
    Heading,
}

impl Host {
    const ALL: [(Host, &'static str); 3] = [
        (Host::CollectionCell, "UICollectionViewCell"),
        (Host::TableCell, "UITableViewCell"),
        (Host::Heading, "UITableViewHeaderFooterView"),
    ];

    fn of(view: Id) -> Self {
        let known = Self::ALL.iter();
        let known = known.filter(|(_, class)| runtime::is_kind_of(view, runtime::class_named(class)));
        known.map(|(host, _)| *host).next().unwrap_or(Host::CollectionCell)
    }
}

pub(super) fn register() {
    for (host, class_name) in Host::ALL {
        let class = runtime::class_named(class_name);
        if class != 0 {
            register_host(host, class);
        }
    }
    let list_cell = runtime::class_named("UICollectionViewListCell");
    if list_cell != 0 {
        methods(list_cell, &[("defaultContentConfiguration", usual_content as usize)]);
    }
}

/// Registers configuration hosting on `UITableViewHeaderFooterView` once `screens::tables` defines it.
pub(super) fn register_late() {
    let heading = runtime::class_named("UITableViewHeaderFooterView");
    if heading != 0 {
        register_host(Host::Heading, heading);
    }
}

fn register_host(host: Host, class: usize) {
    add_properties(
        class,
        &[
            (CONTENT, Copied),
            (BACKGROUND, Copied),
            ("configurationUpdateHandler", Copied),
            ("automaticallyUpdatesContentConfiguration", Flag(true)),
            ("automaticallyUpdatesBackgroundConfiguration", Flag(true)),
        ],
    );
    methods(
        class,
        &[
            ("setContentConfiguration:", set_content as usize),
            ("setBackgroundConfiguration:", set_background as usize),
            ("setBackgroundColor:", set_fill as usize),
            ("setConfigurationUpdateHandler:", set_handler as usize),
            ("defaultBackgroundConfiguration", usual_background as usize),
            ("configurationState", state as usize),
            ("setNeedsUpdateConfiguration", ask_for_update as usize),
            ("updateConfigurationUsingState:", update as usize),
        ],
    );
    if host != Host::CollectionCell {
        methods(class, &[("defaultContentConfiguration", usual_content as usize)]);
    }
}

// ----- Contents -----

/// What a new cell of this kind shows its texts with.
extern "C" fn usual_content(this: Id, _: Sel) -> Id {
    if Host::of(this) == Host::Heading {
        let table = around(this, "UITableView");
        let is_plain = table == 0 || runtime::send(table, "style", &[]) == 0;
        return content::named(if is_plain {
            "plainHeaderConfiguration"
        } else {
            "groupedHeaderConfiguration"
        });
    }
    if Host::of(this) == Host::CollectionCell {
        let look = property_get(this, LOOK);
        return content::named(match look {
            Some(value) if value == RowLook::Sidebar as u64 => "sidebarCellConfiguration",
            Some(value) if value == RowLook::Head as u64 => "headerConfiguration",
            _ => "cellConfiguration",
        });
    }
    // `UITableViewCellStyle`: usual, value 1, value 2, subtitle.
    let style = property_get(this, "cellStyle").unwrap_or(0);
    content::named(match style {
        1 | 2 => "valueCellConfiguration",
        3 => "subtitleCellConfiguration",
        _ => "cellConfiguration",
    })
}

/// The nearest view of a class around a view, or 0.
fn around(view: Id, class: &str) -> Id {
    let class = runtime::class_named(class);
    let mut view = runtime::send(view, "superview", &[]);
    while view != 0 && !runtime::is_kind_of(view, class) {
        view = runtime::send(view, "superview", &[]);
    }
    view
}

extern "C" fn set_content(this: Id, _: Sel, new: Id) {
    keep(this, CONTENT, new);
    if new == 0 {
        put_view(this, 0);
        return;
    }
    show_content(this, state_for(this));
    need_update(this);
}

fn keep(this: Id, key: &'static str, new: Id) {
    let copy = if new == 0 { 0 } else { runtime::send(new, "copy", &[]) };
    property_set_object(this, key, copy);
    counted::release(copy);
}

/// The version of a configuration for a state.
fn updated(settings: Id, state: Id) -> Id {
    if runtime::responds(settings, "updatedConfigurationForState:") {
        runtime::send(settings, "updatedConfigurationForState:", &[state])
    } else {
        settings
    }
}

fn show_content(this: Id, state: Id) {
    let mut settings = get_id(this, CONTENT);
    if settings == 0 {
        return;
    }
    if get_flag(this, "automaticallyUpdatesContentConfiguration", true) {
        settings = updated(settings, state);
    }
    let view = get_id(this, VIEW);
    let is_ours = view != 0 && runtime::responds(view, "setConfiguration:");
    let takes = is_ours
        && if runtime::responds(view, "supportsConfiguration:") {
            runtime::send(view, "supportsConfiguration:", &[settings]) as u8 != 0
        } else {
            let shown = runtime::send(view, "configuration", &[]);
            let runtime = runtime::lock();
            shown != 0 && runtime.class_of(shown) == runtime.class_of(settings)
        };
    if takes {
        runtime::send(view, "setConfiguration:", &[settings]);
    } else {
        put_view(this, runtime::send(settings, "makeContentView", &[]));
    }
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Puts another view in the place of the content view; a plain one for 0.
fn put_view(this: Id, new: Id) {
    let old = get_id(this, VIEW);
    let place = match old {
        0 => Rect {
            size: frame_of(this).size,
            ..Rect::default()
        },
        old => frame_of(old),
    };
    let new = match new {
        0 => counted::autorelease(new_view_named("UIView", place)),
        new => new,
    };
    if old != 0 {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    set_frame(new, place);
    property_set_object(this, VIEW, new);
    // The labels of older cells went with the old view.
    for name in ["textLabel", "detailTextLabel", "imageView"] {
        property_set_object(this, name, 0);
    }
    runtime::send(this, "addSubview:", &[new]);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Whether a cell is a usual row of a sidebar.
pub(in crate::apple::screens::controls) fn is_in_sidebar(cell: Id) -> bool {
    property_get(cell, LOOK) == Some(RowLook::Sidebar as u64)
}

// ----- Background -----

extern "C" fn usual_background(this: Id, _: Sel) -> Id {
    if Host::of(this) == Host::Heading {
        return background::named("listHeaderConfiguration");
    }
    let looks = [RowLook::Head, RowLook::Plain, RowLook::Grouped, RowLook::Sidebar];
    let known = property_get(this, LOOK);
    let look = looks.into_iter().find(|&look| known == Some(look as u64));
    background::named(look.map_or("listCellConfiguration", behind))
}

/// The ready-made background of a list's rows.
fn behind(look: RowLook) -> &'static str {
    match look {
        RowLook::Head => "listHeaderConfiguration",
        RowLook::Plain => "listPlainCellConfiguration",
        RowLook::Grouped => "listGroupedCellConfiguration",
        RowLook::Sidebar => "listSidebarCellConfiguration",
    }
}

extern "C" fn set_background(this: Id, _: Sel, new: Id) {
    property_set(this, OWN_BACKGROUND, 1);
    if new != 0 && runtime::send(this, "backgroundColor", &[]) != 0 {
        runtime::send(this, "setBackgroundColor:", &[0]);
    }
    put_background(this, new);
}

fn put_background(this: Id, new: Id) {
    if new == 0 && get_id(this, BACKGROUND) == 0 {
        return;
    }
    keep(this, BACKGROUND, new);
    show_background(this, state_for(this));
    need_update(this);
}

fn show_background(this: Id, state: Id) {
    let mut settings = get_id(this, BACKGROUND);
    let view = get_id(this, BACKGROUND_VIEW);
    if settings == 0 {
        if view != 0 {
            runtime::send(view, "removeFromSuperview", &[]);
            property_set_object(this, BACKGROUND_VIEW, 0);
        }
        return;
    }
    if get_flag(this, "automaticallyUpdatesBackgroundConfiguration", true) {
        settings = updated(settings, state);
    }
    if view == 0 {
        let whole = Rect {
            size: frame_of(this).size,
            ..Rect::default()
        };
        let made = background_view::made(settings, whole);
        property_set_object(this, BACKGROUND_VIEW, made);
        runtime::send(this, "insertSubview:atIndex:", &[made, 0]);
        counted::release(made);
    } else {
        runtime::send(view, "setConfiguration:", &[settings]);
    }
}

/// Keeps the background as large as its cell and behind everything.
fn lay_background(this: Id) {
    let view = get_id(this, BACKGROUND_VIEW);
    if view == 0 {
        return;
    }
    let whole = Rect {
        size: frame_of(this).size,
        ..Rect::default()
    };
    if frame_of(view) != whole {
        set_frame(view, whole);
    }
    runtime::send(this, "sendSubviewToBack:", &[view]);
}

/// Behind a row of a list is what its kind of list has there, unless the program chose something itself.
pub(in crate::apple::screens::controls) fn stands_in_list(this: Id, place: RowPlace) {
    /// `CACornerMask` of both upper and both lower corners.
    const UPPER: usize = 0b0011;
    const LOWER: usize = 0b1100;
    let look = place.look as u64;
    if !get_flag(this, OWN_BACKGROUND, false) && property_get(this, LOOK) != Some(look) {
        property_set(this, LOOK, look);
        let settings = if get_id(this, "backgroundView") == 0 {
            background::named(behind(place.look))
        } else {
            0
        };
        put_background(this, settings);
    }
    let view = get_id(this, BACKGROUND_VIEW);
    if view == 0 {
        return;
    }
    let upper = if place.round && place.is_first { UPPER } else { 0 };
    let corners = upper | if place.round && place.is_last { LOWER } else { 0 };
    if property_get(view, "listCorners").unwrap_or(0) != corners as u64 {
        property_set(view, "listCorners", corners as u64);
        background_view::round_corners(
            view,
            corners,
            if corners == 0 {
                0.0
            } else {
                background_view::LIST_RADIUS
            },
        );
    }
}

/// A plain color and a background configuration take each other's place.
extern "C" fn set_fill(this: Id, selector: Sel, color: Id) {
    let parent = runtime::class_named("UIView");
    let found = runtime::lock().lookup(parent, selector);
    if let Some(function) = found {
        let set: extern "C" fn(Id, Sel, Id) = unsafe { std::mem::transmute(function) };
        set(this, selector, color);
    }
    if color != 0 {
        property_set(this, OWN_BACKGROUND, 1);
        put_background(this, 0);
    }
}

// ----- The state -----

extern "C" fn state(this: Id, _: Sel) -> Id {
    let host = Host::of(this);
    let class = if host == Host::Heading { VIEW_STATE } else { CELL_STATE };
    let state = of_view(class, this);
    let put = |name: &str, value: bool| {
        if value {
            runtime::send(state, name, &[1]);
        }
    };
    put("setSelected:", get_flag(this, "selected", false));
    put("setHighlighted:", get_flag(this, "highlighted", false));
    put("setFocused:", runtime::send(this, "isFocused", &[]) as u8 != 0);
    put(
        "setDisabled:",
        runtime::send(this, "isUserInteractionEnabled", &[]) as u8 == 0,
    );
    if host != Host::Heading {
        put("setEditing:", get_flag(this, "editing", false));
        put("setSwiped:", get_flag(this, "swiped", false));
        put("setReordering:", get_flag(this, "reordering", false));
        put("setExpanded:", get_flag(this, "expanded", false));
    } else {
        put("setPinned:", get_flag(this, "pinned", false));
    }
    state
}

/// The cell's state by its own method, which a program may have replaced; Swift's has a name of its own.
fn state_for(this: Id) -> Id {
    let bridged = "_bridgedConfigurationState";
    if runtime::responds(this, bridged) {
        runtime::send(this, bridged, &[])
    } else {
        runtime::send(this, "configurationState", &[])
    }
}

// ----- Updating -----

/// Has the cell choose its looks again before it is laid out next, however often this is called.
pub(in crate::apple::screens) fn need_update(this: Id) {
    let watches = get_id(this, CONTENT) != 0
        || get_id(this, BACKGROUND) != 0
        || get_id(this, "configurationUpdateHandler") != 0
        || overrides_update(this);
    if watches && !get_flag(this, NEEDS, false) {
        property_set(this, NEEDS, 1);
        runtime::send(this, "setNeedsLayout", &[]);
    }
}

/// Whether the program's own class wants to hear of every state.
fn overrides_update(this: Id) -> bool {
    let is_own = |name: &str, own: Option<usize>| {
        let found = runtime::imp_for(this, runtime::sel(name));
        found.is_some() && found != own
    };
    is_own("updateConfigurationUsingState:", Some(update as usize))
        || is_own("_bridgedUpdateConfigurationUsingState:", None)
}

extern "C" fn ask_for_update(this: Id, _: Sel) {
    property_set(this, NEEDS, 1);
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Updates the looks now if something asked for it.
pub(in crate::apple::screens) fn update_if_needed(this: Id) {
    if !get_flag(this, NEEDS, false) {
        return;
    }
    property_set(this, NEEDS, 0);
    let state = state_for(this);
    let bridged = "_bridgedUpdateConfigurationUsingState:";
    let message = if runtime::responds(this, bridged) {
        bridged
    } else {
        "updateConfigurationUsingState:"
    };
    runtime::send(this, message, &[state]);
    let handler = get_id(this, "configurationUpdateHandler");
    if handler != 0 {
        // SAFETY: a `void (^)(cell, state)` of the program, held by the cell.
        let invoke: extern "C-unwind" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
        invoke(handler, this, state);
    }
}

extern "C" fn update(this: Id, _: Sel, state: Id) {
    show_content(this, state);
    show_background(this, state);
}

extern "C" fn set_handler(this: Id, selector: Sel, handler: usize) {
    keep(this, "configurationUpdateHandler", handler);
    ask_for_update(this, selector);
}

/// A cell about to be used again has no old looks left to wait for.
pub(in crate::apple::screens) fn settle(this: Id) {
    update_if_needed(this);
    lay_background(this);
}
