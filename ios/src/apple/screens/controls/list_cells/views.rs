//! What shows the accessories of a list cell: symbols, buttons, a label, a menu button, a handle to drag.
//!
//! Used by `super::{register, cell}`. Uses `super::accessories`, `controls::{diffable, helpers}`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `Made`, `make`, one view for each kind, and what a finger on them does.

use super::accessories::{Kind, STANDARD_WIDTH};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{
    frame_of, get_flag, get_float, get_id, new_view_named, reads_leftwards, set_frame, view_class,
};
use crate::apple::screens::controls::{diffable, swipe_actions};
use crate::apple::screens::views::screen_points;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const CLASS: &str = "_UICellAccessoryButton";
const DISCLOSURE: &str = "_UICollectionViewListAccessoryDisclosure";
const CONTROL: &str = "_UICollectionViewListAccessoryControl";
const CHECKMARK: &str = "_UICollectionViewListAccessoryCheckmark";
const REORDER: &str = "_UICollectionViewListCellReorderControl";
const ACCESSORY: &str = "accessory";
/// The cell, which holds the view, so the view does not hold it.
const CELL: &str = "accessoryCell";
/// How wide the room of an accessory usually is.
const ROOM: f64 = 24.0;
/// The same in a sidebar.
const SIDEBAR_ROOM: f64 = 28.0;
/// The button that opens the menu of a menu accessory.
const MENU_BUTTON: &str = "menuButton";
/// How much of it the view got.
const TAKEN: &str = "accessoryRoom";
/// The same for the arrow of a disclosure.
const ARROW_ROOM: f64 = 14.0;
/// How large the place for a finger on an arrow that opens a row is.
const FINGER: f64 = 44.0;
/// Between two accessories at the trailing side.
pub(super) const BETWEEN: f64 = 8.0;
const TEXT_POINTS: f64 = 17.0;
/// `UIImageSymbolScaleSmall`, `…Medium` and `…Large`.
const SMALL: usize = 1;
const MEDIUM: usize = 2;
const LARGE: usize = 3;
/// `UIFontWeightRegular` and `UIFontWeightSemibold`
const REGULAR: f64 = 0.0;
const HEAVY: f64 = 0.3;

pub(super) fn register() {
    let class = view_class(CLASS, "UIControl");
    methods(
        class,
        &[
            ("sizeThatFits:", size_that_fits as usize),
            ("layoutSubviews", lay_out as usize),
            ("pointInside:withEvent:", holds_point as usize),
            ("touchesBegan:withEvent:", began as usize),
            ("touchesMoved:withEvent:", moved as usize),
            ("touchesEnded:withEvent:", ended as usize),
            ("touchesCancelled:withEvent:", cancelled as usize),
            ("_menuChanged", menu_changed as usize),
        ],
    );
    for name in [DISCLOSURE, CONTROL, CHECKMARK, REORDER] {
        view_class(name, CLASS);
    }
}

/// A view for an accessory and the room it takes.
#[derive(Clone, Copy, Debug)]
pub(super) struct Made {
    pub(super) view: Id,
    pub(super) size: Size,
    pub(super) room: f64,
    /// The room before it for an upright line.
    pub(super) line_room: f64,
    /// Whether it is as high as the row.
    pub(super) is_high: bool,
    /// Whether it lies on the lower one of two pixels when the middle is between them.
    pub(super) rounds_up: bool,
}

/// The view class for a kind of accessory.
fn class_for(kind: Kind) -> &'static str {
    match kind {
        Kind::Disclosure | Kind::Outline | Kind::PopUp => DISCLOSURE,
        Kind::Detail | Kind::Delete | Kind::Insert | Kind::Multiselect => CONTROL,
        Kind::Checkmark => CHECKMARK,
        Kind::Reorder => REORDER,
        _ => CLASS,
    }
}

/// How a cell stands, as far as its accessories show it.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub(super) struct Marks {
    pub(super) is_chosen: bool,
    pub(super) is_open: bool,
    /// Whether another accessory stands before this one on the trailing side.
    pub(super) has_before: bool,
    pub(super) in_sidebar: bool,
}

// ----- Making -----

/// The view for an accessory of `cell`; the one from last time is used again if it is for an equal one.
pub(super) fn make(cell: Id, kind: Kind, accessory: Id, marks: Marks, old: &[Id]) -> Made {
    if kind == Kind::Custom {
        return custom(accessory, marks);
    }
    let same = |view: &&Id| {
        let shown = get_id(**view, ACCESSORY);
        shown != 0 && runtime::send(shown, "isEqual:", &[accessory]) as u8 != 0
    };
    let view = match old.iter().find(same) {
        Some(&view) => view,
        None => {
            let view = counted::autorelease(new_view_named(class_for(kind), Rect::default()));
            property_set(view, CELL, cell as u64);
            fill(view, kind, accessory);
            view
        }
    };
    property_set_object(view, ACCESSORY, accessory);
    show_marks(view, kind, accessory, marks);
    let natural: Size = natural(view);
    let size = match kind {
        Kind::Disclosure | Kind::PopUp => Size {
            width: ARROW_ROOM,
            height: ARROW_ROOM,
        },
        Kind::Outline => Size {
            width: FINGER,
            height: FINGER,
        },
        _ => natural,
    };
    let usual = match kind {
        Kind::Disclosure | Kind::Outline | Kind::PopUp => ARROW_ROOM,
        _ => natural.width,
    };
    let line_room = if kind == Kind::Reorder && has_line(accessory, marks) {
        BETWEEN + line_width()
    } else {
        0.0
    };
    let room = room_for(accessory, usual, marks);
    property_set(view, TAKEN, room.to_bits());
    Made {
        view,
        size,
        room,
        line_room,
        is_high: kind == Kind::Reorder,
        rounds_up: matches!(kind, Kind::Disclosure | Kind::PopUp),
    }
}

/// How much room an accessory gets: what the program asked for, the standard, or its own width.
fn room_for(accessory: Id, usual: f64, marks: Marks) -> f64 {
    match ask::<f64>(accessory, "reservedLayoutWidth") {
        0.0 => usual,
        STANDARD_WIDTH if marks.in_sidebar => SIDEBAR_ROOM,
        STANDARD_WIDTH => ROOM,
        own => own,
    }
}

fn line_width() -> f64 {
    1.0 / screen_points().2.max(1.0)
}

/// Whether an upright line stands before the handle to drag.
fn has_line(accessory: Id, marks: Marks) -> bool {
    marks.has_before && get_flag(accessory, "showsVerticalSeparator", true)
}

fn custom(accessory: Id, marks: Marks) -> Made {
    let view = get_id(accessory, "customView");
    let own = frame_of(view).size;
    let size = if get_flag(accessory, "maintainsFixedSize", false) || own.width > 0.0 {
        own
    } else {
        ask(view, "intrinsicContentSize")
    };
    Made {
        view,
        size,
        room: room_for(accessory, size.width, marks),
        line_room: 0.0,
        is_high: false,
        rounds_up: true,
    }
}

fn color(name: &str) -> Id {
    runtime::send(runtime::class_named("UIColor"), name, &[])
}

fn symbol(name: &str, points: f64, weight: f64, scale: usize) -> Id {
    let class = runtime::class_named("UIImageSymbolConfiguration");
    let selector = runtime::sel("configurationWithPointSize:weight:scale:");
    // `UIImageSymbolWeight` counts from 1 for ultra light; 4 is regular and 6 semibold.
    let weight: usize = if weight > REGULAR { 6 } else { 4 };
    let look = match runtime::imp_for(class, selector) {
        Some(function) => {
            let make: extern "C" fn(Id, Sel, f64, usize, usize) -> Id = unsafe { std::mem::transmute(function) };
            make(class, selector, points, weight, scale)
        }
        None => 0,
    };
    let message = "systemImageNamed:withConfiguration:";
    let name = string::hand_out(name);
    runtime::send(runtime::class_named("UIImage"), message, &[name, look])
}

fn add(view: Id, inner: Id) {
    property_set_object(view, "shown", inner);
    runtime::send(inner, "setUserInteractionEnabled:", &[0]);
    runtime::send(view, "addSubview:", &[inner]);
}

fn put_symbol(view: Id, image: Id, tint: Id) {
    if get_id(view, "shown") == 0 {
        let picture = new_view_named("UIImageView", Rect::default());
        add(view, picture);
        counted::release(picture);
    }
    let picture = get_id(view, "shown");
    runtime::send(picture, "setImage:", &[image]);
    runtime::send(picture, "setTintColor:", &[tint]);
}

/// The symbol, its size, weight and scale, and the color of each kind that is only a symbol.
fn looks_of(kind: Kind) -> Option<(&'static str, f64, f64, usize, &'static str)> {
    Some(match kind {
        Kind::Disclosure => ("chevron.forward", TEXT_POINTS, HEAVY, SMALL, "tertiaryLabelColor"),
        Kind::Checkmark => ("checkmark", TEXT_POINTS, HEAVY, MEDIUM, ""),
        Kind::Detail => ("info.circle", TEXT_POINTS, REGULAR, LARGE, ""),
        Kind::Reorder => ("line.3.horizontal", TEXT_POINTS, REGULAR, LARGE, "tertiaryLabelColor"),
        Kind::Outline => ("chevron.forward", TEXT_POINTS, HEAVY, SMALL, ""),
        _ => return None,
    })
}

fn fill(view: Id, kind: Kind, accessory: Id) {
    let own = get_id(accessory, "tintColor");
    if let Some((name, points, weight, scale, tint)) = looks_of(kind) {
        let tint = match (own, tint) {
            (0, "") => 0,
            (0, name) => color(name),
            (own, _) => own,
        };
        put_symbol(view, symbol(name, points, weight, scale), tint);
        return;
    }
    match kind {
        Kind::Delete | Kind::Insert => {
            let (name, usual) = if kind == Kind::Delete {
                ("minus.circle.fill", "systemRedColor")
            } else {
                ("plus.circle.fill", "systemGreenColor")
            };
            let fill = match get_id(accessory, "backgroundColor") {
                0 => color(usual),
                own => own,
            };
            let front = if own == 0 { color("whiteColor") } else { own };
            put_two_colors(view, name, front, fill);
        }
        Kind::Label => {
            let label = new_view_named("UILabel", Rect::default());
            let font = match get_id(accessory, "font") {
                0 => {
                    let style = string::hand_out("UICTFontTextStyleBody");
                    runtime::send(runtime::class_named("UIFont"), "preferredFontForTextStyle:", &[style])
                }
                own => own,
            };
            runtime::send(label, "setFont:", &[font]);
            let follows = get_flag(accessory, "adjustsFontForContentSizeCategory", true);
            runtime::send(label, "setAdjustsFontForContentSizeCategory:", &[usize::from(follows)]);
            runtime::send(label, "setText:", &[get_id(accessory, "text")]);
            let color = if own == 0 { color("secondaryLabelColor") } else { own };
            runtime::send(label, "setTextColor:", &[color]);
            add(view, label);
            counted::release(label);
        }
        Kind::PopUp => fill_menu(view, accessory, own),
        _ => {}
    }
}

fn put_two_colors(view: Id, name: &str, front: Id, fill: Id) {
    let image = symbol(name, TEXT_POINTS, REGULAR, LARGE);
    let class = runtime::class_named("UIImageSymbolConfiguration");
    let colors = crate::apple::core_data::collections::array_autoreleased(&[front, fill]);
    let look = runtime::send(class, "configurationWithPaletteColors:", &[colors]);
    let colored = runtime::send(image, "imageByApplyingSymbolConfiguration:", &[look]);
    put_symbol(view, if colored == 0 { image } else { colored }, fill);
}

/// The mark of a menu, and the button that opens it.
fn fill_menu(view: Id, accessory: Id, tint: Id) {
    let class = runtime::class_named("UIButton");
    let button = runtime::send(class, "buttonWithType:", &[1]);
    let tint = if tint == 0 { color("secondaryLabelColor") } else { tint };
    // Only the mark shows; the title a button takes from the chosen element stays unseen.
    let unseen = color("clearColor");
    runtime::send(button, "setTintColor:", &[unseen]);
    runtime::send(button, "setTitleColor:forState:", &[unseen, 0]);
    runtime::send(button, "setMenu:", &[get_id(accessory, "menu")]);
    runtime::send(button, "setShowsMenuAsPrimaryAction:", &[1]);
    runtime::send(button, "setChangesSelectionAsPrimaryAction:", &[1]);
    /// `UIControlEventMenuActionTriggered`
    const CHOSEN: usize = 1 << 14;
    let target = [view, runtime::sel("_menuChanged"), CHOSEN];
    runtime::send(button, "addTarget:action:forControlEvents:", &target);
    put_symbol(view, symbol("chevron.up.chevron.down", TEXT_POINTS, HEAVY, SMALL), tint);
    property_set_object(view, MENU_BUTTON, button);
    runtime::send(view, "addSubview:", &[button]);
}

/// Where a finger opens the menu: the mark and what lies around it.
extern "C" fn holds_point(this: Id, _: Sel, point: Point, _event: Id) -> bool {
    let room = frame_of(this).size;
    let around = match get_id(this, MENU_BUTTON) {
        0 => 0.0,
        _ => (FINGER - room.width) / 2.0,
    };
    let within = |place: f64, length: f64| place >= -around && place < length + around;
    within(point.x, room.width) && within(point.y, room.height)
}

/// Shows whether the cell is chosen or open.
fn show_marks(view: Id, kind: Kind, accessory: Id, marks: Marks) {
    match kind {
        Kind::Multiselect if marks.is_chosen => {
            let fill = match get_id(accessory, "backgroundColor") {
                0 => runtime::send(view, "tintColor", &[]),
                own => own,
            };
            let front = match get_id(accessory, "tintColor") {
                0 => color("whiteColor"),
                own => own,
            };
            put_two_colors(view, "checkmark.circle.fill", front, fill);
        }
        Kind::Multiselect => {
            let image = symbol("circle", TEXT_POINTS, REGULAR, LARGE);
            put_symbol(view, image, color("tertiaryLabelColor"));
        }
        Kind::Outline => {
            let angle: f64 = if marks.is_open {
                std::f64::consts::FRAC_PI_2
            } else {
                0.0
            };
            let turn = crate::apple::graphics::geometry::Transform {
                a: angle.cos(),
                b: angle.sin(),
                c: -angle.sin(),
                d: angle.cos(),
                tx: 0.0,
                ty: 0.0,
            };
            send_struct(get_id(view, "shown"), "setTransform:", turn);
        }
        Kind::Reorder => {
            update_reorder_separator(view, has_line(accessory, marks));
        }
        _ => {}
    }
}

/// Shows or removes the thin upright separator drawn before a reorder mark when another accessory precedes it.
fn update_reorder_separator(view: Id, wants_line: bool) {
    const LINE_KEY: &str = "reorderSeparator";
    let existing = get_id(view, LINE_KEY);
    if !wants_line {
        if existing != 0 {
            runtime::send(existing, "removeFromSuperview", &[]);
            property_set_object(view, LINE_KEY, 0);
        }
        return;
    }
    if existing == 0 {
        let line = new_view_named("UIView", Rect::default());
        runtime::send(line, "setUserInteractionEnabled:", &[0]);
        runtime::send(line, "setBackgroundColor:", &[color("separatorColor")]);
        runtime::send(view, "addSubview:", &[line]);
        property_set_object(view, LINE_KEY, line);
        counted::release(line);
    }
    runtime::send(view, "setNeedsLayout", &[]);
}

fn natural(view: Id) -> Size {
    let shown = get_id(view, "shown");
    if shown == 0 {
        return Size::default();
    }
    let selector = runtime::sel("sizeThatFits:");
    let Some(function) = runtime::imp_for(shown, selector) else {
        return Size::default();
    };
    let fits: extern "C" fn(Id, Sel, Size) -> Size = unsafe { std::mem::transmute(function) };
    let room = Size {
        width: f64::MAX,
        height: f64::MAX,
    };
    fits(shown, selector, room)
}

extern "C" fn size_that_fits(this: Id, _: Sel, _room: Size) -> Size {
    natural(this)
}

/// The symbol lies in the middle; a turned one keeps its own size.
extern "C" fn lay_out(this: Id, _: Sel) {
    let shown = get_id(this, "shown");
    if shown == 0 {
        return;
    }
    let room = frame_of(this).size;
    let size = natural(this);
    let whole = Rect {
        size: Size {
            width: size.width.min(room.width),
            height: size.height,
        },
        ..Rect::default()
    };
    send_struct(shown, "setBounds:", whole);
    // It begins on a whole pixel.
    let scale = screen_points().2.max(1.0);
    let begin = |room: f64, own: f64| ((room - own) / 2.0 * scale + 0.5).floor() / scale;
    let middle = Point {
        x: begin(room.width, whole.size.width) + whole.size.width / 2.0,
        y: begin(room.height, whole.size.height) + whole.size.height / 2.0,
    };
    send_struct(shown, "setCenter:", middle);
    let button = get_id(this, MENU_BUTTON);
    if button != 0 {
        let around = (FINGER - room.width) / 2.0;
        set_frame(button, Rect::new(-around, (room.height - FINGER) / 2.0, FINGER, FINGER));
    }
    let line = get_id(this, "reorderSeparator");
    if line != 0 {
        let thickness = line_width();
        let slot = get_float(this, TAKEN, room.width);
        let before = BETWEEN + thickness + (slot - room.width) / 2.0;
        let left = if reads_leftwards(this) {
            room.width + before - thickness
        } else {
            -before
        };
        set_frame(line, Rect::new(left, 0.0, thickness, room.height));
    }
}

// ----- A finger -----

fn cell_of(this: Id) -> Id {
    property_get(this, CELL).unwrap_or(0) as Id
}

/// The collection view around the cell and the cell's path in it.
pub(super) fn place_of(cell: Id) -> Option<(Id, Id)> {
    let class = runtime::class_named("UICollectionView");
    let mut view = runtime::send(cell, "superview", &[]);
    while view != 0 && !runtime::is_kind_of(view, class) {
        view = runtime::send(view, "superview", &[]);
    }
    let path = if view == 0 {
        0
    } else {
        runtime::send(view, "indexPathForCell:", &[cell])
    };
    (path != 0).then_some((view, path))
}

fn kind_of(this: Id) -> Option<Kind> {
    match get_id(this, ACCESSORY) {
        0 => None,
        accessory => Kind::of(accessory),
    }
}

/// Where a finger is in the view the cell scrolls in.
fn finger(view: Id, touches: Id) -> Point {
    let touch = runtime::send(touches, "anyObject", &[]);
    let selector = runtime::sel("locationInView:");
    runtime::imp_for(touch, selector).map_or(Point::default(), |function| {
        let place: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(function) };
        place(touch, selector, view)
    })
}

/// Those that do something keep the finger; on the others it belongs to the cell.
fn passes_on(this: Id) -> bool {
    matches!(
        kind_of(this),
        Some(Kind::Disclosure | Kind::Checkmark | Kind::Label | Kind::Multiselect) | None
    )
}

fn pass_on(this: Id, name: &str, touches: Id, event: Id) {
    runtime::send(cell_of(this), name, &[touches, event]);
}

extern "C" fn began(this: Id, _: Sel, touches: Id, event: Id) {
    if passes_on(this) {
        return pass_on(this, "touchesBegan:withEvent:", touches, event);
    }
    if kind_of(this) == Some(Kind::Reorder) {
        if let Some((view, path)) = place_of(cell_of(this)) {
            runtime::send(view, "beginInteractiveMovementForItemAtIndexPath:", &[path]);
        }
        return;
    }
    send_struct(this, "setAlpha:", 0.4f64);
}

extern "C" fn moved(this: Id, _: Sel, touches: Id, event: Id) {
    if passes_on(this) {
        return pass_on(this, "touchesMoved:withEvent:", touches, event);
    }
    if let (Some(Kind::Reorder), Some((view, _))) = (kind_of(this), place_of(cell_of(this))) {
        let mut place = finger(view, touches);
        // The row moves up and down only.
        place.x = ask::<Point>(cell_of(this), "center").x;
        send_struct(view, "updateInteractiveMovementTargetPosition:", place);
    }
}

extern "C" fn cancelled(this: Id, _: Sel, touches: Id, event: Id) {
    if passes_on(this) {
        return pass_on(this, "touchesCancelled:withEvent:", touches, event);
    }
    if let (Some(Kind::Reorder), Some((view, _))) = (kind_of(this), place_of(cell_of(this))) {
        runtime::send(view, "cancelInteractiveMovement", &[]);
    }
    send_struct(this, "setAlpha:", 1.0f64);
}

extern "C" fn ended(this: Id, _: Sel, touches: Id, event: Id) {
    if passes_on(this) {
        return pass_on(this, "touchesEnded:withEvent:", touches, event);
    }
    send_struct(this, "setAlpha:", 1.0f64);
    let Some((view, path)) = place_of(cell_of(this)) else {
        return;
    };
    if kind_of(this) == Some(Kind::Reorder) {
        runtime::send(view, "endInteractiveMovement", &[]);
        return;
    }
    let block = get_id(get_id(this, ACCESSORY), "actionHandler");
    if block != 0 {
        unsafe { crate::apple_system::mach::call_block(block) };
        return;
    }
    match kind_of(this) {
        Some(Kind::Outline) => diffable::toggle(view, path),
        Some(Kind::Delete) => swipe_actions::open_trailing(view, path, cell_of(this)),
        _ => {}
    }
}

extern "C" fn menu_changed(this: Id, _: Sel) {
    let block = get_id(get_id(this, ACCESSORY), "selectedElementDidChangeHandler");
    if block != 0 {
        // SAFETY: a `void (^)(UIMenu *)`.
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
        invoke(block, runtime::send(get_id(this, MENU_BUTTON), "menu", &[]));
    }
    runtime::send(cell_of(this), "setNeedsLayout", &[]);
}
