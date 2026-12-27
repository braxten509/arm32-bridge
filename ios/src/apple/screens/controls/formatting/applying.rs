//! Applying a formatting change to a text view: to the selected letters, their paragraphs, or what is typed next.
//!
//! Used by `super::{panel, coordinator}` and the text view's own editing commands. Uses `super::values`,
//! `screens::typing`, `core_data::{collections, string}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, what a change is, attributes of runs, paragraphs and lists, the commands, and
//! the text view as the panel's delegate.

use super::values::{self, get};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::{get_flag, new_object, set_float_of};
use crate::apple::screens::typing;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIFontDescriptorSymbolicTraits`
const ITALIC: u32 = 1;
const BOLD: u32 = 1 << 1;
const SIZE_STEP: f64 = 1.0;
const LINE_STEP: f64 = 2.0;
const INDENT_STEP: f64 = 36.0;
const LEAST_SIZE: f64 = 6.0;
/// How see-through the paint of a highlight is.
const HIGHLIGHT_ALPHA: f64 = 0.35;
const PREFIX: &str = "UITextFormattingViewController";

pub(super) fn register() {
    methods(
        runtime::class_named("UITextView"),
        &[
            ("textFormattingViewController:didChangeValue:", did_change as usize),
            ("toggleBoldface:", toggle_bold as usize),
            ("toggleItalics:", toggle_italic as usize),
            ("toggleUnderline:", toggle_underline as usize),
            ("increaseSize:", bigger as usize),
            ("decreaseSize:", smaller as usize),
            ("alignLeft:", align_left as usize),
            ("alignCenter:", align_center as usize),
            ("alignRight:", align_right as usize),
            ("alignJustified:", align_justified as usize),
        ],
    );
}

pub(super) fn may_format(view: Id) -> bool {
    runtime::is_kind_of(view, runtime::class_named("UITextView"))
        && get_flag(view, "allowsEditingTextAttributes", false)
        && get_flag(view, "editable", true)
}

/// One change to how text looks.
pub(super) enum Change {
    Trait(u32, bool),
    Line(&'static str, bool),
    SizeBy(f64),
    Size(f64),
    Font(Id),
    Color(Id),
    /// 0 takes the paint away.
    Highlight(Id),
    Alignment(usize),
    Indent(f64),
    LineHeightBy(f64),
    LineHeight(f64),
    List(&'static str),
    Attributes(Id),
}

fn color_of(name: &str) -> Id {
    runtime::send(runtime::class_named("UIColor"), name, &[])
}

/// The paint a highlight's name stands for; 0 for the default, which is none.
pub(super) fn highlight_color(name: &str) -> Id {
    let system = match name.trim_start_matches(PREFIX).trim_start_matches("Highlight") {
        "Purple" => "systemPurpleColor",
        "Pink" => "systemPinkColor",
        "Orange" => "systemOrangeColor",
        "Mint" => "systemMintColor",
        "Blue" => "systemBlueColor",
        _ => return 0,
    };
    let color = color_of(system);
    let selector = runtime::sel("colorWithAlphaComponent:");
    runtime::imp_for(color, selector).map_or(color, |found| {
        // `-colorWithAlphaComponent:` takes a number and answers a color.
        let see_through: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(found) };
        see_through(color, selector, HIGHLIGHT_ALPHA)
    })
}

/// The change a `UITextFormattingViewControllerChangeValue` stands for, told by the panel `controller`.
fn change_of(value: Id, controller: Id) -> Option<Change> {
    let kind = string::get(get(value, "changeType"));
    let kind = kind.trim_start_matches(PREFIX).trim_end_matches("Change");
    let number = || match get(value, "numberValue") {
        0 => 0.0,
        number => ask(number, "doubleValue"),
    };
    Some(match kind {
        "SetBold" => Change::Trait(BOLD, true),
        "RemoveBold" => Change::Trait(BOLD, false),
        "SetItalic" => Change::Trait(ITALIC, true),
        "RemoveItalic" => Change::Trait(ITALIC, false),
        "SetUnderline" => Change::Line("NSUnderline", true),
        "RemoveUnderline" => Change::Line("NSUnderline", false),
        "SetStrikethrough" => Change::Line("NSStrikethrough", true),
        "RemoveStrikethrough" => Change::Line("NSStrikethrough", false),
        "IncreaseFontSize" => Change::SizeBy(SIZE_STEP),
        "DecreaseFontSize" => Change::SizeBy(-SIZE_STEP),
        "FontSize" => Change::Size(number()),
        "Font" => Change::Font(get(value, "font")),
        "TextColor" => Change::Color(get(value, "color")),
        "Highlight" => Change::Highlight(highlight_color(&string::get(get(value, "highlight")))),
        "IncreaseIndentation" => Change::Indent(INDENT_STEP),
        "DecreaseIndentation" => Change::Indent(-INDENT_STEP),
        "LineHeightPointSize" => Change::LineHeight(number()),
        "TextAlignment" => {
            let name = string::get(get(value, "textAlignment"));
            let names = ["Left", "Center", "Right", "Justified"];
            let number = names.iter().position(|end| name.ends_with(end));
            Change::Alignment(number.unwrap_or(4))
        }
        "TextList" => {
            let name = string::get(get(value, "textList"));
            Change::List(if name.ends_with("Decimal") {
                "decimal"
            } else if name.ends_with("Hyphen") {
                "hyphen"
            } else if name.ends_with("Disc") {
                "disc"
            } else {
                ""
            })
        }
        "FormattingStyle" => {
            let wanted = string::get(get(value, "formattingStyleKey"));
            Change::Attributes(super::panel::style_attributes(controller, &wanted)?)
        }
        _ => return None,
    })
}

// ----- Attributes of runs -----

fn store_of(view: Id) -> Id {
    runtime::send(view, "textStorage", &[])
}

fn units_of(view: Id) -> Vec<u16> {
    string::units(runtime::send(view, "text", &[]))
}

fn name(key: &str) -> Id {
    string::hand_out(key)
}

/// The font with a trait put on or taken off, or with another size; `font` itself if there is no such face.
fn font_changed(font: Id, change: &Change) -> Id {
    let usual = || {
        let selector = runtime::sel("systemFontOfSize:");
        let class = runtime::class_named("UIFont");
        runtime::imp_for(class, selector).map_or(0, |found| {
            // `+systemFontOfSize:` takes a number and answers a font.
            let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(found) };
            make(class, selector, 17.0)
        })
    };
    let font = if font == 0 { usual() } else { font };
    let size: f64 = ask(font, "pointSize");
    let sized = |size: f64| {
        let selector = runtime::sel("fontWithSize:");
        runtime::imp_for(font, selector).map_or(font, |found| {
            // `-fontWithSize:` takes a number and answers a font.
            let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(found) };
            make(font, selector, size.max(LEAST_SIZE))
        })
    };
    match *change {
        Change::SizeBy(step) => sized(size + step),
        Change::Size(wanted) => sized(wanted),
        Change::Trait(one, on) => {
            let descriptor = runtime::send(font, "fontDescriptor", &[]);
            let traits = runtime::send(descriptor, "symbolicTraits", &[]) as u32;
            let traits = if on { traits | one } else { traits & !one };
            let wanted = runtime::send(descriptor, "fontDescriptorWithSymbolicTraits:", &[traits as usize]);
            let selector = runtime::sel("fontWithDescriptor:size:");
            let class = runtime::class_named("UIFont");
            match runtime::imp_for(class, selector).filter(|_| wanted != 0) {
                // `+fontWithDescriptor:size:` takes a descriptor and a number.
                Some(found) => {
                    let make: extern "C" fn(Id, Sel, Id, f64) -> Id = unsafe { std::mem::transmute(found) };
                    make(class, selector, wanted, size)
                }
                None => font,
            }
        }
        _ => font,
    }
}

/// What one attribute of a run becomes: the attribute's name, and its new value or 0 to take it away.
fn new_value(run: Id, change: &Change) -> Option<(&'static str, Id)> {
    let old = |key: &str| collections::dictionary_named(run, key);
    Some(match *change {
        Change::Trait(..) | Change::SizeBy(_) | Change::Size(_) => ("NSFont", font_changed(old("NSFont"), change)),
        Change::Font(font) => ("NSFont", font),
        Change::Color(color) => ("NSColor", color),
        Change::Highlight(color) => ("NSBackgroundColor", color),
        Change::Line(key, on) => {
            let one = runtime::send(runtime::class_named("NSNumber"), "numberWithInteger:", &[1]);
            (key, if on { one } else { 0 })
        }
        _ => return None,
    })
}

/// The runs of attributes over `units`, each with its place.
fn runs(store: Id, start: usize, end: usize) -> Vec<(usize, usize, Id)> {
    let mut runs = Vec::new();
    let mut at = start;
    while at < end {
        let mut run = [0usize; 2];
        let place = run.as_mut_ptr() as usize;
        let attributes = runtime::send(store, "attributesAtIndex:effectiveRange:", &[at, place]);
        let next = (run[0] + run[1]).clamp(at + 1, end);
        runs.push((at, next - at, attributes));
        at = next;
    }
    runs
}

fn put(store: Id, key: &str, value: Id, start: usize, length: usize) {
    match value {
        0 => runtime::send(store, "removeAttribute:range:", &[name(key), start, length]),
        value => runtime::send(store, "addAttribute:value:range:", &[name(key), value, start, length]),
    };
}

/// The attributes of the selection, for a panel to show what it has.
pub(super) fn selected_runs(view: Id) -> Vec<Id> {
    let units = units_of(view);
    let chosen = typing::selection(view, &units);
    if chosen.is_empty() {
        return vec![runtime::send(view, "typingAttributes", &[])];
    }
    runs(store_of(view), chosen.start, chosen.end)
        .into_iter()
        .map(|(_, _, attributes)| attributes)
        .collect()
}

fn change_typing(view: Id, edit: impl FnOnce(Id)) {
    let kept = runtime::send(view, "typingAttributes", &[]);
    let copy = counted::autorelease(runtime::send(kept, "mutableCopy", &[]));
    edit(copy);
    runtime::send(view, "setTypingAttributes:", &[copy]);
}

fn set_in(dictionary: Id, key: &str, value: Id) {
    match value {
        0 => runtime::send(dictionary, "removeObjectForKey:", &[name(key)]),
        value => runtime::send(dictionary, "setObject:forKey:", &[value, name(key)]),
    };
}

/// Does `change` to the view's selection, or to what is typed next while nothing is selected.
pub(super) fn apply(view: Id, change: &Change) {
    if matches!(
        change,
        Change::Alignment(_) | Change::Indent(_) | Change::LineHeightBy(_) | Change::LineHeight(_) | Change::List(_)
    ) {
        apply_to_paragraphs(view, change);
        return;
    }
    let units = units_of(view);
    let chosen = typing::selection(view, &units);
    if chosen.is_empty() {
        change_typing(view, |look| {
            if let Change::Attributes(attributes) = change {
                runtime::send(look, "addEntriesFromDictionary:", &[*attributes]);
            } else if let Some((key, value)) = new_value(look, change) {
                set_in(look, key, value);
            }
        });
        return;
    }
    let store = store_of(view);
    runtime::send(store, "beginEditing", &[]);
    if let Change::Attributes(attributes) = change {
        runtime::send(
            store,
            "addAttributes:range:",
            &[*attributes, chosen.start, chosen.len()],
        );
    } else {
        for (start, length, attributes) in runs(store, chosen.start, chosen.end) {
            if let Some((key, value)) = new_value(attributes, change) {
                put(store, key, value, start, length);
            }
        }
    }
    runtime::send(store, "endEditing", &[]);
    changed(view);
}

fn changed(view: Id) {
    runtime::send(view, "setNeedsLayout", &[]);
    let delegate = runtime::send(view, "delegate", &[]);
    if delegate != 0 && runtime::responds(delegate, "textViewDidChange:") {
        runtime::send(delegate, "textViewDidChange:", &[view]);
    }
}

// ----- Paragraphs and lists -----

/// The whole paragraphs that the selection touches.
fn paragraphs(units: &[u16], chosen: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let ends = |unit: &u16| matches!(unit, 0x0A | 0x0D | 0x2029);
    let start = units[..chosen.start]
        .iter()
        .rposition(ends)
        .map_or(0, |place| place + 1);
    let last = chosen.end.saturating_sub(1).max(chosen.start);
    let end = units[last.min(units.len())..]
        .iter()
        .position(ends)
        .map_or(units.len(), |place| last + place + 1);
    start..end.max(start)
}

fn double(object: Id, getter: &str) -> f64 {
    ask(object, getter)
}

fn change_paragraph(paragraph: Id, change: &Change) {
    match *change {
        Change::Alignment(alignment) => {
            runtime::send(paragraph, "setAlignment:", &[alignment]);
        }
        Change::Indent(step) => {
            for (getter, setter) in [
                ("headIndent", "setHeadIndent:"),
                ("firstLineHeadIndent", "setFirstLineHeadIndent:"),
            ] {
                set_float_of(paragraph, setter, (double(paragraph, getter) + step).max(0.0));
            }
        }
        Change::LineHeightBy(step) => {
            let height = (double(paragraph, "lineSpacing") + step).max(0.0);
            set_float_of(paragraph, "setLineSpacing:", height);
        }
        Change::LineHeight(height) => {
            for setter in ["setMinimumLineHeight:", "setMaximumLineHeight:"] {
                set_float_of(paragraph, setter, height.max(0.0));
            }
        }
        _ => {}
    }
}

fn apply_to_paragraphs(view: Id, change: &Change) {
    let units = units_of(view);
    let chosen = paragraphs(&units, typing::selection(view, &units));
    let store = store_of(view);
    change_typing(view, |look| {
        let old = collections::dictionary_named(look, "NSParagraphStyle");
        set_in(look, "NSParagraphStyle", paragraph_with(old, change));
    });
    runtime::send(store, "beginEditing", &[]);
    for (start, length, attributes) in runs(store, chosen.start, chosen.end) {
        let old = collections::dictionary_named(attributes, "NSParagraphStyle");
        put(store, "NSParagraphStyle", paragraph_with(old, change), start, length);
    }
    runtime::send(store, "endEditing", &[]);
    if let Change::List(marker) = change {
        mark_list(view, chosen, marker);
    }
    changed(view);
}

/// The text a list puts before the paragraph of this number.
fn marker(kind: &str, number: usize) -> String {
    match kind {
        "disc" => "\u{2022}\t".into(),
        "hyphen" => "\u{2013}\t".into(),
        "decimal" => format!("{number}.\t"),
        _ => String::new(),
    }
}

/// How many units of a marker stand at the start of a line.
fn marked_length(line: &[u16]) -> usize {
    let text = String::from_utf16_lossy(line);
    let Some((head, _)) = text.split_once('\t') else {
        return 0;
    };
    let numbered = head.ends_with('.') && head[..head.len() - 1].parse::<usize>().is_ok();
    match numbered || head == "\u{2022}" || head == "\u{2013}" {
        true => head.encode_utf16().count() + 1,
        false => 0,
    }
}

/// Puts the marks of a list before each paragraph, or takes them away.
fn mark_list(view: Id, chosen: std::ops::Range<usize>, kind: &str) {
    let units = units_of(view);
    let mut starts = vec![chosen.start];
    for at in chosen.start..chosen.end.saturating_sub(1) {
        if matches!(units.get(at), Some(0x0A | 0x2029)) {
            starts.push(at + 1);
        }
    }
    let store = store_of(view);
    // From the last paragraph, so that the places before it stay where they are.
    for (number, &start) in starts.iter().enumerate().rev() {
        let old = marked_length(&units[start.min(units.len())..]);
        let mark = string::hand_out(&marker(kind, number + 1));
        runtime::send(store, "replaceCharactersInRange:withString:", &[start, old, mark]);
    }
    let end = units_of(view).len();
    typing::store_selection(view, end.min(chosen.start)..end.min(chosen.start));
}

// ----- The commands -----

fn has_trait(view: Id, one: u32) -> bool {
    selected_runs(view).iter().all(|&run| {
        let font = collections::dictionary_named(run, "NSFont");
        font != 0 && {
            let descriptor = runtime::send(font, "fontDescriptor", &[]);
            runtime::send(descriptor, "symbolicTraits", &[]) as u32 & one != 0
        }
    })
}

fn command(view: Id, change: Change) {
    if may_format(view) {
        apply(view, &change);
    }
}

extern "C" fn toggle_bold(this: Id, _: Sel, _sender: Id) {
    command(this, Change::Trait(BOLD, !has_trait(this, BOLD)));
}

extern "C" fn toggle_italic(this: Id, _: Sel, _sender: Id) {
    command(this, Change::Trait(ITALIC, !has_trait(this, ITALIC)));
}

extern "C" fn toggle_underline(this: Id, _: Sel, _sender: Id) {
    let on = selected_runs(this)
        .iter()
        .all(|&run| collections::dictionary_named(run, "NSUnderline") != 0);
    command(this, Change::Line("NSUnderline", !on));
}

extern "C" fn bigger(this: Id, _: Sel, _sender: Id) {
    command(this, Change::SizeBy(SIZE_STEP));
}

extern "C" fn smaller(this: Id, _: Sel, _sender: Id) {
    command(this, Change::SizeBy(-SIZE_STEP));
}

extern "C" fn align_left(this: Id, _: Sel, _sender: Id) {
    command(this, Change::Alignment(0));
}

extern "C" fn align_center(this: Id, _: Sel, _sender: Id) {
    command(this, Change::Alignment(1));
}

extern "C" fn align_right(this: Id, _: Sel, _sender: Id) {
    command(this, Change::Alignment(2));
}

extern "C" fn align_justified(this: Id, _: Sel, _sender: Id) {
    command(this, Change::Alignment(3));
}

// ----- The panel's delegate -----

/// What a change value from the panel `controller` asks to be done.
pub(super) fn told_change(value: Id, controller: Id) -> Option<Change> {
    let kind = string::get(values::get(value, "changeType"));
    match kind.ends_with("UndefinedChange") {
        // A line-height step has no change type of its own.
        true => match values::get(value, "numberValue") {
            0 => None,
            number => {
                let up = ask::<f64>(number, "doubleValue") > 0.0;
                Some(Change::LineHeightBy(if up { LINE_STEP } else { -LINE_STEP }))
            }
        },
        false => change_of(value, controller),
    }
}

extern "C" fn did_change(this: Id, _: Sel, controller: Id, value: Id) {
    if let Some(change) = told_change(value, controller) {
        apply(this, &change);
        runtime::send(controller, "_shownTextChanged", &[]);
    }
}

/// A dictionary of attributes with a change made to it, autoreleased.
pub(super) fn converted(attributes: Id, change: &Change) -> Id {
    let class = runtime::class_named("NSMutableDictionary");
    let made = runtime::send(class, "dictionary", &[]);
    if attributes != 0 {
        runtime::send(made, "addEntriesFromDictionary:", &[attributes]);
    }
    if let Change::Attributes(more) = change {
        runtime::send(made, "addEntriesFromDictionary:", &[*more]);
    } else if let Some((key, value)) = new_value(made, change) {
        set_in(made, key, value);
    } else {
        let old = collections::dictionary_named(made, "NSParagraphStyle");
        set_in(made, "NSParagraphStyle", paragraph_with(old, change));
    }
    made
}

/// A copy of a paragraph style, or a new one, with the change made; autoreleased.
fn paragraph_with(old: Id, change: &Change) -> Id {
    let made = match old {
        0 => new_object("NSMutableParagraphStyle"),
        old => runtime::send(old, "mutableCopy", &[]),
    };
    change_paragraph(made, change);
    counted::autorelease(made)
}
