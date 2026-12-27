//! `UICollectionViewFlowLayout`: items side by side in lines, with a head and a foot for each section.
//!
//! Used by `super::{register, layout}`. Uses `super::{flow_lines, attributes, calls, layout, showing, view}`,
//! `views::screen_points`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, what a game wants for each section, preparing, answers, new bounds, sizes that
//! cells choose, and the setters.

use std::collections::HashMap;
use std::sync::Mutex;

use super::calls::{bounds_of, method, path_of};
use super::flow_lines::{Flow, Piece, Sizes, Wishes};
use super::view::{delegate_of, insets_of};
use super::{attributes, layout, showing, Category, Element, FOOTER, HEADER};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::drag_and_drop::extra_rows;
use crate::apple::screens::controls::helpers::{get_flag, get_id, insets_property, Insets};
use crate::apple::screens::views::screen_points;
use crate::apple::shared::asking::ask;
use crate::apple::shared::described::Kind::{Flag, Pair, Real, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const FLOW: &str = "UICollectionViewFlowLayout";
/// How high above the cells heads and feet are.
const ABOVE_CELLS: isize = 10;
/// Side of an item nobody gave a size.
const USUAL_SIDE: f64 = 50.0;
/// `UICollectionViewFlowLayoutAutomaticSize`
pub(super) const AUTOMATIC: Size = Size {
    width: f64::MAX,
    height: f64::MAX,
};

const SETTINGS: &[Described] = &[Described {
    name: FLOW,
    parent: "UICollectionViewLayout",
    properties: &[
        ("minimumLineSpacing", Real(10.0)),
        ("minimumInteritemSpacing", Real(10.0)),
        ("itemSize", Pair("itemSize.h")),
        ("estimatedItemSize", Pair("estimatedItemSize.h")),
        ("headerReferenceSize", Pair("headerReferenceSize.h")),
        ("footerReferenceSize", Pair("footerReferenceSize.h")),
        ("scrollDirection", Whole(0)),
        ("sectionInsetReference", Whole(0)),
        ("sectionHeadersPinToVisibleBounds", Flag(false)),
        ("sectionFootersPinToVisibleBounds", Flag(false)),
    ],
    ..BARE
}];

/// What each flow layout worked out.
#[derive(Default)]
struct Known {
    wishes: Option<Vec<Wishes>>,
    /// Sizes that cells chose, by path.
    chosen: HashMap<Vec<usize>, Size>,
    flow: Flow,
}

static KNOWN: Mutex<Option<HashMap<Id, Known>>> = Mutex::new(None);

fn known<Answer>(layout: Id, action: impl FnOnce(&mut Known) -> Answer) -> Answer {
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(known.get_or_insert_with(HashMap::new).entry(layout).or_default())
}

pub(super) fn forget(layout: Id) {
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(known) = known.as_mut() {
        known.remove(&layout);
    }
}

pub(super) fn register() {
    describe(SETTINGS);
    let class = runtime::class_named(FLOW);
    class_methods(class, &[("invalidationContextClass", context_class as usize)]);
    methods(
        class,
        &[
            ("init", init as usize),
            ("sectionInset", section_inset as usize),
            ("setSectionInset:", set_section_inset as usize),
            ("prepareLayout", prepare as usize),
            ("invalidateLayoutWithContext:", invalidate_with as usize),
            ("collectionViewContentSize", content_size as usize),
            ("layoutAttributesForElementsInRect:", attributes_in as usize),
            ("layoutAttributesForItemAtIndexPath:", attributes_for_item as usize),
            (
                "layoutAttributesForSupplementaryViewOfKind:atIndexPath:",
                attributes_beside as usize,
            ),
            ("shouldInvalidateLayoutForBoundsChange:", changes_with as usize),
            ("invalidationContextForBoundsChange:", context_for_bounds as usize),
            (
                "shouldInvalidateLayoutForPreferredLayoutAttributes:withOriginalAttributes:",
                changes_with_size as usize,
            ),
        ],
    );
    register_setters(class);
}

fn setter(name: &str) -> String {
    let mut letters = name.chars();
    let first = letters.next().map(|first| first.to_ascii_uppercase());
    format!("set{}{}:", first.unwrap_or_default(), letters.as_str())
}

extern "C" fn context_class(_: Class, _: Sel) -> Class {
    runtime::class_named("UICollectionViewFlowLayoutInvalidationContext")
}

pub(super) fn is_flow(layout: Id) -> bool {
    runtime::is_kind_of(layout, runtime::class_named(FLOW))
}

// ----- What a game wants for each section -----

struct Asker {
    view: Id,
    layout: Id,
    delegate: Id,
}

impl Asker {
    fn responds(&self, message: &str) -> bool {
        self.delegate != 0 && runtime::send(self.delegate, "respondsToSelector:", &[runtime::sel(message)]) & 0xFF != 0
    }

    /// The delegate's answer for a section or an item, or the layout's own setting.
    fn ask<Answer: Copy + Default>(&self, message: &str, about: usize, setting: &str) -> Answer {
        let message = format!("collectionView:layout:{message}");
        if !self.responds(&message) {
            return ask(self.layout, setting);
        }
        type Asked<Answer> = extern "C" fn(Id, Sel, Id, Id, usize) -> Answer;
        method::<Asked<Answer>>(self.delegate, &message)
            .map(|(function, selector)| function(self.delegate, selector, self.view, self.layout, about))
            .unwrap_or_default()
    }

    fn sizes(&self, section: usize, count: usize) -> Sizes {
        let estimated: Size = ask(self.layout, "estimatedItemSize");
        let usual = match estimated {
            Size {
                width: 0.0,
                height: 0.0,
            }
            | AUTOMATIC => "itemSize",
            _ => "estimatedItemSize",
        };
        let message = "sizeForItemAtIndexPath:";
        let is_asked = self.responds(&format!("collectionView:layout:{message}"));
        let known_count = count - extra_rows::count(self.view, section).min(count);
        let size = |item: usize| -> Size {
            if known_count == 0 {
                return ask(self.layout, usual);
            }
            // A row only the list knows is as large as the one it stands before.
            let last = known_count.saturating_sub(1);
            let place = extra_rows::standing_at(self.view, (section, item));
            let (section, item) = place.unwrap_or_else(|row| (section, row.before.1.min(last)));
            let path = super::calls::path_id(&[section, item]);
            self.ask(message, path, usual)
        };
        let chosen = known(self.layout, |known| {
            let of_section = known.chosen.iter().filter(|(path, _)| path[0] == section);
            let chosen: HashMap<usize, Size> = of_section.map(|(path, size)| (path[1], *size)).collect();
            chosen
        });
        if !is_asked && chosen.is_empty() {
            return Sizes::Same(ask(self.layout, usual));
        }
        let each = |item: usize| chosen.get(&item).copied().unwrap_or_else(|| size(item));
        Sizes::Each((0..count).map(each).collect())
    }

    fn wishes(&self, section: usize, count: usize) -> Wishes {
        let along = |size: Size| {
            if is_sideways(self.layout) {
                size.width
            } else {
                size.height
            }
        };
        Wishes {
            count,
            sizes: self.sizes(section, count),
            inset: self.ask("insetForSectionAtIndex:", section, "sectionInset"),
            line_gap: self.ask("minimumLineSpacingForSectionAtIndex:", section, "minimumLineSpacing"),
            item_gap: self.ask(
                "minimumInteritemSpacingForSectionAtIndex:",
                section,
                "minimumInteritemSpacing",
            ),
            head: along(self.ask("referenceSizeForHeaderInSection:", section, "headerReferenceSize")),
            foot: along(self.ask("referenceSizeForFooterInSection:", section, "footerReferenceSize")),
        }
    }
}

fn is_sideways(layout: Id) -> bool {
    runtime::send(layout, "scrollDirection", &[]) == 1
}

// ----- A new one -----

extern "C" fn init(this: Id, _: Sel) -> Id {
    property_set(this, "itemSize", USUAL_SIDE.to_bits());
    property_set(this, "itemSize.h", USUAL_SIDE.to_bits());
    this
}

insets_property!(section_inset, keep_section_inset, "sectionInset");

extern "C" fn set_section_inset(this: Id, selector: Sel, inset: Insets) {
    if section_inset(this, 0) != inset {
        keep_section_inset(this, selector, inset);
        runtime::send(this, "invalidateLayout", &[]);
    }
}

// ----- Preparing -----

/// How much room the lines have: the view without its content insets.
fn room(view: Id) -> Size {
    let bounds = bounds_of(view).size;
    let inset = insets_of(view);
    Size {
        width: bounds.width - inset.left - inset.right,
        height: bounds.height - inset.top - inset.bottom,
    }
}

extern "C" fn prepare(this: Id, _: Sel) {
    let view = get_id(this, layout::VIEW);
    if view == 0 {
        return;
    }
    let counts = showing::counts(view);
    let old = known(this, |known| known.wishes.take());
    let fits = |old: &Vec<Wishes>| old.iter().map(|wish| wish.count).eq(counts.iter().copied());
    let wishes = old.filter(fits).unwrap_or_else(|| {
        let asker = Asker {
            view,
            layout: this,
            delegate: delegate_of(view),
        };
        let numbered = counts.iter().enumerate();
        numbered.map(|(section, &count)| asker.wishes(section, count)).collect()
    });
    let flow = Flow::new(is_sideways(this), room(view), screen_points().2, &wishes);
    known(this, |known| {
        known.wishes = Some(wishes);
        known.flow = flow;
    });
}

extern "C" fn invalidate_with(this: Id, selector: Sel, context: Id) {
    let says = |name: &str| runtime::send(context, name, &[]) & 0xFF != 0;
    let is_ours = runtime::responds(context, "invalidateFlowLayoutDelegateMetrics");
    if !is_ours || says("invalidateFlowLayoutDelegateMetrics") || layout::counts_are_old(context) {
        known(this, |known| known.wishes = None);
    }
    if layout::everything_is_old(context) {
        known(this, |known| known.chosen.clear());
    }
    let base = runtime::class_named("UICollectionViewLayout");
    let up = runtime::lock().lookup(base, selector);
    if let Some(up) = up {
        let up: extern "C" fn(Id, Sel, Id) = unsafe { std::mem::transmute(up) };
        up(this, selector, context);
    }
}

// ----- Answers -----

extern "C" fn content_size(this: Id, _: Sel) -> Size {
    known(this, |known| known.flow.size())
}

fn sticks(this: Id) -> (bool, bool) {
    (
        get_flag(this, "sectionHeadersPinToVisibleBounds", false),
        get_flag(this, "sectionFootersPinToVisibleBounds", false),
    )
}

/// What the player sees of the content, without what lies under bars.
fn seen(view: Id) -> Rect {
    let bounds = bounds_of(view);
    let inset = insets_of(view);
    Rect::new(
        bounds.origin.x + inset.left,
        bounds.origin.y + inset.top,
        bounds.size.width - inset.left - inset.right,
        bounds.size.height - inset.top - inset.bottom,
    )
}

/// The rectangle of a head or a foot now, which follows the scroll if the layout says so.
fn frame_now(this: Id, section: usize, piece: Piece) -> Option<Rect> {
    let (heads, feet) = sticks(this);
    let view = get_id(this, layout::VIEW);
    match piece {
        Piece::Head if heads && view != 0 => {
            let seen = seen(view);
            known(this, |known| known.flow.stuck_head(section, seen))
        }
        Piece::Foot if feet && view != 0 => {
            let seen = seen(view);
            known(this, |known| known.flow.stuck_foot(section, seen))
        }
        _ => known(this, |known| known.flow.frame(section, piece)),
    }
}

fn made(this: Id, section: usize, piece: Piece, frame: Rect) -> Id {
    let element = match piece {
        Piece::Item(item) => Element::cell(section, item),
        Piece::Head => Element::beside(Category::Supplementary, HEADER, vec![section, 0]),
        Piece::Foot => Element::beside(Category::Supplementary, FOOTER, vec![section, 0]),
    };
    let made = attributes::new(layout::attributes_class_of(this), &element, frame);
    match piece {
        Piece::Item(_) if is_estimated(this) => attributes::put_free(made, true, true),
        Piece::Item(_) => {}
        _ => attributes::put_depth(made, ABOVE_CELLS),
    }
    made
}

extern "C" fn attributes_in(this: Id, _: Sel, rect: Rect) -> Id {
    let (heads, feet) = sticks(this);
    let (mut pieces, sections) = known(this, |known| (known.flow.pieces_in(rect), known.flow.sections()));
    pieces.retain(|(_, piece, _)| !(heads && *piece == Piece::Head || feet && *piece == Piece::Foot));
    for (follows, piece) in [(heads, Piece::Head), (feet, Piece::Foot)] {
        for section in (0..sections).filter(|_| follows) {
            let frame = frame_now(this, section, piece);
            let is_there = |frame: &Rect| frame.size.width > 0.0 && frame.size.height > 0.0;
            if let Some(frame) = frame.filter(|frame| is_there(frame) && super::calls::meets(*frame, rect)) {
                pieces.push((section, piece, frame));
            }
        }
    }
    let list: Vec<Id> = pieces
        .into_iter()
        .map(|(section, piece, frame)| made(this, section, piece, frame))
        .collect();
    collections::array_autoreleased(&list)
}

extern "C" fn attributes_for_item(this: Id, _: Sel, path: Id) -> Id {
    let [section, item] = path_of(path)[..] else {
        return 0;
    };
    let piece = Piece::Item(item);
    known(this, |known| known.flow.frame(section, piece)).map_or(0, |frame| made(this, section, piece, frame))
}

extern "C" fn attributes_beside(this: Id, _: Sel, kind: Id, path: Id) -> Id {
    let piece = match string::get(kind).as_str() {
        HEADER => Piece::Head,
        FOOTER => Piece::Foot,
        _ => return 0,
    };
    let Some(&section) = path_of(path).first() else {
        return 0;
    };
    frame_now(this, section, piece).map_or(0, |frame| made(this, section, piece, frame))
}

// ----- New bounds -----

/// Lines break elsewhere in a view of another width; heads that follow the scroll move with it.
extern "C" fn changes_with(this: Id, _: Sel, bounds: Rect) -> bool {
    let view = get_id(this, layout::VIEW);
    if view == 0 {
        return false;
    }
    let old = bounds_of(view);
    let across = match is_sideways(this) {
        true => old.size.height != bounds.size.height,
        false => old.size.width != bounds.size.width,
    };
    let (heads, feet) = sticks(this);
    across || (heads || feet) && old != bounds
}

/// The sizes a game gave stay as they are.
extern "C" fn context_for_bounds(this: Id, _: Sel, _bounds: Rect) -> Id {
    let context = layout::new_context(this);
    if runtime::responds(context, "setInvalidateFlowLayoutDelegateMetrics:") {
        runtime::send(context, "setInvalidateFlowLayoutDelegateMetrics:", &[0]);
    }
    context
}

// ----- Sizes that cells choose -----

fn is_estimated(layout: Id) -> bool {
    let size: Size = ask(layout, "estimatedItemSize");
    size.width != 0.0 || size.height != 0.0
}

/// Whether a layout of ours cares for the size the view of these attributes would like; `None` for a game's own.
pub(super) fn asks_for_size(layout: Id, made: Id) -> Option<bool> {
    if is_flow(layout) || super::compositional::is_ours(layout) {
        return Some(attributes::free(made) != (false, false));
    }
    None
}

extern "C" fn changes_with_size(this: Id, _: Sel, preferred: Id, original: Id) -> bool {
    if !is_estimated(this) {
        return false;
    }
    let element = attributes::element_of(original);
    let (new, old): (Size, Size) = (ask(preferred, "size"), ask(original, "size"));
    if element.category != Category::Cell || new == old {
        return false;
    }
    known(this, |known| {
        known.chosen.insert(element.path.clone(), new);
        known.wishes = None;
    });
    true
}

/// After a change of items the sizes that cells chose belong to other paths.
pub(super) fn move_sizes(this: Id, after: &dyn Fn(&Element) -> Option<Element>) {
    known(this, |known| {
        let old = std::mem::take(&mut known.chosen).into_iter();
        let moved =
            old.filter_map(|(path, size)| Some((after(&Element::beside(Category::Cell, "", path))?.path, size)));
        known.chosen = moved.collect();
    });
}

// ----- Every setting makes the layout old -----

/// What the table's own setters do, by selector.
static SETTERS: std::sync::OnceLock<HashMap<Sel, usize>> = std::sync::OnceLock::new();

fn register_setters(class: Class) {
    let kept = SETTINGS[0].properties.iter().map(|(name, _)| {
        let selector = runtime::sel(&setter(name));
        let found = runtime::lock().lookup(class, selector);
        (selector, found.expect("a described setter"))
    });
    SETTERS.get_or_init(|| kept.collect());
    for (name, kind) in SETTINGS[0].properties {
        let set = match kind {
            Pair(_) => set_size as usize,
            Real(_) => set_real as usize,
            _ => set_whole as usize,
        };
        methods(class, &[(setter(name).as_str(), set)]);
    }
}

fn keep<Value: Copy>(this: Id, selector: Sel, value: Value) {
    let Some(&function) = SETTERS.get().and_then(|setters| setters.get(&selector)) else {
        return;
    };
    let function: extern "C" fn(Id, Sel, Value) = unsafe { std::mem::transmute(function) };
    function(this, selector, value);
}

extern "C" fn set_size(this: Id, selector: Sel, size: Size) {
    keep(this, selector, size);
    runtime::send(this, "invalidateLayout", &[]);
}

extern "C" fn set_real(this: Id, selector: Sel, value: f64) {
    keep(this, selector, value);
    runtime::send(this, "invalidateLayout", &[]);
}

extern "C" fn set_whole(this: Id, selector: Sel, value: usize) {
    keep(this, selector, value);
    runtime::send(this, "invalidateLayout", &[]);
}
