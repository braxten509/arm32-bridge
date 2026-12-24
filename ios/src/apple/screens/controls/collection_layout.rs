//! Flow-layout geometry, cell reuse pools, nib registrations, and `UICollectionViewLayoutAttributes`.
//!
//! Used by `super::collections` so `collections.rs` stays well under the file line limit while
//! providing real grid frame layout, `contentSize` updates, cell recycling, hit testing, and
//! layout-attribute objects.
//!
//! Uses `super::helpers`, `core_data::{collections, string}`, `graphics::geometry`,
//! `shared::{counted, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: default metrics and state tables, `register_attributes`, flow-layout
//! calculation, cell/nib pool helpers, and `UICollectionViewLayoutAttributes` methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::helpers::{
    frame_of, get_float, get_id, insets_property, new_object, pair_property, set_float, set_frame, tell, Insets,
    OBJECT_INSTANCE_SIZE,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_held};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const DEFAULT_ITEM_SIDE: f64 = 50.0;
pub(super) const DEFAULT_FLOW_SPACING: f64 = 10.0;
const ELEMENT_CATEGORY_CELL: usize = 0;
const ELEMENT_CATEGORY_SUPPLEMENTARY: usize = 1;
const FLOW_HORIZONTAL: isize = 1;

#[derive(Clone, Default)]
pub(super) struct CollectionState {
    pub(super) item_frames: Vec<((isize, isize), Rect)>,
    pub(super) header_frames: HashMap<isize, Rect>,
    pub(super) footer_frames: HashMap<isize, Rect>,
    pub(super) visible_cells: Vec<((isize, isize), Id)>,
    pub(super) reuse_pool: HashMap<String, Vec<Id>>,
    pub(super) registered_nibs: HashMap<String, Id>,
    pub(super) content_size: Size,
}

static COLLECTION_STATES: Mutex<Option<HashMap<Id, CollectionState>>> = Mutex::new(None);

/// Registers `UICollectionViewLayout`, `UICollectionViewFlowLayout`, and `UICollectionViewLayoutAttributes`.
pub(super) fn register_layout_classes(invalidate: usize, attributes_for_item: usize) {
    let layout = define_class("UICollectionViewLayout", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        layout,
        &[
            ("collectionView", layout_collection_view as usize),
            ("invalidateLayout", invalidate),
            ("collectionViewContentSize", layout_content_size as usize),
            ("layoutAttributesForItemAtIndexPath:", attributes_for_item),
            ("layoutAttributesForElementsInRect:", layout_attributes_in_rect as usize),
        ],
    );
    let _ = layout_set_collection_view_unused;
    let flow = define_class(
        "UICollectionViewFlowLayout",
        "UICollectionViewLayout",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        flow,
        &[
            ("itemSize", flow_item_size as usize),
            ("setItemSize:", flow_set_item_size as usize),
            ("estimatedItemSize", flow_estimated_size as usize),
            ("setEstimatedItemSize:", flow_set_estimated_size as usize),
            ("headerReferenceSize", flow_header_size as usize),
            ("setHeaderReferenceSize:", flow_set_header_size as usize),
            ("footerReferenceSize", flow_footer_size as usize),
            ("setFooterReferenceSize:", flow_set_footer_size as usize),
            ("sectionInset", flow_section_inset as usize),
            ("setSectionInset:", flow_set_section_inset as usize),
            ("minimumLineSpacing", flow_line_spacing as usize),
            ("setMinimumLineSpacing:", flow_set_line_spacing as usize),
            ("minimumInteritemSpacing", flow_item_spacing as usize),
            ("setMinimumInteritemSpacing:", flow_set_item_spacing as usize),
            ("scrollDirection", flow_direction as usize),
            ("setScrollDirection:", flow_set_direction as usize),
        ],
    );
    let _ = flow_item_size_raw;
    register_attributes();
}

/// Registers the `UICollectionViewLayoutAttributes` class and its standard accessors.
pub(super) fn register_attributes() {
    let class = define_class("UICollectionViewLayoutAttributes", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("layoutAttributesForCellWithIndexPath:", attributes_for_cell as usize),
            (
                "layoutAttributesForSupplementaryViewOfKind:withIndexPath:",
                attributes_for_supplementary as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("frame", attributes_frame as usize),
            ("setFrame:", attributes_set_frame as usize),
            ("center", attributes_center as usize),
            ("setCenter:", attributes_set_center as usize),
            ("size", attributes_size as usize),
            ("setSize:", attributes_set_size as usize),
            ("alpha", attributes_alpha as usize),
            ("setAlpha:", attributes_set_alpha as usize),
            ("zIndex", attributes_z_index as usize),
            ("setZIndex:", attributes_set_z_index as usize),
            ("isHidden", attributes_hidden as usize),
            ("setHidden:", attributes_set_hidden as usize),
            ("indexPath", attributes_index_path as usize),
            ("setIndexPath:", attributes_set_index_path as usize),
            ("representedElementCategory", attributes_category as usize),
            ("representedElementKind", attributes_kind as usize),
            ("copyWithZone:", attributes_copy as usize),
        ],
    );
}

/// Runs `action` with mutable access to `collection`'s stored layout and cell pool state.
pub(super) fn with_state<R>(collection: Id, action: impl FnOnce(&mut CollectionState) -> R) -> R {
    let mut guard = COLLECTION_STATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.get_or_insert_with(HashMap::new).entry(collection).or_default();
    action(entry)
}

/// Builds an `NSIndexPath` for `(section, item)`.
pub(super) fn make_index_path(section: isize, item: isize) -> Id {
    let class = runtime::class_named("NSIndexPath");
    if runtime::responds(class, "indexPathForItem:inSection:") {
        runtime::send(class, "indexPathForItem:inSection:", &[item as usize, section as usize])
    } else {
        runtime::send(class, "indexPathForRow:inSection:", &[item as usize, section as usize])
    }
}

/// Extracts `(section, item)` from an `NSIndexPath`.
pub(super) fn split_index_path(path: Id) -> Option<(isize, isize)> {
    if path == 0 {
        return None;
    }
    let section = runtime::send(path, "section", &[]) as isize;
    let item = if runtime::responds(path, "item") {
        runtime::send(path, "item", &[]) as isize
    } else {
        runtime::send(path, "row", &[]) as isize
    };
    Some((section, item))
}

/// Reads a `Size` pair from a flow layout object, falling back to `default`.
pub(super) fn flow_size(layout: Id, width_key: &'static str, height_key: &'static str, default: Size) -> Size {
    if layout == 0 {
        return default;
    }
    Size {
        width: get_float(layout, width_key, default.width),
        height: get_float(layout, height_key, default.height),
    }
}

/// Instantiates the first view from a registered `UINib`, if one was registered under `key`.
pub(super) fn instantiate_nib_view(collection: Id, key: &str) -> Id {
    let nib = with_state(collection, |state| state.registered_nibs.get(key).copied()).unwrap_or(0);
    if nib == 0 {
        return 0;
    }
    let list = runtime::send(nib, "instantiateWithOwner:options:", &[0, 0]);
    collections::array_items(list).into_iter().next().unwrap_or(0)
}

/// Pops a previously recycled view from `collection`'s reuse pool and invokes `-prepareForReuse`.
pub(super) fn pop_reusable(collection: Id, key: &str, size: Size) -> Id {
    let recycled = with_state(collection, |state| state.reuse_pool.get_mut(key).and_then(Vec::pop)).unwrap_or(0);
    if recycled != 0 {
        runtime::send(recycled, "prepareForReuse", &[]);
        let current = frame_of(recycled);
        set_frame(
            recycled,
            Rect {
                origin: current.origin,
                size,
            },
        );
    }
    recycled
}

/// Stores a cell in the reuse pool under `cell:<identifier>` after detaching it from the view tree.
pub(super) fn recycle_cells(collection: Id) {
    let previous = with_state(collection, |state| std::mem::take(&mut state.visible_cells));
    for (_, cell) in previous {
        runtime::send(cell, "removeFromSuperview", &[]);
        let identifier = get_id(cell, "reuseIdentifier");
        if identifier != 0 {
            let key = format!("cell:{}", string::get(identifier));
            with_state(collection, |state| {
                state.reuse_pool.entry(key).or_default().push(cell);
            });
        }
    }
}

/// Builds a `UICollectionViewLayoutAttributes` object with `frame` for cell `(section, item)`.
pub(super) fn make_cell_attributes(path: Id, frame: Rect) -> Id {
    let instance = attributes_for_cell(runtime::class_named("UICollectionViewLayoutAttributes"), 0, path);
    write_rect(instance, frame);
    instance
}

/// Builds a `UICollectionViewLayoutAttributes` object for a supplementary view at `path`.
pub(super) fn make_supplementary_attributes(kind: Id, path: Id, frame: Rect) -> Id {
    let instance =
        attributes_for_supplementary(runtime::class_named("UICollectionViewLayoutAttributes"), 0, kind, path);
    write_rect(instance, frame);
    instance
}

/// Computes grid item/header/footer frames and total `contentSize` for `collection`.
pub(super) fn compute_flow_layout(
    collection: Id,
    section_counts: &[isize],
) -> (
    Vec<((isize, isize), Rect)>,
    HashMap<isize, Rect>,
    HashMap<isize, Rect>,
    Size,
) {
    let layout = get_id(collection, "collectionViewLayout");
    let bounds = frame_of(collection).size;
    let default_item = flow_size(
        layout,
        "itemSize.w",
        "itemSize.h",
        Size {
            width: DEFAULT_ITEM_SIDE,
            height: DEFAULT_ITEM_SIDE,
        },
    );
    let header_size = flow_size(layout, "headerSize.w", "headerSize.h", Size::default());
    let footer_size = flow_size(layout, "footerSize.w", "footerSize.h", Size::default());
    let line_spacing = if layout == 0 {
        DEFAULT_FLOW_SPACING
    } else {
        get_float(layout, "minimumLineSpacing", DEFAULT_FLOW_SPACING).max(0.0)
    };
    let item_spacing = if layout == 0 {
        DEFAULT_FLOW_SPACING
    } else {
        get_float(layout, "minimumInteritemSpacing", DEFAULT_FLOW_SPACING).max(0.0)
    };
    let inset = layout_insets(layout);
    let horizontal = layout != 0 && property_get(layout, "scrollDirection").unwrap_or(0) as isize == FLOW_HORIZONTAL;
    let delegate = get_id(collection, "delegate");

    let mut item_frames = Vec::new();
    let mut header_frames = HashMap::new();
    let mut footer_frames = HashMap::new();

    if horizontal {
        let content_height = (bounds.height - inset.top - inset.bottom).max(default_item.height.max(1.0));
        let mut cursor_x = 0.0;
        for (section_index, &count) in section_counts.iter().enumerate() {
            let section = section_index as isize;
            if header_size.width > 0.0 {
                header_frames.insert(section, Rect::new(cursor_x, 0.0, header_size.width, bounds.height));
                cursor_x += header_size.width;
            }
            cursor_x += inset.left;
            let mut cursor_y = inset.top;
            let mut column_width: f64 = 0.0;
            for item in 0..count.max(0) {
                let size = delegate_item_size(collection, layout, delegate, section, item, default_item);
                if cursor_y > inset.top && cursor_y + size.height > inset.top + content_height {
                    cursor_x += column_width + line_spacing;
                    cursor_y = inset.top;
                    column_width = 0.0;
                }
                item_frames.push(((section, item), Rect::new(cursor_x, cursor_y, size.width, size.height)));
                cursor_y += size.height + item_spacing;
                column_width = column_width.max(size.width);
            }
            if count > 0 {
                cursor_x += column_width;
            }
            cursor_x += inset.right;
            if footer_size.width > 0.0 {
                footer_frames.insert(section, Rect::new(cursor_x, 0.0, footer_size.width, bounds.height));
                cursor_x += footer_size.width;
            }
        }
        return (
            item_frames,
            header_frames,
            footer_frames,
            Size {
                width: cursor_x,
                height: bounds.height,
            },
        );
    }

    let content_width = (bounds.width - inset.left - inset.right).max(default_item.width.max(1.0));
    let mut cursor_y = 0.0;
    for (section_index, &count) in section_counts.iter().enumerate() {
        let section = section_index as isize;
        if header_size.height > 0.0 {
            header_frames.insert(section, Rect::new(0.0, cursor_y, bounds.width, header_size.height));
            cursor_y += header_size.height;
        }
        cursor_y += inset.top;
        let mut cursor_x = inset.left;
        let mut row_height: f64 = 0.0;
        for item in 0..count.max(0) {
            let size = delegate_item_size(collection, layout, delegate, section, item, default_item);
            if cursor_x > inset.left && cursor_x + size.width > inset.left + content_width {
                cursor_y += row_height + line_spacing;
                cursor_x = inset.left;
                row_height = 0.0;
            }
            item_frames.push(((section, item), Rect::new(cursor_x, cursor_y, size.width, size.height)));
            cursor_x += size.width + item_spacing;
            row_height = row_height.max(size.height);
        }
        if count > 0 {
            cursor_y += row_height;
        }
        cursor_y += inset.bottom;
        if footer_size.height > 0.0 {
            footer_frames.insert(section, Rect::new(0.0, cursor_y, bounds.width, footer_size.height));
            cursor_y += footer_size.height;
        }
    }
    (
        item_frames,
        header_frames,
        footer_frames,
        Size {
            width: bounds.width,
            height: cursor_y,
        },
    )
}

/// Queries `collectionView:layout:sizeForItemAtIndexPath:` when the delegate implements it.
fn delegate_item_size(collection: Id, layout: Id, delegate: Id, section: isize, item: isize, fallback: Size) -> Size {
    let selector_name = "collectionView:layout:sizeForItemAtIndexPath:";
    if delegate == 0 || !runtime::responds(delegate, selector_name) {
        return fallback;
    }
    let selector = runtime::sel(selector_name);
    let Some(imp) = runtime::imp_for(delegate, selector) else {
        return fallback;
    };
    let path = make_index_path(section, item);
    let function: extern "C" fn(Id, Sel, Id, Id, Id) -> Size = unsafe { std::mem::transmute(imp) };
    let chosen = function(delegate, selector, collection, layout, path);
    if chosen.width > 0.0 && chosen.height > 0.0 {
        chosen
    } else {
        fallback
    }
}

fn layout_insets(layout: Id) -> Insets {
    if layout == 0 {
        return Insets::default();
    }
    match property_get(layout, "sectionInset") {
        Some(pointer) => unsafe { *(pointer as *const Insets) },
        None => Insets::default(),
    }
}

/// Checks whether `point` hits inside `rect`.
pub(super) fn rect_contains(rect: Rect, point: Point) -> bool {
    point.x >= rect.origin.x
        && point.y >= rect.origin.y
        && point.x < rect.origin.x + rect.size.width
        && point.y < rect.origin.y + rect.size.height
}

/// Reads the delegate's optional boolean decision selector, defaulting to `true`.
pub(super) fn delegate_allows(collection: Id, selector: &str, path: Id) -> bool {
    let delegate = get_id(collection, "delegate");
    tell(delegate, selector, &[collection, path]).is_none_or(|answer| answer & 0xFF != 0)
}

fn read_rect(this: Id) -> Rect {
    Rect::new(
        get_float(this, "frame.x", 0.0),
        get_float(this, "frame.y", 0.0),
        get_float(this, "frame.w", 0.0),
        get_float(this, "frame.h", 0.0),
    )
}

fn write_rect(this: Id, rect: Rect) {
    set_float(this, "frame.x", rect.origin.x);
    set_float(this, "frame.y", rect.origin.y);
    set_float(this, "frame.w", rect.size.width);
    set_float(this, "frame.h", rect.size.height);
}

define_property!(attributes_alpha, attributes_set_alpha, "alpha", f64, 1.0);
define_property!(attributes_z_index, attributes_set_z_index, "zIndex", isize, 0);
define_property!(attributes_hidden, attributes_set_hidden, "hidden", bool, false);
define_property!(attributes_index_path, attributes_set_index_path, "indexPath", id, 0);
insets_property!(flow_section_inset, flow_set_section_inset, "sectionInset");
pair_property!(
    flow_item_size_raw,
    flow_set_item_size,
    Size,
    width,
    height,
    "itemSize.w",
    "itemSize.h"
);
pair_property!(
    flow_estimated_size,
    flow_set_estimated_size,
    Size,
    width,
    height,
    "estimatedSize.w",
    "estimatedSize.h"
);
pair_property!(
    flow_header_size,
    flow_set_header_size,
    Size,
    width,
    height,
    "headerSize.w",
    "headerSize.h"
);
pair_property!(
    flow_footer_size,
    flow_set_footer_size,
    Size,
    width,
    height,
    "footerSize.w",
    "footerSize.h"
);
define_property!(
    flow_line_spacing,
    flow_set_line_spacing,
    "minimumLineSpacing",
    f64,
    DEFAULT_FLOW_SPACING
);
define_property!(
    flow_item_spacing,
    flow_set_item_spacing,
    "minimumInteritemSpacing",
    f64,
    DEFAULT_FLOW_SPACING
);
define_property!(flow_direction, flow_set_direction, "scrollDirection", isize, 0);
define_property!(
    layout_collection_view,
    layout_set_collection_view_unused,
    "collectionView",
    id,
    0
);

extern "C" fn flow_item_size(this: Id, _: Sel) -> Size {
    flow_size(
        this,
        "itemSize.w",
        "itemSize.h",
        Size {
            width: DEFAULT_ITEM_SIDE,
            height: DEFAULT_ITEM_SIDE,
        },
    )
}

extern "C" fn layout_content_size(this: Id, _: Sel) -> Size {
    let collection = get_id(this, "collectionView");
    if collection == 0 {
        Size::default()
    } else {
        with_state(collection, |state| state.content_size)
    }
}

extern "C" fn layout_attributes_in_rect(this: Id, _: Sel, rect: Rect) -> Id {
    let collection = get_id(this, "collectionView");
    if collection == 0 {
        return collections::array_from(&[]);
    }
    let hits: Vec<((isize, isize), Rect)> = with_state(collection, |state| {
        state
            .item_frames
            .iter()
            .copied()
            .filter(|&(_, item_rect)| {
                item_rect.origin.x < rect.origin.x + rect.size.width
                    && item_rect.origin.x + item_rect.size.width > rect.origin.x
                    && item_rect.origin.y < rect.origin.y + rect.size.height
                    && item_rect.origin.y + item_rect.size.height > rect.origin.y
            })
            .collect()
    });
    let list: Vec<Id> = hits
        .into_iter()
        .map(|((section, item), item_rect)| make_cell_attributes(make_index_path(section, item), item_rect))
        .collect();
    collections::array_from(&list)
}

extern "C" fn attributes_for_cell(_: Class, _: Sel, path: Id) -> Id {
    let object = new_object("UICollectionViewLayoutAttributes");
    property_set_held(object, "indexPath", path);
    property_set(object, "category", ELEMENT_CATEGORY_CELL as u64);
    property_set(object, "alpha", 1.0_f64.to_bits());
    counted::autorelease(object)
}

extern "C" fn attributes_for_supplementary(_: Class, _: Sel, kind: Id, path: Id) -> Id {
    let object = new_object("UICollectionViewLayoutAttributes");
    property_set_held(object, "indexPath", path);
    property_set(object, "category", ELEMENT_CATEGORY_SUPPLEMENTARY as u64);
    property_set_held(object, "elementKind", kind);
    property_set(object, "alpha", 1.0_f64.to_bits());
    counted::autorelease(object)
}

extern "C" fn attributes_frame(this: Id, _: Sel) -> Rect {
    read_rect(this)
}

extern "C" fn attributes_set_frame(this: Id, _: Sel, frame: Rect) {
    write_rect(this, frame);
}

extern "C" fn attributes_center(this: Id, _: Sel) -> Point {
    let rect = read_rect(this);
    Point {
        x: rect.origin.x + rect.size.width * 0.5,
        y: rect.origin.y + rect.size.height * 0.5,
    }
}

extern "C" fn attributes_set_center(this: Id, _: Sel, center: Point) {
    let mut rect = read_rect(this);
    rect.origin.x = center.x - rect.size.width * 0.5;
    rect.origin.y = center.y - rect.size.height * 0.5;
    write_rect(this, rect);
}

extern "C" fn attributes_size(this: Id, _: Sel) -> Size {
    read_rect(this).size
}

extern "C" fn attributes_set_size(this: Id, _: Sel, size: Size) {
    let mut rect = read_rect(this);
    rect.size = size;
    write_rect(this, rect);
}

extern "C" fn attributes_category(this: Id, _: Sel) -> usize {
    property_get(this, "category").unwrap_or(ELEMENT_CATEGORY_CELL as u64) as usize
}

extern "C" fn attributes_kind(this: Id, _: Sel) -> Id {
    get_id(this, "elementKind")
}

extern "C" fn attributes_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let copy = new_object("UICollectionViewLayoutAttributes");
    write_rect(copy, read_rect(this));
    property_set(copy, "indexPath", get_id(this, "indexPath") as u64);
    property_set(copy, "category", attributes_category(this, 0) as u64);
    property_set(copy, "elementKind", get_id(this, "elementKind") as u64);
    set_float(copy, "alpha", get_float(this, "alpha", 1.0));
    property_set(copy, "zIndex", property_get(this, "zIndex").unwrap_or(0));
    property_set(copy, "hidden", property_get(this, "hidden").unwrap_or(0));
    copy
}
