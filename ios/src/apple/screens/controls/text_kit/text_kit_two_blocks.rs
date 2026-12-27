//! TextKit 2 attachment view providers, text blocks, tables, and text-storage hooks.
//!
//! Used by `super::register`. Implements `NSTextAttachmentViewProvider`, `NSTextBlock`,
//! `NSTextTable`, `NSTextTableBlock`, and TextKit 2 integration methods on `NSTextAttachment`,
//! `NSTextStorage`, `NSTextContainer`, `NSParagraphStyle`, and `NSMutableParagraphStyle`.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: shared provider/metric tables, `register`, attachment view providers,
//! storage/container/paragraph hooks, and `NSTextBlock` / `NSTextTable` / `NSTextTableBlock`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::object::{class_methods, define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;

fn attachment_providers() -> &'static Mutex<HashMap<String, Class>> {
    static TABLE: OnceLock<Mutex<HashMap<String, Class>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn block_metrics() -> &'static Mutex<HashMap<(Id, isize, isize), (f64, isize)>> {
    static TABLE: OnceLock<Mutex<HashMap<(Id, isize, isize), (f64, isize)>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn forget_block_metrics(object: Id) {
    block_metrics()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain(|&(owner, _, _), _| owner != object);
}

/// Registers attachment view providers, text blocks/tables, and TextKit 2 storage hooks.
pub(super) fn register() {
    runtime::on_object_finished(forget_block_metrics);
    register_attachment_provider();
    register_storage_and_paragraph_hooks();
    register_text_blocks_and_tables();
}

fn register_attachment_provider() {
    let layout_protocol = register_empty_protocol("NSTextAttachmentLayout");
    let provider = define_class("NSTextAttachmentViewProvider", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(provider, &[layout_protocol]);
    methods(
        provider,
        &[
            (
                "initWithTextAttachment:parentView:textLayoutManager:location:",
                provider_init as usize,
            ),
            ("textAttachment", provider_attachment as usize),
            ("textLayoutManager", provider_layout_manager as usize),
            ("location", provider_location as usize),
            ("view", provider_view as usize),
            ("setView:", provider_set_view as usize),
            ("loadView", provider_load_view as usize),
            ("tracksTextAttachmentViewBounds", provider_tracks_bounds as usize),
            (
                "setTracksTextAttachmentViewBounds:",
                provider_set_tracks_bounds as usize,
            ),
            (
                "attachmentBoundsForAttributes:location:textContainer:proposedLineFragment:position:",
                provider_bounds as usize,
            ),
        ],
    );

    let attachment = runtime::class_named("NSTextAttachment");
    if attachment != 0 {
        runtime::add_protocols(attachment, &[layout_protocol]);
        class_methods(
            attachment,
            &[
                (
                    "textAttachmentViewProviderClassForFileType:",
                    attachment_provider_class as usize,
                ),
                (
                    "registerTextAttachmentViewProviderClass:forFileType:",
                    attachment_register_provider as usize,
                ),
            ],
        );
        methods(
            attachment,
            &[
                ("lineLayoutPadding", attachment_padding as usize),
                ("setLineLayoutPadding:", attachment_set_padding as usize),
                ("allowsTextAttachmentView", attachment_allows_view as usize),
                ("setAllowsTextAttachmentView:", attachment_set_allows_view as usize),
                ("usesTextAttachmentView", attachment_allows_view as usize),
            ],
        );
    }
}

fn register_storage_and_paragraph_hooks() {
    let text_store = runtime::class_named("NSTextStorage");
    if text_store != 0 {
        methods(
            text_store,
            &[
                ("textStorageObserver", text_storage_observer as usize),
                ("setTextStorageObserver:", text_storage_set_observer as usize),
                ("fixesAttributesLazily", return_false as usize),
                ("invalidateAttributesInRange:", ignore_range as usize),
                ("ensureAttributesAreFixedInRange:", ignore_range as usize),
            ],
        );
    }

    let container = runtime::class_named("NSTextContainer");
    if container != 0 {
        methods(
            container,
            &[("textLayoutManager", container_text_layout_manager as usize)],
        );
    }

    let paragraph_style = runtime::class_named("NSParagraphStyle");
    if paragraph_style != 0 {
        methods(paragraph_style, &[("textBlocks", paragraph_text_blocks as usize)]);
    }
    let mutable_style = runtime::class_named("NSMutableParagraphStyle");
    if mutable_style != 0 {
        methods(
            mutable_style,
            &[
                ("textBlocks", paragraph_text_blocks as usize),
                ("setTextBlocks:", paragraph_set_text_blocks as usize),
            ],
        );
    }
}

fn register_text_blocks_and_tables() {
    let block = define_class("NSTextBlock", "NSObject", INSTANCE_SIZE);
    methods(
        block,
        &[
            ("setValue:type:forDimension:", block_set_dimension as usize),
            ("valueForDimension:", block_value_dimension as usize),
            ("valueTypeForDimension:", block_value_type_dimension as usize),
            ("setContentWidth:type:", block_set_content_width as usize),
            ("contentWidth", block_content_width as usize),
            ("contentWidthValueType", block_content_width_type as usize),
            ("setWidth:type:forLayer:rectEdge:", block_set_layer_edge as usize),
            ("setWidth:type:forLayer:", block_set_layer_all as usize),
            ("widthForLayer:rectEdge:", block_layer_width as usize),
            ("widthValueTypeForLayer:rectEdge:", block_layer_type as usize),
            ("verticalAlignment", block_vertical_alignment as usize),
            ("setVerticalAlignment:", block_set_vertical_alignment as usize),
            ("backgroundColor", block_background_color as usize),
            ("setBackgroundColor:", block_set_background_color as usize),
            ("setBorderColor:rectEdge:", block_set_border_color as usize),
            ("borderColorForRectEdge:", block_border_color as usize),
        ],
    );

    let table = define_class("NSTextTable", "NSTextBlock", INSTANCE_SIZE);
    methods(
        table,
        &[
            ("numberOfColumns", table_columns as usize),
            ("setNumberOfColumns:", table_set_columns as usize),
            ("collapsesBorders", table_collapses as usize),
            ("setCollapsesBorders:", table_set_collapses as usize),
            ("hidesEmptyCells", table_hides_empty as usize),
            ("setHidesEmptyCells:", table_set_hides_empty as usize),
            ("layoutAlgorithm", table_algorithm as usize),
            ("setLayoutAlgorithm:", table_set_algorithm as usize),
        ],
    );

    let table_block = define_class("NSTextTableBlock", "NSTextBlock", INSTANCE_SIZE);
    methods(
        table_block,
        &[
            (
                "initWithTable:startingRow:rowSpan:startingColumn:columnSpan:",
                table_block_init as usize,
            ),
            ("table", table_block_table as usize),
            ("startingRow", table_block_start_row as usize),
            ("rowSpan", table_block_row_span as usize),
            ("startingColumn", table_block_start_column as usize),
            ("columnSpan", table_block_column_span as usize),
        ],
    );
}

extern "C" fn return_false(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn ignore_range(_this: Id, _: Sel, _range: Range) {}

extern "C" fn provider_init(
    this: Id,
    _: Sel,
    attachment: Id,
    _parent_view: Id,
    layout_manager: Id,
    location: Id,
) -> Id {
    property_set_object(this, "tk2ProviderAttachment", attachment);
    property_set(this, "tk2ProviderLM", layout_manager as u64);
    property_set_object(this, "tk2ProviderLocation", location);
    this
}

extern "C" fn provider_attachment(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ProviderAttachment").unwrap_or(0) as Id
}

extern "C" fn provider_layout_manager(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ProviderLM").unwrap_or(0) as Id
}

extern "C" fn provider_location(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ProviderLocation").unwrap_or(0) as Id
}

extern "C" fn provider_view(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "tk2ProviderView").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    runtime::send(this, "loadView", &[]);
    property_get(this, "tk2ProviderView").unwrap_or(0) as Id
}

extern "C" fn provider_set_view(this: Id, _: Sel, view: Id) {
    property_set_object(this, "tk2ProviderView", view);
}

extern "C" fn provider_load_view(_this: Id, _: Sel) {}

extern "C" fn provider_tracks_bounds(this: Id, _: Sel) -> bool {
    property_get(this, "tk2ProviderTracks").unwrap_or(0) != 0
}

extern "C" fn provider_set_tracks_bounds(this: Id, _: Sel, tracks: bool) {
    property_set(this, "tk2ProviderTracks", u64::from(tracks));
}

extern "C" fn provider_bounds(
    this: Id,
    _: Sel,
    _attributes: Id,
    _location: Id,
    _container: Id,
    _proposed: Rect,
    _position: Point,
) -> Rect {
    let attachment = provider_attachment(this, 0);
    if attachment == 0 {
        return Rect::default();
    }
    let selector = runtime::sel("bounds");
    match runtime::imp_for(attachment, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            method(attachment, selector)
        }
        None => Rect::default(),
    }
}

/// Creates an `NSTextAttachmentViewProvider` for `attachment` if it allows custom attachment views.
pub(super) fn make_attachment_provider(attachment: Id, parent_view: Id, layout_manager: Id, location: Id) -> Id {
    if attachment == 0 || !attachment_allows_view(attachment, 0) {
        return 0;
    }
    let file_type = if runtime::responds(attachment, "fileType") {
        runtime::send(attachment, "fileType", &[])
    } else {
        0
    };
    let registered = if file_type != 0 {
        attachment_provider_class(0, 0, file_type)
    } else {
        0
    };
    let provider_class = if registered != 0 {
        registered
    } else {
        runtime::class_named("NSTextAttachmentViewProvider")
    };
    if provider_class == 0 {
        return 0;
    }
    let instance = runtime::alloc_instance(provider_class);
    let initialized = runtime::send(
        instance,
        "initWithTextAttachment:parentView:textLayoutManager:location:",
        &[attachment, parent_view, layout_manager, location],
    );
    crate::apple::shared::counted::autorelease(initialized)
}

extern "C" fn attachment_provider_class(_class: Class, _: Sel, file_type: Id) -> Class {
    attachment_providers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&string::get(file_type))
        .copied()
        .unwrap_or(0)
}

extern "C" fn attachment_register_provider(_class: Class, _: Sel, provider_class: Class, file_type: Id) {
    attachment_providers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(string::get(file_type), provider_class);
}

extern "C" fn attachment_padding(this: Id, _: Sel) -> f64 {
    property_get(this, "tk2AttachmentPadding").map_or(0.0, f64::from_bits)
}

extern "C" fn attachment_set_padding(this: Id, _: Sel, padding: f64) {
    property_set(this, "tk2AttachmentPadding", padding.to_bits());
}

extern "C" fn attachment_allows_view(this: Id, _: Sel) -> bool {
    property_get(this, "tk2AttachmentAllowsView").unwrap_or(1) != 0
}

extern "C" fn attachment_set_allows_view(this: Id, _: Sel, allows: bool) {
    property_set(this, "tk2AttachmentAllowsView", u64::from(allows));
}

extern "C" fn text_storage_observer(this: Id, _: Sel) -> Id {
    property_get(this, "tk2TextStorageObserver").unwrap_or(0) as Id
}

extern "C" fn text_storage_set_observer(this: Id, _: Sel, observer: Id) {
    property_set(this, "tk2TextStorageObserver", observer as u64);
}

extern "C" fn container_text_layout_manager(this: Id, _: Sel) -> Id {
    property_get(this, "tk2ContainerLM").unwrap_or(0) as Id
}

extern "C" fn paragraph_text_blocks(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "tk2ParagraphTextBlocks").unwrap_or(0) as Id;
    if stored == 0 {
        collections::array_from(&[])
    } else {
        stored
    }
}

extern "C" fn paragraph_set_text_blocks(this: Id, _: Sel, blocks: Id) {
    property_set_object(this, "tk2ParagraphTextBlocks", blocks);
}

extern "C" fn block_set_dimension(this: Id, _: Sel, value: f64, kind: isize, dimension: isize) {
    block_metrics()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert((this, -1, dimension), (value, kind));
}

extern "C" fn block_value_dimension(this: Id, _: Sel, dimension: isize) -> f64 {
    block_metrics()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(this, -1, dimension))
        .map_or(0.0, |&(value, _)| value)
}

extern "C" fn block_value_type_dimension(this: Id, _: Sel, dimension: isize) -> isize {
    block_metrics()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(this, -1, dimension))
        .map_or(0, |&(_, kind)| kind)
}

extern "C" fn block_set_content_width(this: Id, _: Sel, value: f64, kind: isize) {
    block_set_dimension(this, 0, value, kind, 0);
}

extern "C" fn block_content_width(this: Id, _: Sel) -> f64 {
    block_value_dimension(this, 0, 0)
}

extern "C" fn block_content_width_type(this: Id, _: Sel) -> isize {
    block_value_type_dimension(this, 0, 0)
}

extern "C" fn block_set_layer_edge(this: Id, _: Sel, value: f64, kind: isize, layer: isize, edge: isize) {
    block_metrics()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert((this, layer, edge), (value, kind));
}

extern "C" fn block_set_layer_all(this: Id, _: Sel, value: f64, kind: isize, layer: isize) {
    for edge in 0..4 {
        block_set_layer_edge(this, 0, value, kind, layer, edge);
    }
}

extern "C" fn block_layer_width(this: Id, _: Sel, layer: isize, edge: isize) -> f64 {
    block_metrics()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(this, layer, edge))
        .map_or(0.0, |&(value, _)| value)
}

extern "C" fn block_layer_type(this: Id, _: Sel, layer: isize, edge: isize) -> isize {
    block_metrics()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(this, layer, edge))
        .map_or(0, |&(_, kind)| kind)
}

extern "C" fn block_vertical_alignment(this: Id, _: Sel) -> usize {
    property_get(this, "tk2BlockVAlign").unwrap_or(0) as usize
}

extern "C" fn block_set_vertical_alignment(this: Id, _: Sel, alignment: usize) {
    property_set(this, "tk2BlockVAlign", alignment as u64);
}

extern "C" fn block_background_color(this: Id, _: Sel) -> Id {
    property_get(this, "tk2BlockBgColor").unwrap_or(0) as Id
}

extern "C" fn block_set_background_color(this: Id, _: Sel, color: Id) {
    property_set_object(this, "tk2BlockBgColor", color);
}

extern "C" fn block_set_border_color(this: Id, _: Sel, color: Id, edge: isize) {
    let key: &'static str = match edge {
        0 => "tk2BlockBorder0",
        1 => "tk2BlockBorder1",
        2 => "tk2BlockBorder2",
        _ => "tk2BlockBorder3",
    };
    property_set_object(this, key, color);
}

extern "C" fn block_border_color(this: Id, _: Sel, edge: isize) -> Id {
    let key = match edge {
        0 => "tk2BlockBorder0",
        1 => "tk2BlockBorder1",
        2 => "tk2BlockBorder2",
        _ => "tk2BlockBorder3",
    };
    property_get(this, key).unwrap_or(0) as Id
}

extern "C" fn table_columns(this: Id, _: Sel) -> usize {
    property_get(this, "tk2TableCols").unwrap_or(1) as usize
}

extern "C" fn table_set_columns(this: Id, _: Sel, count: usize) {
    property_set(this, "tk2TableCols", count as u64);
}

extern "C" fn table_collapses(this: Id, _: Sel) -> bool {
    property_get(this, "tk2TableCollapse").unwrap_or(0) != 0
}

extern "C" fn table_set_collapses(this: Id, _: Sel, value: bool) {
    property_set(this, "tk2TableCollapse", u64::from(value));
}

extern "C" fn table_hides_empty(this: Id, _: Sel) -> bool {
    property_get(this, "tk2TableHidesEmpty").unwrap_or(0) != 0
}

extern "C" fn table_set_hides_empty(this: Id, _: Sel, value: bool) {
    property_set(this, "tk2TableHidesEmpty", u64::from(value));
}

extern "C" fn table_algorithm(this: Id, _: Sel) -> usize {
    property_get(this, "tk2TableAlgorithm").unwrap_or(0) as usize
}

extern "C" fn table_set_algorithm(this: Id, _: Sel, value: usize) {
    property_set(this, "tk2TableAlgorithm", value as u64);
}

extern "C" fn table_block_init(
    this: Id,
    _: Sel,
    table: Id,
    start_row: isize,
    row_span: isize,
    start_column: isize,
    column_span: isize,
) -> Id {
    property_set_object(this, "tk2TableBlockTable", table);
    property_set(this, "tk2TableStartRow", start_row as u64);
    property_set(this, "tk2TableRowSpan", row_span.max(1) as u64);
    property_set(this, "tk2TableStartCol", start_column as u64);
    property_set(this, "tk2TableColSpan", column_span.max(1) as u64);
    this
}

extern "C" fn table_block_table(this: Id, _: Sel) -> Id {
    property_get(this, "tk2TableBlockTable").unwrap_or(0) as Id
}

extern "C" fn table_block_start_row(this: Id, _: Sel) -> isize {
    property_get(this, "tk2TableStartRow").unwrap_or(0) as isize
}

extern "C" fn table_block_row_span(this: Id, _: Sel) -> isize {
    property_get(this, "tk2TableRowSpan").unwrap_or(1) as isize
}

extern "C" fn table_block_start_column(this: Id, _: Sel) -> isize {
    property_get(this, "tk2TableStartCol").unwrap_or(0) as isize
}

extern "C" fn table_block_column_span(this: Id, _: Sel) -> isize {
    property_get(this, "tk2TableColSpan").unwrap_or(1) as isize
}
