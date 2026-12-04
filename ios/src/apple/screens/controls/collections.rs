//! `UICollectionView`, controller, reusable/cell views, and flow layout stand-ins.
//!
//! Used by `super::register` during UIKit control setup so games using collection views can
//! register/dequeue cells, query selection and sections, run batch updates, and read layout metrics.
//!
//! Uses `super::{control, helpers, labels, scroll, tables}`, `core_data::{collections, string}`,
//! `graphics::geometry`, `shared::{object, properties, stubs}`, `apple_objects::runtime`,
//! `apple_system::mach`, and `loader::symbols`.
//!
//! Main parts, in order: default item/spacing constants, `register`, collection view methods,
//! controller/cell methods, and `UICollectionViewFlowLayout` handlers.

use super::control;
use super::helpers::{
    call_block_later, call_rect, class_is, get_float, get_id, insets_property, mark_not_drawn, new_view, not_drawn,
    pair_property, screen_rect, super_init_frame, tell, text_of, view_class, OBJECT_INSTANCE_SIZE,
};
use super::labels;
use super::scroll::scroll_init_with_frame;
use super::tables::{
    self, cell_content_view, clear_selection, deselect_path, register_class, registered_class, select_path, selected,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::call_block;
use crate::loader::symbols::{leak, Registry};

const DEFAULT_ITEM_SIDE: f64 = 50.0;
const DEFAULT_FLOW_SPACING: f64 = 10.0;

/// Registers collection view, controller, cell, and layout classes plus section kind constants.
pub(super) fn register(registry: &mut Registry) {
    let collection = view_class("UICollectionView", "UIScrollView");
    methods(
        collection,
        &[
            ("initWithFrame:", collection_init_with_frame as usize),
            (
                "initWithFrame:collectionViewLayout:",
                collection_init_with_layout as usize,
            ),
            ("collectionViewLayout", collection_layout as usize),
            ("setCollectionViewLayout:", collection_set_layout as usize),
            (
                "setCollectionViewLayout:animated:",
                collection_set_layout_animated as usize,
            ),
            ("dataSource", collection_data_source as usize),
            ("setDataSource:", collection_set_data_source as usize),
            ("allowsSelection", collection_allows_selection as usize),
            ("setAllowsSelection:", collection_set_allows_selection as usize),
            ("allowsMultipleSelection", collection_allows_multiple as usize),
            ("setAllowsMultipleSelection:", collection_set_allows_multiple as usize),
            ("backgroundView", collection_background_view as usize),
            ("setBackgroundView:", collection_set_background_view as usize),
            (
                "registerClass:forCellWithReuseIdentifier:",
                collection_register_cell as usize,
            ),
            (
                "registerClass:forSupplementaryViewOfKind:withReuseIdentifier:",
                collection_register_supplementary as usize,
            ),
            (
                "dequeueReusableCellWithReuseIdentifier:forIndexPath:",
                collection_dequeue_cell as usize,
            ),
            (
                "dequeueReusableSupplementaryViewOfKind:withReuseIdentifier:forIndexPath:",
                collection_dequeue_supplementary as usize,
            ),
            ("reloadData", collection_reload as usize),
            ("reloadItemsAtIndexPaths:", stubs::ignore_object as usize),
            ("reloadSections:", stubs::ignore_object as usize),
            ("insertItemsAtIndexPaths:", stubs::ignore_object as usize),
            ("deleteItemsAtIndexPaths:", stubs::ignore_object as usize),
            ("insertSections:", stubs::ignore_object as usize),
            ("deleteSections:", stubs::ignore_object as usize),
            ("performBatchUpdates:completion:", collection_batch as usize),
            ("numberOfSections", collection_number_of_sections as usize),
            ("numberOfItemsInSection:", collection_items_in_section as usize),
            ("cellForItemAtIndexPath:", nil_with_object as usize),
            ("indexPathForCell:", nil_with_object as usize),
            ("indexPathsForSelectedItems", collection_selected_items as usize),
            ("indexPathsForVisibleItems", empty_array as usize),
            ("visibleCells", empty_array as usize),
            (
                "selectItemAtIndexPath:animated:scrollPosition:",
                collection_select as usize,
            ),
            ("deselectItemAtIndexPath:animated:", collection_deselect as usize),
            (
                "scrollToItemAtIndexPath:atScrollPosition:animated:",
                collection_scroll_to as usize,
            ),
        ],
    );

    let collection_controller = define_class("UICollectionViewController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(collection_controller, &tables::clears_selection_methods());
    methods(
        collection_controller,
        &[
            (
                "initWithCollectionViewLayout:",
                collection_controller_init_layout as usize,
            ),
            ("loadView", collection_controller_load_view as usize),
            ("collectionView", collection_controller_view as usize),
            ("setCollectionView:", collection_controller_set_view as usize),
            ("collectionViewLayout", collection_controller_layout as usize),
        ],
    );

    let reusable = view_class("UICollectionReusableView", "UIView");
    methods(
        reusable,
        &[
            ("initWithFrame:", reusable_init_with_frame as usize),
            ("reuseIdentifier", tables::reuse_identifier_getter()),
            ("prepareForReuse", stubs::return_nothing as usize),
            ("applyLayoutAttributes:", stubs::ignore_object as usize),
        ],
    );

    let collection_cell = view_class("UICollectionViewCell", "UICollectionReusableView");
    methods(collection_cell, &tables::cell_background_methods());
    methods(
        collection_cell,
        &[
            ("contentView", collection_cell_content as usize),
            ("isSelected", control::selected_getter()),
            ("setSelected:", control::selected_setter()),
            ("isHighlighted", labels::highlighted_getter()),
            ("setHighlighted:", labels::highlighted_setter()),
        ],
    );

    let layout = define_class("UICollectionViewLayout", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        layout,
        &[
            ("collectionView", layout_collection_view as usize),
            ("invalidateLayout", stubs::return_nothing as usize),
            ("collectionViewContentSize", layout_content_size as usize),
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

    for (name, value) in [
        (
            "UICollectionElementKindSectionHeader",
            "UICollectionElementKindSectionHeader",
        ),
        (
            "UICollectionElementKindSectionFooter",
            "UICollectionElementKindSectionFooter",
        ),
    ] {
        registry.data(name, leak(string::make(value)));
    }
}

define_property!(
    collection_data_source,
    collection_set_data_source,
    "dataSource",
    assign,
    0
);
define_property!(
    collection_allows_selection,
    collection_set_allows_selection,
    "allowsSelection",
    bool,
    true
);
define_property!(
    collection_allows_multiple,
    collection_set_allows_multiple,
    "allowsMultipleSelection",
    bool,
    false
);
define_property!(
    collection_background_view,
    collection_set_background_view,
    "backgroundView",
    id,
    0
);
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

extern "C" fn collection_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    scroll_init_with_frame(this, 0, frame)
}

extern "C" fn collection_init_with_layout(this: Id, _: Sel, frame: Rect, layout: Id) -> Id {
    let this = call_rect(this, "initWithFrame:", frame);
    collection_set_layout(this, 0, layout);
    this
}

extern "C" fn collection_layout(this: Id, _: Sel) -> Id {
    get_id(this, "collectionViewLayout")
}

extern "C" fn collection_set_layout(this: Id, _: Sel, layout: Id) {
    property_set(this, "collectionViewLayout", layout as u64);
    if layout != 0 {
        property_set(layout, "collectionView", this as u64);
    }
}

extern "C" fn collection_set_layout_animated(this: Id, selector: Sel, layout: Id, _animated: u8) {
    collection_set_layout(this, selector, layout);
}

extern "C" fn collection_register_cell(this: Id, _: Sel, class: Class, identifier: Id) {
    register_class(this, format!("cell:{}", text_of(identifier)), class);
}

extern "C" fn collection_register_supplementary(this: Id, _: Sel, class: Class, kind: Id, identifier: Id) {
    register_class(this, format!("{}:{}", text_of(kind), text_of(identifier)), class);
}

fn flow_size(layout: Id, width_key: &'static str, height_key: &'static str, default: Size) -> Size {
    if layout == 0 {
        return default;
    }
    Size {
        width: get_float(layout, width_key, default.width),
        height: get_float(layout, height_key, default.height),
    }
}

fn collection_make(this: Id, key: String, size: Size) -> Id {
    let Some(class) = registered_class(this, &key) else {
        crate::log!("collection view {this:#x}: no class registered for \"{key}\"");
        return 0;
    };
    let view = new_view(
        class,
        Rect {
            origin: Point::default(),
            size,
        },
    );
    let identifier = key.split_once(':').map(|(_, suffix)| suffix).unwrap_or("");
    property_set(view, "reuseIdentifier", string::make(identifier) as u64);
    view
}

extern "C" fn collection_dequeue_cell(this: Id, _: Sel, identifier: Id, _path: Id) -> Id {
    let layout = get_id(this, "collectionViewLayout");
    let size = flow_size(
        layout,
        "itemSize.w",
        "itemSize.h",
        Size {
            width: DEFAULT_ITEM_SIDE,
            height: DEFAULT_ITEM_SIDE,
        },
    );
    collection_make(this, format!("cell:{}", text_of(identifier)), size)
}

extern "C" fn collection_dequeue_supplementary(this: Id, _: Sel, kind: Id, identifier: Id, _path: Id) -> Id {
    let layout = get_id(this, "collectionViewLayout");
    let kind_text = text_of(kind);
    let size = if kind_text.ends_with("Footer") {
        flow_size(layout, "footerSize.w", "footerSize.h", Size::default())
    } else {
        flow_size(layout, "headerSize.w", "headerSize.h", Size::default())
    };
    collection_make(this, format!("{kind_text}:{}", text_of(identifier)), size)
}

extern "C" fn collection_reload(this: Id, _: Sel) {
    clear_selection(this);
    not_drawn(&format!("collection view {this:#x} contents"));
}

extern "C" fn collection_number_of_sections(this: Id, _: Sel) -> isize {
    let source = get_id(this, "dataSource");
    tell(source, "numberOfSectionsInCollectionView:", &[this])
        .map(|count| count as isize)
        .unwrap_or(1)
}

extern "C" fn collection_items_in_section(this: Id, _: Sel, section: isize) -> isize {
    let source = get_id(this, "dataSource");
    tell(
        source,
        "collectionView:numberOfItemsInSection:",
        &[this, section as usize],
    )
    .map(|count| count as isize)
    .unwrap_or(0)
}

/// Runs `updates` immediately and invokes `completion(YES)` asynchronously on the main loop.
extern "C" fn collection_batch(_this: Id, _: Sel, updates: usize, completion: usize) {
    if updates != 0 {
        unsafe { call_block(updates) };
    }
    call_block_later(completion, [1, 0, 0]);
}

extern "C" fn collection_select(this: Id, _: Sel, path: Id, _animated: u8, _position: usize) {
    select_path(this, path);
}

extern "C" fn collection_deselect(this: Id, _: Sel, path: Id, _animated: u8) {
    deselect_path(this, path);
}

extern "C" fn collection_selected_items(this: Id, _: Sel) -> Id {
    collections::array_from(&selected(this))
}

extern "C" fn collection_scroll_to(_this: Id, _: Sel, _path: Id, _position: usize, _animated: u8) {}

extern "C" fn collection_controller_init_layout(this: Id, _: Sel, layout: Id) -> Id {
    property_set(this, "layout", layout as u64);
    this
}

extern "C" fn collection_controller_load_view(this: Id, _: Sel) {
    let layout = get_id(this, "layout");
    let view = runtime::send(runtime::class_named("UICollectionView"), "alloc", &[]);
    let selector = runtime::sel("initWithFrame:collectionViewLayout:");
    let imp = runtime::imp_for(view, selector).expect("UICollectionView initWithFrame:collectionViewLayout:");
    let function: extern "C" fn(Id, Sel, Rect, Id) -> Id = unsafe { std::mem::transmute(imp) };
    let view = function(view, selector, screen_rect(), layout);
    property_set(view, "dataSource", this as u64);
    property_set(view, "delegate", this as u64);
    runtime::send(this, "setView:", &[view]);
}

extern "C" fn collection_controller_view(this: Id, _: Sel) -> Id {
    let view = runtime::send(this, "view", &[]);
    if class_is(view, "UICollectionView") {
        view
    } else {
        0
    }
}

extern "C" fn collection_controller_set_view(this: Id, _: Sel, view: Id) {
    runtime::send(this, "setView:", &[view]);
}

extern "C" fn collection_controller_layout(this: Id, _: Sel) -> Id {
    get_id(this, "layout")
}

extern "C" fn reusable_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    mark_not_drawn(this);
    this
}

extern "C" fn collection_cell_content(this: Id, _: Sel) -> Id {
    cell_content_view(this)
}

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

extern "C" fn layout_content_size(_this: Id, _: Sel) -> Size {
    Size::default()
}

extern "C" fn nil_with_object(_this: Id, _: Sel, _value: Id) -> Id {
    0
}

extern "C" fn empty_array(_this: Id, _: Sel) -> Id {
    collections::array_from(&[])
}
