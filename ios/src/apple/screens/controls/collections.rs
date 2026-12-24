//! `UICollectionView`, controller, reusable/cell views, and delegate registration hooks.
//!
//! Computes real flow-layout item frames on `reloadData`, adds dequeued cells as positioned
//! subviews, recycles cells across reloads, updates `UIScrollView` `contentSize`, supports nib
//! registration, exposes layout attributes, and routes tap selection to the delegate.
//!
//! Uses `super::{collection_layout, control, helpers, labels, scroll, tables}`,
//! `core_data::{collections, string}`, `graphics::geometry`, `shared::{counted, object,
//! properties, stubs}`, `apple_objects::runtime`, `apple_system::mach`, and `loader::symbols`.
//!
//! Main parts, in order: `register`, generated properties, collection view layout/data methods,
//! and controller/cell/layout hook handlers.

use super::collection_layout::{
    compute_flow_layout, delegate_allows, flow_size, instantiate_nib_view, make_cell_attributes, make_index_path,
    make_supplementary_attributes, pop_reusable, rect_contains, recycle_cells, register_layout_classes,
    split_index_path, with_state, DEFAULT_ITEM_SIDE,
};
use super::control;
use super::helpers::{
    call_block_later, call_rect, class_is, get_flag, get_id, new_view, screen_rect, set_float, set_frame,
    super_init_frame, tell, text_of, view_class, OBJECT_INSTANCE_SIZE,
};
use super::labels;
use super::scroll::scroll_init_with_frame;
use super::tables::{
    self, cell_content_view, clear_selection, deselect_path, register_class, registered_class, select_path, selected,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_set, property_set_held};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::call_block;
use crate::loader::symbols::{leak, Registry};

/// Registers collection view, controller, cell, layout, and layout-attribute classes.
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
                "registerNib:forCellWithReuseIdentifier:",
                collection_register_cell_nib as usize,
            ),
            (
                "registerNib:forSupplementaryViewOfKind:withReuseIdentifier:",
                collection_register_supplementary_nib as usize,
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
            ("reloadItemsAtIndexPaths:", collection_reload_after_change as usize),
            ("reloadSections:", collection_reload_after_change as usize),
            ("insertItemsAtIndexPaths:", collection_reload_after_change as usize),
            ("deleteItemsAtIndexPaths:", collection_reload_after_change as usize),
            ("insertSections:", collection_reload_after_change as usize),
            ("deleteSections:", collection_reload_after_change as usize),
            ("moveItemAtIndexPath:toIndexPath:", collection_move_item as usize),
            ("moveSection:toSection:", collection_move_section as usize),
            ("performBatchUpdates:completion:", collection_batch as usize),
            ("numberOfSections", collection_number_of_sections as usize),
            ("numberOfItemsInSection:", collection_items_in_section as usize),
            ("cellForItemAtIndexPath:", collection_cell_for_path as usize),
            ("indexPathForCell:", collection_path_for_cell as usize),
            ("indexPathForItemAtPoint:", collection_path_at_point as usize),
            (
                "layoutAttributesForItemAtIndexPath:",
                collection_attributes_for_item as usize,
            ),
            (
                "layoutAttributesForSupplementaryElementOfKind:atIndexPath:",
                collection_attributes_for_supplementary as usize,
            ),
            ("indexPathsForSelectedItems", collection_selected_items as usize),
            ("indexPathsForVisibleItems", collection_visible_paths as usize),
            ("visibleCells", collection_visible_cells as usize),
            (
                "selectItemAtIndexPath:animated:scrollPosition:",
                collection_select as usize,
            ),
            ("deselectItemAtIndexPath:animated:", collection_deselect as usize),
            (
                "scrollToItemAtIndexPath:atScrollPosition:animated:",
                collection_scroll_to as usize,
            ),
            ("touchesEnded:withEvent:", collection_touches_ended as usize),
            ("setContentOffset:", collection_set_content_offset as usize),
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
            ("applyLayoutAttributes:", reusable_apply_attributes as usize),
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

    register_layout_classes(layout_invalidate as usize, layout_attributes_for_item as usize);
    for name in [
        "UICollectionElementKindSectionHeader",
        "UICollectionElementKindSectionFooter",
    ] {
        registry.data(name, leak(string::make(name)));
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
    property_set_held(this, "collectionViewLayout", layout);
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

fn store_nib(this: Id, key: String, nib: Id) {
    if nib != 0 {
        counted::keep(nib);
    }
    let previous = with_state(this, |state| {
        if nib == 0 {
            state.registered_nibs.remove(&key)
        } else {
            state.registered_nibs.insert(key, nib)
        }
    });
    if let Some(old) = previous {
        counted::release(old);
    }
}

extern "C" fn collection_register_cell_nib(this: Id, _: Sel, nib: Id, identifier: Id) {
    store_nib(this, format!("cell:{}", text_of(identifier)), nib);
}

extern "C" fn collection_register_supplementary_nib(this: Id, _: Sel, nib: Id, kind: Id, identifier: Id) {
    store_nib(this, format!("{}:{}", text_of(kind), text_of(identifier)), nib);
}

fn collection_make(this: Id, key: String, size: Size) -> Id {
    let recycled = pop_reusable(this, &key, size);
    if recycled != 0 {
        return recycled;
    }
    let identifier = key.split_once(':').map(|(_, suffix)| suffix).unwrap_or("");
    let bounds = Rect {
        origin: Point::default(),
        size,
    };
    let from_nib = instantiate_nib_view(this, &key);
    let view = if from_nib != 0 {
        set_frame(from_nib, bounds);
        from_nib
    } else {
        let Some(class) = registered_class(this, &key) else {
            crate::log!("collection view {this:#x}: no class or nib registered for \"{key}\"");
            return 0;
        };
        new_view(class, bounds)
    };
    property_set(view, "reuseIdentifier", string::make(identifier) as u64);
    view
}

extern "C" fn collection_dequeue_cell(this: Id, _: Sel, identifier: Id, path: Id) -> Id {
    let computed = split_index_path(path).and_then(|key| {
        with_state(this, |state| {
            state
                .item_frames
                .iter()
                .find(|&&(entry, _)| entry == key)
                .map(|&(_, rect)| rect.size)
        })
    });
    let default = Size {
        width: DEFAULT_ITEM_SIDE,
        height: DEFAULT_ITEM_SIDE,
    };
    let size = computed.unwrap_or_else(|| {
        flow_size(
            get_id(this, "collectionViewLayout"),
            "itemSize.w",
            "itemSize.h",
            default,
        )
    });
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

fn rebuild_cells(this: Id, clear: bool) {
    if clear {
        clear_selection(this);
    }
    recycle_cells(this);
    let source = get_id(this, "dataSource");
    if source == 0 {
        with_state(this, |state| {
            state.item_frames.clear();
            state.header_frames.clear();
            state.footer_frames.clear();
            state.content_size = Size::default();
        });
        return;
    }
    let sections = collection_number_of_sections(this, 0).max(0) as usize;
    let counts: Vec<isize> = (0..sections)
        .map(|section| collection_items_in_section(this, 0, section as isize).max(0))
        .collect();
    let (item_frames, header_frames, footer_frames, content_size) = compute_flow_layout(this, &counts);
    with_state(this, |state| {
        state.item_frames = item_frames.clone();
        state.header_frames = header_frames;
        state.footer_frames = footer_frames;
        state.content_size = content_size;
    });
    set_float(this, "contentSize.w", content_size.width);
    set_float(this, "contentSize.h", content_size.height);

    let view = crate::apple::screens::views::view_state(this);
    let bounds = view.frame.size;
    let offset_x = view.bounds_origin.x;
    let offset_y = view.bounds_origin.y;
    let has_viewport = bounds.width > 0.0 && bounds.height > 0.0;
    let mut placed = Vec::new();
    for ((section, item), rect) in item_frames {
        if has_viewport
            && (rect.origin.x + rect.size.width <= offset_x
                || rect.origin.x >= offset_x + bounds.width
                || rect.origin.y + rect.size.height <= offset_y
                || rect.origin.y >= offset_y + bounds.height)
        {
            continue;
        }
        let path = make_index_path(section, item);
        let Some(cell) = tell(source, "collectionView:cellForItemAtIndexPath:", &[this, path]) else {
            continue;
        };
        if cell == 0 {
            continue;
        }
        set_frame(cell, rect);
        let attributes = make_cell_attributes(path, rect);
        runtime::send(cell, "applyLayoutAttributes:", &[attributes]);
        runtime::send(this, "addSubview:", &[cell]);
        placed.push(((section, item), cell));
    }
    with_state(this, |state| state.visible_cells = placed);
}

extern "C" fn collection_reload(this: Id, _: Sel) {
    rebuild_cells(this, true);
}

extern "C" fn collection_reload_after_change(this: Id, _: Sel, _changed: Id) {
    rebuild_cells(this, false);
}

extern "C" fn collection_move_item(this: Id, _: Sel, _from: Id, _to: Id) {
    rebuild_cells(this, false);
}

extern "C" fn collection_move_section(this: Id, _: Sel, _from: isize, _to: isize) {
    rebuild_cells(this, false);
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

extern "C" fn collection_cell_for_path(this: Id, _: Sel, path: Id) -> Id {
    let Some(target) = split_index_path(path) else {
        return 0;
    };
    with_state(this, |state| {
        state
            .visible_cells
            .iter()
            .find(|&&(entry, _)| entry == target)
            .map_or(0, |&(_, cell)| cell)
    })
}

extern "C" fn collection_path_for_cell(this: Id, _: Sel, target: Id) -> Id {
    if target == 0 {
        return 0;
    }
    with_state(this, |state| {
        state
            .visible_cells
            .iter()
            .find(|&&(_, cell)| cell == target)
            .map(|&(key, _)| key)
    })
    .map_or(0, |(section, item)| make_index_path(section, item))
}

extern "C" fn collection_path_at_point(this: Id, _: Sel, point: Point) -> Id {
    with_state(this, |state| {
        state
            .item_frames
            .iter()
            .find(|&&(_, rect)| rect_contains(rect, point))
            .map(|&(key, _)| key)
    })
    .map_or(0, |(section, item)| make_index_path(section, item))
}

extern "C" fn collection_attributes_for_item(this: Id, _: Sel, path: Id) -> Id {
    let Some(target) = split_index_path(path) else {
        return 0;
    };
    let rect = with_state(this, |state| {
        state
            .item_frames
            .iter()
            .find(|&&(entry, _)| entry == target)
            .map(|&(_, frame)| frame)
    });
    rect.map_or(0, |frame| make_cell_attributes(path, frame))
}

extern "C" fn collection_attributes_for_supplementary(this: Id, _: Sel, kind: Id, path: Id) -> Id {
    let Some((section, _)) = split_index_path(path) else {
        return 0;
    };
    let is_footer = text_of(kind).ends_with("Footer");
    let rect = with_state(this, |state| {
        if is_footer {
            state.footer_frames.get(&section).copied()
        } else {
            state.header_frames.get(&section).copied()
        }
    });
    rect.map_or(0, |frame| make_supplementary_attributes(kind, path, frame))
}

extern "C" fn collection_visible_paths(this: Id, _: Sel) -> Id {
    let keys: Vec<(isize, isize)> = with_state(this, |state| state.visible_cells.iter().map(|&(key, _)| key).collect());
    let paths: Vec<Id> = keys
        .into_iter()
        .map(|(section, item)| make_index_path(section, item))
        .collect();
    collections::array_from(&paths)
}

extern "C" fn collection_visible_cells(this: Id, _: Sel) -> Id {
    let cells: Vec<Id> = with_state(this, |state| {
        state.visible_cells.iter().map(|&(_, cell)| cell).collect()
    });
    collections::array_from(&cells)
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
    let cell = collection_cell_for_path(this, 0, path);
    if cell != 0 {
        runtime::send(cell, "setSelected:", &[1]);
    }
}

extern "C" fn collection_deselect(this: Id, _: Sel, path: Id, _animated: u8) {
    deselect_path(this, path);
    let cell = collection_cell_for_path(this, 0, path);
    if cell != 0 {
        runtime::send(cell, "setSelected:", &[0]);
    }
}

extern "C" fn collection_selected_items(this: Id, _: Sel) -> Id {
    collections::array_from(&selected(this))
}

extern "C" fn collection_scroll_to(this: Id, _: Sel, path: Id, _position: usize, animated: u8) {
    let Some(target) = split_index_path(path) else {
        return;
    };
    let rect = with_state(this, |state| {
        state
            .item_frames
            .iter()
            .find(|&&(entry, _)| entry == target)
            .map(|&(_, frame)| frame)
    });
    if let Some(frame) = rect {
        let selector = runtime::sel("scrollRectToVisible:animated:");
        if let Some(imp) = runtime::imp_for(this, selector) {
            let function: extern "C" fn(Id, Sel, Rect, u8) = unsafe { std::mem::transmute(imp) };
            function(this, selector, frame, animated);
        }
    }
}

extern "C" fn collection_touches_ended(this: Id, _: Sel, touches: Id, _event: Id) {
    if touches == 0 || !get_flag(this, "allowsSelection", true) {
        return;
    }
    let touch = runtime::send(touches, "anyObject", &[]);
    if touch == 0 {
        return;
    }
    let selector = runtime::sel("locationInView:");
    let Some(imp) = runtime::imp_for(touch, selector) else {
        return;
    };
    let locate: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(imp) };
    let path = collection_path_at_point(this, 0, locate(touch, selector, this));
    if path == 0 || !delegate_allows(this, "collectionView:shouldSelectItemAtIndexPath:", path) {
        return;
    }
    collection_select(this, 0, path, 0, 0);
    tell(
        get_id(this, "delegate"),
        "collectionView:didSelectItemAtIndexPath:",
        &[this, path],
    );
}

extern "C" fn collection_set_content_offset(this: Id, _: Sel, offset: Point) {
    let parent = runtime::class_named("UIScrollView");
    let selector = runtime::sel("setContentOffset:");
    // Drop the runtime mutex before calling super, since `-setContentOffset:` sends `-setBounds:`.
    let imp = runtime::lock().lookup(parent, selector);
    if let Some(imp) = imp {
        let function: extern "C" fn(Id, Sel, Point) = unsafe { std::mem::transmute(imp) };
        function(this, selector, offset);
    }
    if get_id(this, "dataSource") != 0 && !with_state(this, |state| state.item_frames.is_empty()) {
        rebuild_cells(this, false);
    }
}

extern "C" fn collection_controller_init_layout(this: Id, _: Sel, layout: Id) -> Id {
    property_set_held(this, "layout", layout);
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
    super_init_frame(this, "UIView", frame)
}

extern "C" fn reusable_apply_attributes(this: Id, _: Sel, attributes: Id) {
    if attributes == 0 {
        return;
    }
    let selector = runtime::sel("frame");
    if let Some(imp) = runtime::imp_for(attributes, selector) {
        let function: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(imp) };
        set_frame(this, function(attributes, selector));
    }
}

extern "C" fn collection_cell_content(this: Id, _: Sel) -> Id {
    cell_content_view(this)
}

extern "C" fn layout_invalidate(this: Id, _: Sel) {
    let collection = get_id(this, "collectionView");
    if collection != 0 {
        rebuild_cells(collection, false);
    }
}

extern "C" fn layout_attributes_for_item(this: Id, _: Sel, path: Id) -> Id {
    let collection = get_id(this, "collectionView");
    if collection == 0 {
        0
    } else {
        collection_attributes_for_item(collection, 0, path)
    }
}
