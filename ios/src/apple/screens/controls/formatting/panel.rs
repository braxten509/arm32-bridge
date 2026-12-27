//! `UITextFormattingViewController`: the panel with a row for each group of components, and the text view's use of it.
//!
//! Used by `super::register` and `controls::input_views`. Uses `super::{applying, values}`, `super::super::helpers`,
//! `screens::typing`, `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, what the panel's buttons do, building the rows, tapping, the delegate's
//! questions, and showing the panel over a text view.

use std::collections::HashMap;
use std::sync::Mutex;

use super::applying::{self, highlight_color};
use super::values::{self, get, set_text};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::helpers::{
    get_id, new_object, new_view_named, set_float_of, set_frame, view_class,
};
use crate::apple::screens::typing;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const HEIGHT: f64 = 290.0;
const ROW: f64 = 44.0;
const EDGE: f64 = 8.0;
const GAP: f64 = 4.0;
const SWATCH: f64 = 32.0;
const CORNER: f64 = 8.0;
/// `UIControlEventTouchUpInside` and `UIButtonTypeSystem`
const TOUCHED: usize = 1 << 6;
const SYSTEM_BUTTON: usize = 1;
const PREFIX: &str = "UITextFormattingViewController";

/// What one button of a panel does: the change it tells, and its argument.
#[derive(Clone)]
enum Press {
    /// A change type on its own; `Toggle` is the "Set" or "Remove" of a pair, by whether it is on.
    Tell(&'static str),
    Toggle(&'static str),
    Color(&'static str),
    Highlight(&'static str),
    Alignment(&'static str),
    List(&'static str),
    Style(String),
    LineStep(f64),
    Font,
    Done,
}

/// The buttons of each panel, by their tags.
static PRESSES: Mutex<Option<HashMap<Id, Vec<Press>>>> = Mutex::new(None);

fn presses() -> std::sync::MutexGuard<'static, Option<HashMap<Id, Vec<Press>>>> {
    PRESSES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    let class = define_class("UITextFormattingViewController", "UIViewController", 8);
    methods(
        class,
        &[
            ("initWithConfiguration:", init_with_configuration as usize),
            ("configuration", configuration as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("formattingDescriptor", descriptor as usize),
            ("setFormattingDescriptor:", set_descriptor as usize),
            ("loadView", load_view as usize),
            ("preferredContentSize", content_size as usize),
            ("_formatPressed:", pressed as usize),
            ("_shownTextChanged", shown_changed as usize),
            ("dealloc", dealloc as usize),
        ],
    );
    let panel_view = view_class("_UIFormattingPanelView", "UIView");
    methods(panel_view, &[("layoutSubviews", lay_out as usize)]);
    methods(
        runtime::class_named("UITextView"),
        &[
            ("textFormattingConfiguration", view_configuration as usize),
            ("setTextFormattingConfiguration:", set_view_configuration as usize),
            ("_showTextFormatting:", show as usize),
            ("textFormattingDidFinish:", finished as usize),
        ],
    );
}

extern "C" fn init_with_configuration(this: Id, _: Sel, configuration: Id) -> Id {
    property_set_object(this, "configuration", configuration);
    this
}

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    if let Some(known) = property_get(this, "configuration").filter(|&known| known != 0) {
        return known as Id;
    }
    let made = values::new("Configuration");
    property_set_object(this, "configuration", made);
    counted::release(made);
    made
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

extern "C" fn descriptor(this: Id, _: Sel) -> Id {
    get_id(this, "formattingDescriptor")
}

extern "C" fn set_descriptor(this: Id, _: Sel, descriptor: Id) {
    property_set_object(this, "formattingDescriptor", descriptor);
}

extern "C" fn content_size(_: Id, _: Sel) -> Size {
    Size {
        width: 0.0,
        height: HEIGHT,
    }
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    if let Some(all) = presses().as_mut() {
        all.remove(&this);
    }
    let parent = runtime::class_named("UIViewController");
    let found = runtime::lock().lookup(parent, selector);
    if let Some(found) = found {
        // SAFETY: the parent's `dealloc`.
        let dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(found) };
        dealloc(this, selector);
    }
}

// ----- Building -----

fn color(name: &str) -> Id {
    runtime::send(runtime::class_named("UIColor"), name, &[])
}

fn styles_of(controller: Id) -> Vec<(String, String, Id)> {
    let given = get(configuration(controller, 0), "formattingStyles");
    if given != 0 {
        return collections::array_items(given)
            .into_iter()
            .map(|style| {
                let text = |name| string::get(get(style, name));
                (text("styleKey"), text("title"), get(style, "attributes"))
            })
            .collect();
    }
    let usual = [
        ("title", "Title", 28.0, true),
        ("heading", "Heading", 22.0, true),
        ("body", "Body", 17.0, false),
    ];
    usual
        .iter()
        .map(|&(key, title, size, bold)| (key.to_string(), title.to_string(), look(size, bold)))
        .collect()
}

/// The attributes of a plain or bold system font of this size.
fn look(size: f64, bold: bool) -> Id {
    let name = if bold {
        "boldSystemFontOfSize:"
    } else {
        "systemFontOfSize:"
    };
    let class = runtime::class_named("UIFont");
    let selector = runtime::sel(name);
    let font = runtime::imp_for(class, selector).map_or(0, |found| {
        // Both take a number and answer a font.
        let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(found) };
        make(class, selector, size)
    });
    counted::autorelease(collections::dictionary_from(&[(string::hand_out("NSFont"), font)]))
}

/// The attributes of the style of this key, of the panel's configuration or the usual ones.
pub(super) fn style_attributes(controller: Id, key: &str) -> Option<Id> {
    styles_of(controller)
        .into_iter()
        .find(|(known, _, _)| known == key)
        .map(|(_, _, attributes)| attributes)
}

/// The buttons of one component: their picture or title, a color to fill them with, and what they do.
fn buttons_of(controller: Id, key: &str) -> Vec<(&'static str, String, Id, Press)> {
    let name = key.trim_start_matches(PREFIX).trim_end_matches("Component");
    let picture = |picture: &'static str, press: Press| (picture, String::new(), 0, press);
    let titled = |title: &str, press: Press| ("", title.to_string(), 0, press);
    let swatch = |fill: Id, press: Press| ("", String::new(), fill, press);
    match name {
        "FontAttributes" => vec![
            picture("bold", Press::Toggle("Bold")),
            picture("italic", Press::Toggle("Italic")),
            picture("underline", Press::Toggle("Underline")),
            picture("strikethrough", Press::Toggle("Strikethrough")),
        ],
        "FontSize" | "FontPointSize" => vec![
            picture("textformat.size.smaller", Press::Tell("DecreaseFontSize")),
            picture("textformat.size.larger", Press::Tell("IncreaseFontSize")),
        ],
        "FontPicker" => vec![titled("Font", Press::Font)],
        "TextColor" => [
            "labelColor",
            "systemRedColor",
            "systemOrangeColor",
            "systemGreenColor",
            "systemBlueColor",
        ]
        .into_iter()
        .map(|name| swatch(color(name), Press::Color(name)))
        .collect(),
        "Highlight" | "HighlightPicker" => ["Default", "Purple", "Pink", "Orange", "Mint", "Blue"]
            .into_iter()
            .map(|name| match highlight_color(name) {
                0 => titled("None", Press::Highlight("Default")),
                fill => swatch(fill, Press::Highlight(name)),
            })
            .collect(),
        "TextAlignment" | "TextAlignmentAndJustification" => {
            let mut all = vec![
                picture("text.alignleft", Press::Alignment("Left")),
                picture("text.aligncenter", Press::Alignment("Center")),
                picture("text.alignright", Press::Alignment("Right")),
            ];
            if name != "TextAlignment" {
                all.push(picture("text.justify", Press::Alignment("Justified")));
            }
            all
        }
        "TextIndentation" => vec![
            picture("decrease.indent", Press::Tell("DecreaseIndentation")),
            picture("increase.indent", Press::Tell("IncreaseIndentation")),
        ],
        "LineHeight" => vec![
            titled("Tighter", Press::LineStep(-1.0)),
            titled("Looser", Press::LineStep(1.0)),
        ],
        "ListStyles" => vec![
            picture("list.bullet", Press::List("Disc")),
            picture("list.dash", Press::List("Hyphen")),
            picture("list.number", Press::List("Decimal")),
        ],
        "FormattingStyles" => styles_of(controller)
            .into_iter()
            .map(|(key, title, _)| titled(&title, Press::Style(key)))
            .collect(),
        _ => Vec::new(),
    }
}

fn button(controller: Id, holder: Id, picture: &str, title: &str, fill: Id, tag: usize) -> Id {
    let made = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[SYSTEM_BUTTON]);
    if !picture.is_empty() {
        let class = runtime::class_named("UIImage");
        let image = runtime::send(class, "systemImageNamed:", &[string::hand_out(picture)]);
        runtime::send(made, "setImage:forState:", &[image, 0]);
    }
    if !title.is_empty() {
        runtime::send(made, "setTitle:forState:", &[string::hand_out(title), 0]);
    }
    let ground = match fill {
        0 => color("secondarySystemBackgroundColor"),
        fill => fill,
    };
    runtime::send(made, "setBackgroundColor:", &[ground]);
    let layer = runtime::send(made, "layer", &[]);
    set_float_of(layer, "setCornerRadius:", CORNER);
    runtime::send(made, "setTag:", &[tag]);
    let target = [controller, runtime::sel("_formatPressed:"), TOUCHED];
    runtime::send(made, "addTarget:action:forControlEvents:", &target);
    runtime::send(holder, "addSubview:", &[made]);
    made
}

extern "C" fn load_view(this: Id, _: Sel) {
    let view = new_view_named("_UIFormattingPanelView", Rect::new(0.0, 0.0, 320.0, HEIGHT));
    property_set(view, "panelController", this as u64);
    runtime::send(view, "setBackgroundColor:", &[color("systemBackgroundColor")]);
    let scroll = new_view_named("UIScrollView", Rect::default());
    runtime::send(view, "addSubview:", &[scroll]);
    let groups = get(configuration(this, 0), "groups");
    let groups = match groups {
        0 => Vec::new(),
        groups => collections::array_items(groups),
    };
    let mut all = Vec::new();
    let mut rows = Vec::new();
    let done = button(this, view, "", "Done", 0, all.len());
    all.push(Press::Done);
    for group in groups {
        let components = get(group, "components");
        if components == 0 {
            continue;
        }
        let mut row = Vec::new();
        for component in collections::array_items(components) {
            let key = string::get(get(component, "componentKey"));
            for (picture, title, fill, press) in buttons_of(this, &key) {
                let made = button(this, scroll, picture, &title, fill, all.len());
                if let Press::Font = press {
                    give_font_menu(made);
                }
                all.push(press);
                row.push((made, fill != 0));
            }
        }
        if !row.is_empty() {
            let list: Vec<Id> = row.iter().map(|&(view, _)| view).collect();
            rows.push(collections::array_autoreleased(&list));
        }
    }
    let rows = collections::array_from(&rows);
    property_set_object(this, "panelRows", rows);
    counted::release(rows);
    property_set(this, "panelScroll", scroll as u64);
    property_set(this, "panelDone", done as u64);
    presses().get_or_insert_with(HashMap::new).insert(this, all);
    runtime::send(this, "setView:", &[view]);
    counted::release(scroll);
    counted::release(view);
    rise_halfway(this);
}

/// Shown as a sheet it leaves the text it formats in sight.
fn rise_halfway(this: Id) {
    let sheet = runtime::send(this, "sheetPresentationController", &[]);
    if sheet != 0 && get_id(sheet, "detents") == 0 {
        let class = runtime::class_named("UISheetPresentationControllerDetent");
        let half = runtime::send(class, "mediumDetent", &[]);
        runtime::send(sheet, "setDetents:", &[collections::array_autoreleased(&[half])]);
        let name = runtime::send(half, "identifier", &[]);
        runtime::send(sheet, "setLargestUndimmedDetentIdentifier:", &[name]);
    }
}

/// The font button opens a menu of the families; choosing one comes back to the panel as a command.
fn give_font_menu(button: Id) {
    let families = runtime::send(runtime::class_named("UIFont"), "familyNames", &[]);
    let commands: Vec<Id> = collections::array_items(families)
        .into_iter()
        .map(|family| {
            let parts = [family, 0, runtime::sel("_formatPressed:"), family];
            let class = runtime::class_named("UICommand");
            runtime::send(class, "commandWithTitle:image:action:propertyList:", &parts)
        })
        .collect();
    let parts = [string::hand_out(""), collections::array_autoreleased(&commands)];
    let menu = runtime::send(runtime::class_named("UIMenu"), "menuWithTitle:children:", &parts);
    runtime::send(button, "setMenu:", &[menu]);
    runtime::send(button, "setShowsMenuAsPrimaryAction:", &[1]);
}

/// Lays the panel's view out; the rows and buttons are its controller's.
extern "C" fn lay_out(view: Id, _: Sel) {
    let this = get_id(view, "panelController");
    let bounds: Rect = ask(view, "bounds");
    let width = bounds.size.width;
    let done = get_id(this, "panelDone");
    set_frame(done, Rect::new(width - 72.0 - EDGE, GAP, 72.0, SWATCH));
    let scroll = get_id(this, "panelScroll");
    let top = SWATCH + 2.0 * GAP;
    set_frame(scroll, Rect::new(0.0, top, width, (bounds.size.height - top).max(0.0)));
    let rows = get_id(this, "panelRows");
    if rows == 0 {
        return;
    }
    let rows = collections::array_items(rows);
    for (line, row) in rows.iter().enumerate() {
        let buttons = collections::array_items(*row);
        let count = buttons.len() as f64;
        let wide = ((width - 2.0 * EDGE - GAP * (count - 1.0)) / count).max(1.0);
        for (place, &button) in buttons.iter().enumerate() {
            let left = EDGE + place as f64 * (wide + GAP);
            set_frame(button, Rect::new(left, line as f64 * ROW + GAP, wide, ROW - 2.0 * GAP));
        }
    }
    let size = Size {
        width,
        height: rows.len() as f64 * ROW + GAP,
    };
    crate::apple::graphics::layers::send_struct(scroll, "setContentSize:", size);
}

// ----- Tapping -----

/// Whether the delegate, asked before a picker comes up, lets it.
fn allows(controller: Id, name: &str, picker: Id) -> bool {
    let delegate = delegate(controller, 0);
    delegate == 0
        || !runtime::responds(delegate, name)
        || runtime::send(delegate, name, &[controller, picker]) & 0xFF != 0
}

fn tell(controller: Id, value: Id) {
    let delegate = delegate(controller, 0);
    let name = "textFormattingViewController:didChangeValue:";
    if delegate != 0 && runtime::responds(delegate, name) {
        runtime::send(delegate, name, &[controller, value]);
    }
}

/// A change value of the type `{PREFIX}{kind}Change`, owned.
fn change(kind: &str) -> Id {
    let value = values::new("ChangeValue");
    set_text(value, "changeType", &format!("{PREFIX}{kind}Change"));
    value
}

fn number(value: Id, number: f64) {
    let class = runtime::class_named("NSNumber");
    let selector = runtime::sel("numberWithDouble:");
    if let Some(found) = runtime::imp_for(class, selector) {
        // `+numberWithDouble:` takes a number and answers an object.
        let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(found) };
        property_set_object(value, "numberValue", make(class, selector, number));
    }
}

/// Whether what is shown already has the style a toggle stands for.
fn is_on(controller: Id, kind: &str) -> bool {
    let shown = descriptor(controller, 0);
    if shown == 0 {
        return false;
    }
    match kind {
        "Underline" => property_get(shown, "underlinePresent") == Some(1),
        "Strikethrough" => property_get(shown, "strikethroughPresent") == Some(1),
        _ => {
            let one = if kind == "Bold" { 2 } else { 1 };
            let fonts = get(shown, "fonts");
            fonts != 0
                && collections::array_items(fonts).iter().any(|&font| {
                    let descriptor = runtime::send(font, "fontDescriptor", &[]);
                    runtime::send(descriptor, "symbolicTraits", &[]) & one != 0
                })
        }
    }
}

extern "C" fn pressed(this: Id, _: Sel, sender: Id) {
    // A family chosen in the font button's menu.
    if runtime::responds(sender, "propertyList") {
        let family = runtime::send(sender, "propertyList", &[]);
        if family != 0 {
            choose_family(this, family);
        }
        return;
    }
    let tag = runtime::send(sender, "tag", &[]);
    let press = presses()
        .as_ref()
        .and_then(|all| all.get(&this))
        .and_then(|list| list.get(tag).cloned());
    let Some(press) = press else {
        return;
    };
    let value = match press {
        Press::Tell(kind) => change(kind),
        Press::Toggle(kind) => {
            let verb = if is_on(this, kind) { "Remove" } else { "Set" };
            change(&format!("{verb}{kind}"))
        }
        Press::Color(name) => {
            let value = change("TextColor");
            property_set_object(value, "color", color(name));
            value
        }
        Press::Highlight(name) => {
            let value = change("Highlight");
            set_text(value, "highlight", &format!("{PREFIX}Highlight{name}"));
            value
        }
        Press::Alignment(name) => {
            let value = change("TextAlignment");
            set_text(value, "textAlignment", &format!("{PREFIX}TextAlignment{name}"));
            value
        }
        Press::List(name) => {
            let value = change("TextList");
            set_text(value, "textList", &format!("{PREFIX}TextList{name}"));
            value
        }
        Press::Style(key) => {
            let value = change("FormattingStyle");
            set_text(value, "formattingStyleKey", &key);
            value
        }
        Press::LineStep(step) => {
            let value = change("Undefined");
            number(value, step);
            value
        }
        Press::Font => return,
        Press::Done => {
            let delegate = delegate(this, 0);
            if delegate != 0 && runtime::responds(delegate, "textFormattingDidFinish:") {
                runtime::send(delegate, "textFormattingDidFinish:", &[this]);
            }
            return;
        }
    };
    tell(this, value);
    counted::release(value);
}

fn choose_family(controller: Id, family: Id) {
    if !allows(controller, "textFormattingViewController:shouldPresentFontPicker:", 0) {
        return;
    }
    let shown = descriptor(controller, 0);
    let fonts = if shown == 0 { 0 } else { get(shown, "fonts") };
    let size: f64 = match fonts {
        0 => 17.0,
        fonts => collections::array_items(fonts)
            .first()
            .map_or(17.0, |&font| ask(font, "pointSize")),
    };
    let class = runtime::class_named("UIFont");
    let selector = runtime::sel("fontWithName:size:");
    let Some(found) = runtime::imp_for(class, selector) else {
        return;
    };
    // `+fontWithName:size:` takes a name and a number.
    let make: extern "C" fn(Id, Sel, Id, f64) -> Id = unsafe { std::mem::transmute(found) };
    let font = make(class, selector, family, size);
    if font != 0 {
        let value = change("Font");
        property_set_object(value, "font", font);
        tell(controller, value);
        counted::release(value);
    }
}

// ----- Over a text view -----

/// Closes a text view's panel, as when the player is done with it or leaves the text.
pub(crate) fn dismiss(view: Id) {
    let controller = shown_for(view);
    if controller != 0 {
        finished(view, 0, controller);
    }
}

/// The panel that stands in place of a text view's keyboard, 0 while none does.
pub(crate) fn shown_for(object: Id) -> Id {
    property_get(object, "formattingPanel").unwrap_or(0) as Id
}

fn describe_view(controller: Id, view: Id) {
    let shown = values::new("FormattingDescriptor");
    values::describe_runs(shown, &applying::selected_runs(view));
    set_descriptor(controller, 0, shown);
    counted::release(shown);
}

extern "C" fn shown_changed(this: Id, _: Sel) {
    let delegate = delegate(this, 0);
    if delegate != 0 && runtime::is_kind_of(delegate, runtime::class_named("UITextView")) {
        describe_view(this, delegate);
    }
}

extern "C" fn view_configuration(this: Id, _: Sel) -> Id {
    get_id(this, "textFormattingConfiguration")
}

extern "C" fn set_view_configuration(this: Id, _: Sel, configuration: Id) {
    let copy = match configuration {
        0 => 0,
        configuration => runtime::send(configuration, "copy", &[]),
    };
    property_set_object(this, "textFormattingConfiguration", copy);
    counted::release(copy);
}

fn told(view: Id, name: &str, controller: Id) {
    let delegate = runtime::send(view, "delegate", &[]);
    if delegate != 0 && runtime::responds(delegate, name) {
        runtime::send(delegate, name, &[view, controller]);
    }
}

extern "C" fn show(this: Id, _: Sel, _sender: Id) {
    if !applying::may_format(this) || shown_for(this) != 0 {
        return;
    }
    let controller = new_object("UITextFormattingViewController");
    init_with_configuration(controller, 0, view_configuration(this, 0));
    set_delegate(controller, 0, this);
    describe_view(controller, this);
    told(this, "textView:willBeginFormattingWithViewController:", controller);
    property_set_object(this, "formattingPanel", controller);
    counted::release(controller);
    runtime::send(this, "becomeFirstResponder", &[]);
    typing::reload_input_views(this);
    told(this, "textView:didBeginFormattingWithViewController:", controller);
}

extern "C" fn finished(this: Id, _: Sel, controller: Id) {
    if shown_for(this) != controller {
        return;
    }
    told(this, "textView:willEndFormattingWithViewController:", controller);
    counted::retain(controller);
    property_set_object(this, "formattingPanel", 0);
    typing::reload_input_views(this);
    told(this, "textView:didEndFormattingWithViewController:", controller);
    counted::release(controller);
}
