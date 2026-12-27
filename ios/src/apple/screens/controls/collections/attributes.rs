//! `UICollectionViewLayoutAttributes`: where and how a layout wants one cell or other view of a collection view.
//!
//! Used by everything in `super`. Uses `super::calls`, `graphics::geometry`, `core_data::string`, `shared` and
//! `apple_objects::runtime`.
//!
//! The values live inside the object itself, as a layout makes one for every cell it shows. Memory starts as
//! zeros, so what does not start at zero is kept as its difference from the usual value.
//!
//! Main parts, in order: `Look`, `register`, making and copying, comparing and telling, the values, and what the
//! rest of the collection view reads and changes.

use super::calls::{is_turned, path_id, path_of, path_text, short_number, texts_equal};
use super::{Category, Element};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, Transform3D};
use crate::apple::graphics::layers::{affine_of, affine_to_3d, send_struct};
use crate::apple::screens::controls::helpers;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Where the values begin: after the object's class pointer.
const LOOK_OFFSET: usize = 8;
const INSTANCE_SIZE: usize = LOOK_OFFSET + std::mem::size_of::<Look>();

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(C)]
struct Look {
    center: Point,
    size: Size,
    /// How far the transform is from doing nothing.
    turn: [f64; 16],
    /// How far from opaque.
    clear: f64,
    depth: isize,
    path: Id,
    kind: Id,
    category: usize,
    hidden: bool,
    /// Whether the view may choose its own width and height; no part of how it looks.
    free: (bool, bool),
    /// Whether it lies in a part of a section that scrolls by itself.
    inner: bool,
}

pub(super) fn register() {
    let class = define_class("UICollectionViewLayoutAttributes", "NSObject", INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("layoutAttributesForCellWithIndexPath:", for_cell as usize),
            (
                "layoutAttributesForSupplementaryViewOfKind:withIndexPath:",
                for_supplementary as usize,
            ),
            (
                "layoutAttributesForDecorationViewOfKind:withIndexPath:",
                for_decoration as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("copyWithZone:", copy as usize),
            ("dealloc", dealloc as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
            ("frame", frame as usize),
            ("setFrame:", set_frame as usize),
            ("bounds", bounds as usize),
            ("setBounds:", set_bounds as usize),
            ("center", center as usize),
            ("setCenter:", set_center as usize),
            ("size", size as usize),
            ("setSize:", set_size as usize),
            ("transform", transform as usize),
            ("setTransform:", set_transform as usize),
            ("transform3D", transform_deep as usize),
            ("setTransform3D:", set_transform_deep as usize),
            ("alpha", alpha as usize),
            ("setAlpha:", set_alpha as usize),
            ("zIndex", depth as usize),
            ("setZIndex:", set_depth as usize),
            ("isHidden", is_hidden as usize),
            ("setHidden:", set_hidden as usize),
            ("indexPath", index_path as usize),
            ("setIndexPath:", set_index_path as usize),
            ("representedElementCategory", category as usize),
            ("representedElementKind", kind as usize),
        ],
    );
}

fn look<'object>(this: Id) -> &'object mut Look {
    // Each object is told apart by its own memory, and only the main thread lays out views.
    unsafe { &mut *((this + LOOK_OFFSET) as *mut Look) }
}

// ----- Making and copying -----

fn made(class: Class, category: Category, kind: Id, path: Id) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let look = look(made);
    look.category = category as usize;
    look.kind = counted::retain(kind);
    look.path = counted::retain(path);
    counted::autorelease(made)
}

extern "C" fn for_cell(class: Class, _: Sel, path: Id) -> Id {
    made(class, Category::Cell, 0, path)
}

extern "C" fn for_supplementary(class: Class, _: Sel, kind: Id, path: Id) -> Id {
    made(class, Category::Supplementary, kind, path)
}

extern "C" fn for_decoration(class: Class, _: Sel, kind: Id, path: Id) -> Id {
    made(class, Category::Decoration, kind, path)
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let made = runtime::alloc_instance(class);
    let old = *look(this);
    counted::retain(old.kind);
    counted::retain(old.path);
    *look(made) = old;
    made
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    let look = look(this);
    counted::release(std::mem::take(&mut look.kind));
    counted::release(std::mem::take(&mut look.path));
    helpers::object_dealloc(this, selector);
}

// ----- Comparing and telling -----

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other || (is_attributes(other) && same(this, other))
}

fn is_attributes(object: Id) -> bool {
    object != 0 && runtime::is_kind_of(object, runtime::class_named("UICollectionViewLayoutAttributes"))
}

fn same(first: Id, second: Id) -> bool {
    let (first, second) = (*look(first), *look(second));
    let alike = |look: Look| Look {
        path: 0,
        kind: 0,
        free: (false, false),
        inner: false,
        ..look
    };
    alike(first) == alike(second) && texts_equal(first.kind, second.kind) && path_of(first.path) == path_of(second.path)
}

/// Whether a view would look the same with either; a program's own class may know more than ours.
pub(super) fn equal(first: Id, second: Id) -> bool {
    first == second || (first != 0 && second != 0 && runtime::send(first, "isEqual:", &[second]) & 0xFF != 0)
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let path = path_of(look(this).path);
    path.iter().fold(path.len(), |sum, part| sum.wrapping_mul(31) ^ part)
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let look = *look(this);
    let class = {
        let state = runtime::lock();
        state.class_name(state.class_of(this))
    };
    let frame = frame_of(this);
    let mut text = format!("<{class}: {this:#x}; index path: ({})", path_text(look.path, "-"));
    if look.kind != 0 {
        text += &format!("; element kind: ({})", string::get(look.kind));
    }
    let Rect { origin, size } = frame;
    let [left, top, wide, high] = [origin.x, origin.y, size.width, size.height].map(short_number);
    text += &format!("; frame = ({left} {top}; {wide} {high})");
    if look.clear != 0.0 {
        text += &format!("; alpha = {}", short_number(1.0 - look.clear));
    }
    if look.hidden {
        text += "; hidden = YES";
    }
    if look.depth != 0 {
        text += &format!("; zIndex = {}", look.depth);
    }
    string::hand_out(&(text + ">"))
}

// ----- The values -----

/// The transform with what it does when it does nothing taken away, or put back with 1 for `sign`.
fn beyond_usual(matrix: &[f64; 16], sign: f64) -> [f64; 16] {
    std::array::from_fn(|place| matrix[place] + if place % 5 == 0 { sign } else { 0.0 })
}

fn whole_turn(turn: &[f64; 16]) -> Transform3D {
    Transform3D(beyond_usual(turn, 1.0))
}

/// The box around the turned view.
extern "C" fn frame(this: Id, _: Sel) -> Rect {
    let Look { center, size, turn, .. } = *look(this);
    let flat = affine_of(whole_turn(&turn));
    let wide = flat.a.abs() * size.width + flat.c.abs() * size.height;
    let high = flat.b.abs() * size.width + flat.d.abs() * size.height;
    Rect::new(
        center.x + flat.tx - wide / 2.0,
        center.y + flat.ty - high / 2.0,
        wide,
        high,
    )
}

extern "C" fn set_frame(this: Id, _: Sel, frame: Rect) {
    let look = look(this);
    look.size = frame.size;
    look.center = Point {
        x: frame.origin.x + frame.size.width / 2.0,
        y: frame.origin.y + frame.size.height / 2.0,
    };
}

extern "C" fn bounds(this: Id, _: Sel) -> Rect {
    Rect {
        origin: Point::default(),
        size: look(this).size,
    }
}

extern "C" fn set_bounds(this: Id, _: Sel, bounds: Rect) {
    look(this).size = bounds.size;
}

extern "C" fn center(this: Id, _: Sel) -> Point {
    look(this).center
}

extern "C" fn set_center(this: Id, _: Sel, center: Point) {
    look(this).center = center;
}

extern "C" fn size(this: Id, _: Sel) -> Size {
    look(this).size
}

extern "C" fn set_size(this: Id, _: Sel, size: Size) {
    look(this).size = size;
}

extern "C" fn transform(this: Id, _: Sel) -> Transform {
    affine_of(whole_turn(&look(this).turn))
}

extern "C" fn set_transform(this: Id, _: Sel, flat: Transform) {
    look(this).turn = beyond_usual(&affine_to_3d(flat).0, -1.0);
}

extern "C" fn transform_deep(this: Id, _: Sel) -> Transform3D {
    whole_turn(&look(this).turn)
}

extern "C" fn set_transform_deep(this: Id, _: Sel, whole: Transform3D) {
    look(this).turn = beyond_usual(&whole.0, -1.0);
}

extern "C" fn alpha(this: Id, _: Sel) -> f64 {
    1.0 - look(this).clear
}

extern "C" fn set_alpha(this: Id, _: Sel, alpha: f64) {
    look(this).clear = 1.0 - alpha;
}

extern "C" fn depth(this: Id, _: Sel) -> isize {
    look(this).depth
}

extern "C" fn set_depth(this: Id, _: Sel, depth: isize) {
    look(this).depth = depth;
}

extern "C" fn is_hidden(this: Id, _: Sel) -> bool {
    look(this).hidden
}

extern "C" fn set_hidden(this: Id, _: Sel, hidden: bool) {
    look(this).hidden = hidden;
}

extern "C" fn index_path(this: Id, _: Sel) -> Id {
    look(this).path
}

extern "C" fn set_index_path(this: Id, _: Sel, path: Id) {
    counted::retain(path);
    counted::release(std::mem::replace(&mut look(this).path, path));
}

extern "C" fn category(this: Id, _: Sel) -> usize {
    look(this).category
}

extern "C" fn kind(this: Id, _: Sel) -> Id {
    look(this).kind
}

// ----- For the rest of the collection view -----

/// New attributes for one element, handed out autoreleased.
pub(super) fn new(class: Class, element: &Element, frame: Rect) -> Id {
    let kind = match element.category {
        Category::Cell => 0,
        _ => string::hand_out(&element.kind),
    };
    let made = made(class, element.category, kind, path_id(&element.path));
    set_frame(made, 0, frame);
    made
}

pub(super) fn frame_of(this: Id) -> Rect {
    ask(this, "frame")
}

/// Which element attributes are for.
pub(super) fn element_of(this: Id) -> Element {
    let look = *look(this);
    Element {
        category: Category::of(look.category),
        kind: match look.kind {
            0 => String::new(),
            kind => string::get(kind),
        },
        path: path_of(look.path),
    }
}

pub(super) fn hidden(this: Id) -> bool {
    look(this).hidden
}

/// A copy of its own that starts or ends an element's way: see-through, for another place if one is given.
pub(super) fn copied(this: Id, path: Option<&[usize]>, clear: bool) -> Id {
    if this == 0 {
        return 0;
    }
    let made = counted::autorelease(runtime::send(this, "copy", &[]));
    if let Some(path) = path {
        set_index_path(made, 0, path_id(path));
    }
    if clear {
        set_alpha(made, 0, 0.0);
    }
    made
}

pub(super) fn put_depth(this: Id, value: isize) {
    look(this).depth = value;
}

pub(super) fn put_inner(this: Id, inner: bool) {
    look(this).inner = inner;
}

pub(super) fn is_inner(this: Id) -> bool {
    look(this).inner
}

pub(super) fn put_hidden(this: Id, hidden: bool) {
    look(this).hidden = hidden;
}

/// Lets the view choose its own width or height.
pub(super) fn put_free(this: Id, wide: bool, high: bool) {
    look(this).free = (wide, high);
}

pub(super) fn free(this: Id) -> (bool, bool) {
    look(this).free
}

/// Moves attributes that stay the same otherwise.
pub(super) fn put_frame(this: Id, frame: Rect) {
    set_frame(this, 0, frame);
}

/// Gives a view all these attributes stand for, `shift` away as counted in the view that holds it.
pub(super) fn apply(this: Id, view: Id, shift: Point) {
    let Look {
        center,
        size,
        turn,
        clear,
        depth,
        hidden,
        ..
    } = *look(this);
    let center = Point {
        x: center.x + shift.x,
        y: center.y + shift.y,
    };
    if turn == [0.0; 16] && !is_turned(view) {
        let mut place = frame_of(this);
        place.origin.x += shift.x;
        place.origin.y += shift.y;
        if helpers::frame_of(view) != place {
            helpers::set_frame(view, place);
        }
    } else {
        send_struct(view, "setBounds:", Rect::new(0.0, 0.0, size.width, size.height));
        send_struct(view, "setCenter:", center);
        let whole = whole_turn(&turn);
        let flat = affine_of(whole);
        match affine_to_3d(flat) == whole {
            true => send_struct(view, "setTransform:", flat),
            false => send_struct(view, "setTransform3D:", whole),
        }
    }
    send_struct(view, "setAlpha:", 1.0 - clear);
    runtime::send(view, "setHidden:", &[usize::from(hidden)]);
    let layer = runtime::send(view, "layer", &[]);
    send_struct(layer, "setZPosition:", depth as f64);
}
