//! `UIFontPickerViewController` and its configuration: the list of fonts the user chooses from.
//!
//! Used by `super`. Uses `super::{on, part, clear_parts}`, `controls::{fonts, helpers}`, `core_data`,
//! `graphics::core_text`, `screens::views`, `shared` and `apple_objects::runtime`.
//!
//! Each family is shown in its own letters and can be searched by name. The configuration narrows the list
//! by traits and by the languages a font has letters for.
//!
//! Main parts, in order: `register`, the settings, the list's fonts, the screen, and choosing.

use super::{clear_parts, on, part, TOUCH_UP_INSIDE};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::core_text::font_covers;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::fonts::{font, SYSTEM_FONT};
use crate::apple::screens::controls::helpers::{frame_of, get_id, set_frame, tell, OBJECT_INSTANCE_SIZE};
use crate::apple::screens::views::load_default_view;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CONFIGURATION: &str = "UIFontPickerViewControllerConfiguration";
const LIST_SIZE: f64 = 17.0;
const HEADER: f64 = 100.0;
/// The trait bits that say a font's class rather than one of its features.
const CLASS_MASK: usize = 0xF000_0000;
/// A letter that shows a font can write each language.
const LANGUAGES: [(&str, char); 16] = [
    ("en", 'a'),
    ("es", 'ñ'),
    ("fr", 'é'),
    ("de", 'ß'),
    ("pt", 'ã'),
    ("pl", 'ł'),
    ("tr", 'ş'),
    ("vi", 'ệ'),
    ("el", 'α'),
    ("ru", 'я'),
    ("ar", 'ع'),
    ("he", 'א'),
    ("hi", 'क'),
    ("th", 'ก'),
    ("ja", 'あ'),
    ("ko", '가'),
];
/// Chinese is told apart by a common character of its own.
const CHINESE: [(&str, char); 2] = [("zh-Hans", '汉'), ("zh-Hant", '漢')];

const CONFIGURATIONS: &[Described] = &[Described {
    name: CONFIGURATION,
    properties: &[
        ("includeFaces", Flag(false)),
        ("displayUsingSystemFont", Flag(false)),
        ("filteredTraits", Whole(0)),
        ("filteredLanguagesPredicate", Copied),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CONFIGURATIONS);
    class_methods(
        runtime::class_named(CONFIGURATION),
        &[("filterPredicateForFilteringLanguages:", language_predicate as usize)],
    );
    let picker = define_class("UIFontPickerViewController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        picker,
        &[
            ("init", init as usize),
            ("initWithConfiguration:", init_with as usize),
            ("configuration", configuration as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("selectedFontDescriptor", selected as usize),
            ("setSelectedFontDescriptor:", set_selected as usize),
            ("loadView", load as usize),
            ("viewWillLayoutSubviews", will_layout as usize),
            ("tableView:numberOfRowsInSection:", count as usize),
            ("tableView:cellForRowAtIndexPath:", cell as usize),
            ("tableView:didSelectRowAtIndexPath:", chosen as usize),
            ("searchBar:textDidChange:", searched as usize),
            ("gamebridgeFontCancel:", cancel as usize),
        ],
    );
}

// ----- Settings -----

/// Matches fonts that can write any of the languages.
extern "C" fn language_predicate(_: Class, _: Sel, languages: Id) -> Id {
    let format = string::hand_out("ANY SELF IN %@");
    let arguments = collections::array_autoreleased(&[languages]);
    let class = runtime::class_named("NSPredicate");
    runtime::send(class, "predicateWithFormat:argumentArray:", &[format, arguments])
}

extern "C" fn init(this: Id, selector: Sel) -> Id {
    init_with(this, selector, 0)
}

extern "C" fn init_with(this: Id, _: Sel, configuration: Id) -> Id {
    let own = match configuration {
        0 => {
            let made = runtime::send(runtime::class_named(CONFIGURATION), "alloc", &[]);
            runtime::send(made, "init", &[])
        }
        given => runtime::send(given, "copy", &[]),
    };
    property_set_object(this, "configuration", own);
    counted::release(own);
    this
}

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    get_id(this, "configuration")
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

extern "C" fn selected(this: Id, _: Sel) -> Id {
    get_id(this, "selectedFontDescriptor")
}

extern "C" fn set_selected(this: Id, _: Sel, descriptor: Id) {
    property_set_object(this, "selectedFontDescriptor", descriptor);
}

// ----- The list's fonts -----

fn flag(settings: Id, name: &str) -> bool {
    settings != 0 && runtime::send(settings, name, &[]) & 0xFF != 0
}

fn has_traits(shown: Id, wanted: usize) -> bool {
    if wanted == 0 {
        return true;
    }
    let descriptor = runtime::send(shown, "fontDescriptor", &[]);
    let traits = runtime::send(descriptor, "symbolicTraits", &[]) & 0xFFFF_FFFF;
    let class = wanted & CLASS_MASK;
    let features = wanted & !CLASS_MASK;
    (class == 0 || traits & CLASS_MASK == class) && traits & features == features
}

fn writes(shown: Id, predicate: Id) -> bool {
    if predicate == 0 {
        return true;
    }
    let languages: Vec<Id> = LANGUAGES
        .iter()
        .chain(&CHINESE)
        .filter(|&&(_, letter)| font_covers(shown, letter))
        .map(|&(name, _)| string::hand_out(name))
        .collect();
    let list = collections::array_autoreleased(&languages);
    runtime::send(predicate, "evaluateWithObject:", &[list]) & 0xFF != 0
}

fn names_of(list: Id) -> Vec<String> {
    collections::array_items(list).into_iter().map(string::get).collect()
}

/// The rows: each a name to show and the name of the font it stands for.
fn rows(picker: Id) -> Vec<(String, String)> {
    let settings = get_id(picker, "configuration");
    let traits = if settings == 0 {
        0
    } else {
        runtime::send(settings, "filteredTraits", &[])
    };
    let predicate = if settings == 0 {
        0
    } else {
        runtime::send(settings, "filteredLanguagesPredicate", &[])
    };
    let faces = flag(settings, "includeFaces");
    let sought = property_get(picker, "sought").map_or(0, |text| text as Id);
    let sought = if sought == 0 {
        String::new()
    } else {
        string::get(sought).to_lowercase()
    };
    let fonts = runtime::class_named("UIFont");
    let mut families = names_of(runtime::send(fonts, "familyNames", &[]));
    families.sort();
    let mut list = Vec::new();
    for family in families {
        if !family.to_lowercase().contains(&sought) {
            continue;
        }
        let asked = string::hand_out(&family);
        let mut names = names_of(runtime::send(fonts, "fontNamesForFamilyName:", &[asked]));
        names.sort();
        names.truncate(if faces { names.len() } else { 1 });
        for name in names {
            let shown = font(&name, LIST_SIZE);
            if shown != 0 && has_traits(shown, traits) && writes(shown, predicate) {
                let title = if faces { name.clone() } else { family.clone() };
                list.push((title, name));
            }
        }
    }
    list
}

/// Makes the list anew and keeps it for the table.
fn reload(picker: Id) {
    let mut pairs = Vec::new();
    for (title, name) in rows(picker) {
        pairs.push(string::hand_out(&title));
        pairs.push(string::hand_out(&name));
    }
    let array = collections::array_from(&pairs);
    property_set_object(picker, "rows", array);
    counted::release(array);
    let table = get_id(picker, "table");
    if table != 0 {
        runtime::send(table, "reloadData", &[]);
    }
}

// ----- The screen -----

extern "C" fn load(this: Id, _: Sel) {
    load_default_view(this);
    let view = runtime::send(this, "view", &[]);
    let white = runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]);
    runtime::send(view, "setBackgroundColor:", &[white]);
}

extern "C" fn will_layout(this: Id, _: Sel) {
    let view = runtime::send(this, "view", &[]);
    let size = frame_of(view).size;
    let table = get_id(this, "table");
    if table != 0 {
        let height = (size.height - HEADER).max(0.0);
        set_frame(table, Rect::new(0.0, HEADER, size.width, height));
        return;
    }
    clear_parts(view);
    let title = part(view, "UILabel", Rect::new(80.0, 14.0, size.width - 160.0, 24.0));
    runtime::send(title, "setText:", &[string::hand_out("Fonts")]);
    runtime::send(title, "setTextAlignment:", &[1]);
    let cancel = part(view, "UIButton", Rect::new(8.0, 10.0, 72.0, 32.0));
    runtime::send(cancel, "setTitle:forState:", &[string::hand_out("Cancel"), 0]);
    let tint = runtime::send(cancel, "tintColor", &[]);
    runtime::send(cancel, "setTitleColor:forState:", &[tint, 0]);
    on(cancel, this, "gamebridgeFontCancel:", TOUCH_UP_INSIDE);
    let search = part(view, "UISearchBar", Rect::new(0.0, 48.0, size.width, 52.0));
    runtime::send(search, "setDelegate:", &[this]);
    let height = (size.height - HEADER).max(0.0);
    let table = part(view, "UITableView", Rect::new(0.0, HEADER, size.width, height));
    property_set(this, "table", table as u64);
    runtime::send(table, "setDataSource:", &[this]);
    runtime::send(table, "setDelegate:", &[this]);
    reload(this);
}

fn row(picker: Id, index: usize) -> Option<(Id, Id)> {
    let list = collections::array_items(get_id(picker, "rows"));
    Some((*list.get(2 * index)?, *list.get(2 * index + 1)?))
}

extern "C" fn count(this: Id, _: Sel, _table: Id, _section: isize) -> isize {
    (collections::array_items(get_id(this, "rows")).len() / 2) as isize
}

extern "C" fn cell(this: Id, _: Sel, _table: Id, path: Id) -> Id {
    let made = runtime::send(runtime::class_named("UITableViewCell"), "alloc", &[]);
    let made = runtime::send(made, "initWithStyle:reuseIdentifier:", &[0, 0]);
    let index = runtime::send(path, "row", &[]);
    if let Some((title, name)) = row(this, index) {
        let label = runtime::send(made, "textLabel", &[]);
        runtime::send(label, "setText:", &[title]);
        let usual = flag(get_id(this, "configuration"), "displayUsingSystemFont");
        let shown = if usual {
            font(SYSTEM_FONT, LIST_SIZE)
        } else {
            font(&string::get(name), LIST_SIZE)
        };
        runtime::send(label, "setFont:", &[shown]);
    }
    counted::autorelease(made)
}

// ----- Choosing -----

extern "C" fn chosen(this: Id, _: Sel, table: Id, path: Id) {
    runtime::send(table, "deselectRowAtIndexPath:animated:", &[path, 1]);
    let Some((_, name)) = row(this, runtime::send(path, "row", &[])) else {
        return;
    };
    let shown = font(&string::get(name), LIST_SIZE);
    let descriptor = runtime::send(shown, "fontDescriptor", &[]);
    property_set_object(this, "selectedFontDescriptor", descriptor);
    runtime::send(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
    tell(
        get_id(this, "delegate"),
        "fontPickerViewControllerDidPickFont:",
        &[this],
    );
}

extern "C" fn searched(this: Id, _: Sel, _bar: Id, text: Id) {
    property_set_object(this, "sought", text);
    reload(this);
}

extern "C" fn cancel(this: Id, _: Sel, _sender: Id) {
    runtime::send(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
    tell(get_id(this, "delegate"), "fontPickerViewControllerDidCancel:", &[this]);
}
