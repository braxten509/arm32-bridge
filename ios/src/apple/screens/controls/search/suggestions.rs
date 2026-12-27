//! `UISearchSuggestionItem` and the list of suggestions shown under a search field.
//!
//! Used by `super::{field, controller}`. Uses `controls::helpers`, `core_data::collections`,
//! `shared::{counted, object, properties}`, `screens::views` and `apple_objects::runtime`.
//!
//! The list is a table of its own with a small data source; picking a row tells whoever showed it.
//!
//! Main parts, in order: `register`, the item class, the list and its rows.

use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{frame_of, get_id, new_object, new_view_named};
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const ITEM: &str = "UISearchSuggestionItem";
const SOURCE: &str = "_UISuggestionList";
const ROW: f64 = 44.0;
const MOST_ROWS: usize = 6;
/// `UITableViewCellStyleSubtitle`.
const SUBTITLE: usize = 3;

pub(super) fn register() {
    let item = define_class(ITEM, "NSObject", 8);
    methods(
        item,
        &[
            ("initWithLocalizedSuggestion:", init as usize),
            (
                "initWithLocalizedSuggestion:localizedDescription:",
                init_described as usize,
            ),
            (
                "initWithLocalizedSuggestion:localizedDescription:iconImage:",
                init_full as usize,
            ),
            ("initWithLocalizedAttributedSuggestion:", init_rich as usize),
            (
                "initWithLocalizedAttributedSuggestion:localizedDescription:",
                init_rich_described as usize,
            ),
            (
                "initWithLocalizedAttributedSuggestion:localizedDescription:iconImage:",
                init_rich_full as usize,
            ),
            ("localizedSuggestion", suggestion as usize),
            ("localizedAttributedSuggestion", rich as usize),
            ("localizedDescription", description as usize),
            ("iconImage", image as usize),
            ("representedObject", represented as usize),
            ("setRepresentedObject:", set_represented as usize),
        ],
    );
    class_methods(
        item,
        &[
            ("suggestionWithLocalizedSuggestion:", make as usize),
            (
                "suggestionWithLocalizedSuggestion:localizedDescription:",
                make_described as usize,
            ),
            (
                "suggestionWithLocalizedSuggestion:localizedDescription:iconImage:",
                make_full as usize,
            ),
        ],
    );
    let source = define_class(SOURCE, "NSObject", 8);
    methods(
        source,
        &[
            ("tableView:numberOfRowsInSection:", count as usize),
            ("tableView:cellForRowAtIndexPath:", cell as usize),
            ("tableView:didSelectRowAtIndexPath:", chosen as usize),
        ],
    );
}

// ----- Items -----

fn set_up(this: Id, plain: Id, attributed: Id, described: Id, picture: Id) -> Id {
    let copied = |value: Id| {
        if value == 0 {
            0
        } else {
            runtime::send(value, "copy", &[])
        }
    };
    let plain = match (plain, attributed) {
        (0, attributed) if attributed != 0 => runtime::send(attributed, "string", &[]),
        (plain, _) => plain,
    };
    for (key, value) in [
        ("localizedSuggestion", plain),
        ("localizedAttributedSuggestion", attributed),
        ("localizedDescription", described),
    ] {
        let own = copied(value);
        property_set_object(this, key, own);
        counted::release(own);
    }
    property_set_object(this, "iconImage", picture);
    this
}

extern "C" fn init(this: Id, _: Sel, plain: Id) -> Id {
    set_up(this, plain, 0, 0, 0)
}

extern "C" fn init_described(this: Id, _: Sel, plain: Id, described: Id) -> Id {
    set_up(this, plain, 0, described, 0)
}

extern "C" fn init_full(this: Id, _: Sel, plain: Id, described: Id, picture: Id) -> Id {
    set_up(this, plain, 0, described, picture)
}

extern "C" fn init_rich(this: Id, _: Sel, attributed: Id) -> Id {
    set_up(this, 0, attributed, 0, 0)
}

extern "C" fn init_rich_described(this: Id, _: Sel, attributed: Id, described: Id) -> Id {
    set_up(this, 0, attributed, described, 0)
}

extern "C" fn init_rich_full(this: Id, _: Sel, attributed: Id, described: Id, picture: Id) -> Id {
    set_up(this, 0, attributed, described, picture)
}

extern "C" fn make(class: Class, _: Sel, plain: Id) -> Id {
    counted::autorelease(set_up(runtime::alloc_instance(class), plain, 0, 0, 0))
}

extern "C" fn make_described(class: Class, _: Sel, plain: Id, described: Id) -> Id {
    counted::autorelease(set_up(runtime::alloc_instance(class), plain, 0, described, 0))
}

extern "C" fn make_full(class: Class, _: Sel, plain: Id, described: Id, picture: Id) -> Id {
    counted::autorelease(set_up(runtime::alloc_instance(class), plain, 0, described, picture))
}

extern "C" fn suggestion(this: Id, _: Sel) -> Id {
    get_id(this, "localizedSuggestion")
}

extern "C" fn rich(this: Id, _: Sel) -> Id {
    get_id(this, "localizedAttributedSuggestion")
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    get_id(this, "localizedDescription")
}

extern "C" fn image(this: Id, _: Sel) -> Id {
    get_id(this, "iconImage")
}

extern "C" fn represented(this: Id, _: Sel) -> Id {
    get_id(this, "representedObject")
}

extern "C" fn set_represented(this: Id, _: Sel, value: Id) {
    property_set_object(this, "representedObject", value);
}

// ----- The list -----

/// A table of suggestions; `target` hears `gamebridgeSuggestionPicked:`.
fn table(target: Id, suggestions: &[Id], frame: Rect) -> Id {
    let source = new_object(SOURCE);
    let array = collections::array_from(suggestions);
    property_set_object(source, "suggestions", array);
    counted::release(array);
    property_set(source, "target", target as u64);
    let made = new_view_named("UITableView", frame);
    property_set_object(made, "suggestionSource", source);
    counted::release(source);
    runtime::send(made, "setDataSource:", &[source]);
    runtime::send(made, "setDelegate:", &[source]);
    made
}

/// Puts the list into `parent`, taking the place of the one `owner` had; no suggestions takes it away.
pub(super) fn show(owner: Id, parent: Id, suggestions: &[Id], frame: Rect) {
    let old = get_id(owner, "suggestionTable");
    if old != 0 {
        runtime::send(old, "removeFromSuperview", &[]);
        property_set_object(owner, "suggestionTable", 0);
    }
    if suggestions.is_empty() || parent == 0 {
        return;
    }
    let made = table(owner, suggestions, frame);
    runtime::send(parent, "addSubview:", &[made]);
    property_set_object(owner, "suggestionTable", made);
    counted::release(made);
    runtime::send(made, "reloadData", &[]);
}

/// The list under a field on its own.
pub(super) fn drop_down(field: Id, suggestions: &[Id]) {
    let bar = view_state(field).superview;
    let parent = if bar == 0 { 0 } else { view_state(bar).superview };
    let tall = suggestions.len().min(MOST_ROWS) as f64 * ROW;
    let frame = if bar == 0 {
        Rect::default()
    } else {
        let outer = frame_of(bar);
        Rect::new(
            outer.origin.x,
            outer.origin.y + outer.size.height,
            outer.size.width,
            tall,
        )
    };
    show(field, parent, suggestions, frame);
}

fn row(source: Id, index: usize) -> Id {
    let list = collections::array_items(get_id(source, "suggestions"));
    list.get(index).copied().unwrap_or(0)
}

extern "C" fn count(this: Id, _: Sel, _table: Id, _section: isize) -> isize {
    collections::array_items(get_id(this, "suggestions")).len() as isize
}

extern "C" fn cell(this: Id, _: Sel, _table: Id, path: Id) -> Id {
    let made = runtime::send(runtime::class_named("UITableViewCell"), "alloc", &[]);
    let made = runtime::send(made, "initWithStyle:reuseIdentifier:", &[SUBTITLE, 0]);
    let item = row(this, runtime::send(path, "row", &[]));
    if item != 0 {
        // An app may give any object of the suggestion protocol.
        let asked = |name: &str| match runtime::responds(item, name) {
            true => runtime::send(item, name, &[]),
            false => 0,
        };
        let label = runtime::send(made, "textLabel", &[]);
        runtime::send(label, "setText:", &[asked("localizedSuggestion")]);
        let under = runtime::send(made, "detailTextLabel", &[]);
        runtime::send(under, "setText:", &[asked("localizedDescription")]);
        let picture = runtime::send(made, "imageView", &[]);
        runtime::send(picture, "setImage:", &[asked("iconImage")]);
    }
    counted::autorelease(made)
}

extern "C" fn chosen(this: Id, _: Sel, table: Id, path: Id) {
    runtime::send(table, "deselectRowAtIndexPath:animated:", &[path, 1]);
    let item = row(this, runtime::send(path, "row", &[]));
    let target = get_id(this, "target");
    if item != 0 && target != 0 {
        runtime::send(target, "gamebridgeSuggestionPicked:", &[item]);
    }
}
