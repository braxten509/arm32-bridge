//! PDFKit `PDFView` display, scale, selection, and coordinate methods plus `PDFThumbnailView`.
//!
//! Used by `super::views::register` to keep `PDFView` modular while exposing display modes,
//! scale bounds, zoom, coordinate conversion, action execution, and `PDFThumbnailView`.
//!
//! Uses `super::{page, views}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::{counted, object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, `PDFView` display/scale/selection methods,
//! and `PDFThumbnailView` methods.

use super::page::page_bounds_for_box;
use super::views::{
    post_notification, view_current_page, view_document, view_go_back, view_go_first, view_go_forward, view_go_last,
    view_go_next, view_go_previous, view_go_to_destination, views, DEFAULT_MAX_SCALE, DEFAULT_MIN_SCALE,
};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const ZOOM_STEP: f64 = 1.25;

/// Attaches display/scale/selection methods to `PDFView` and defines `PDFThumbnailView`.
pub(super) fn register(view: Class, parent: &str) {
    methods(
        view,
        &[
            ("displayMode", view_display_mode as usize),
            ("setDisplayMode:", view_set_display_mode as usize),
            ("displayDirection", view_display_direction as usize),
            ("setDisplayDirection:", view_set_display_direction as usize),
            ("displaysPageBreaks", view_displays_page_breaks as usize),
            ("setDisplaysPageBreaks:", view_set_displays_page_breaks as usize),
            ("displayBox", view_display_box as usize),
            ("setDisplayBox:", view_set_display_box as usize),
            ("displaysAsBook", view_displays_as_book as usize),
            ("setDisplaysAsBook:", view_set_displays_as_book as usize),
            ("delegate", view_delegate as usize),
            ("setDelegate:", view_set_delegate as usize),
            ("scaleFactor", view_scale as usize),
            ("setScaleFactor:", view_set_scale as usize),
            ("minScaleFactor", view_min_scale as usize),
            ("setMinScaleFactor:", view_set_min_scale as usize),
            ("maxScaleFactor", view_max_scale as usize),
            ("setMaxScaleFactor:", view_set_max_scale as usize),
            ("scaleFactorForSizeToFit", view_scale_to_fit as usize),
            ("autoScales", view_auto_scales as usize),
            ("setAutoScales:", view_set_auto_scales as usize),
            ("zoomIn:", view_zoom_in as usize),
            ("canZoomIn", view_can_zoom_in as usize),
            ("zoomOut:", view_zoom_out as usize),
            ("canZoomOut", view_can_zoom_out as usize),
            ("areaOfInterestForPoint:", view_area_of_interest as usize),
            ("areaOfInterestForMouse:", view_area_of_interest_mouse as usize),
            ("setCursorForAreaOfInterest:", view_ignore_one as usize),
            ("performAction:", view_perform_action as usize),
            ("currentSelection", view_selection as usize),
            ("setCurrentSelection:", view_set_selection as usize),
            ("setCurrentSelection:animate:", view_set_selection_animate as usize),
            ("clearSelection", view_clear_selection as usize),
            ("selectAll:", view_select_all as usize),
            ("scrollSelectionToVisible:", view_ignore_one as usize),
            ("visiblePages", view_visible_pages as usize),
            ("rowSizeForPage:", view_row_size as usize),
            ("pageForPoint:nearest:", view_page_for_point as usize),
            ("convertPoint:toPage:", view_convert_point_to_page as usize),
            ("convertRect:toPage:", view_convert_rect_to_page as usize),
            ("convertPoint:fromPage:", view_convert_point_from_page as usize),
            ("convertRect:fromPage:", view_convert_rect_from_page as usize),
            ("documentView", view_document_view as usize),
            ("layoutDocumentView", view_ignore_none as usize),
            ("annotationsChangedOnPage:", view_ignore_one as usize),
            ("drawPage:", view_draw_page as usize),
            ("drawPage:toContext:", view_draw_page_context as usize),
            ("drawPagePost:", view_ignore_one as usize),
            ("drawPagePost:toContext:", view_ignore_two as usize),
            ("takeBackgroundColorFrom:", view_ignore_one as usize),
            ("takePasswordFrom:", view_ignore_one as usize),
            ("usePageViewController:withViewOptions:", view_ignore_two as usize),
            ("printWithInfo:autoRotate:", view_ignore_two as usize),
            ("printWithInfo:autoRotate:pageScaling:", view_ignore_three as usize),
            ("isInMarkupMode", view_is_markup as usize),
            ("setInMarkupMode:", view_set_markup as usize),
        ],
    );
    let thumb = define_class("PDFThumbnailView", parent, INSTANCE_SIZE);
    methods(
        thumb,
        &[
            ("PDFView", thumb_pdf_view as usize),
            ("setPDFView:", thumb_set_pdf_view as usize),
            ("thumbnailSize", thumb_size as usize),
            ("setThumbnailSize:", thumb_set_size as usize),
            ("selectedPages", thumb_selected_pages as usize),
            ("maximumNumberOfColumns", thumb_max_columns as usize),
            ("setMaximumNumberOfColumns:", thumb_set_max_columns as usize),
            ("labelFont", thumb_label_font as usize),
            ("setLabelFont:", thumb_set_label_font as usize),
            ("allowsDragging", thumb_allows_dragging as usize),
            ("setAllowsDragging:", thumb_set_allows_dragging as usize),
            ("layoutMode", thumb_layout_mode as usize),
            ("setLayoutMode:", thumb_set_layout_mode as usize),
        ],
    );
}

extern "C" fn view_display_mode(this: Id, _: Sel) -> isize {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(1, |record| record.display_mode)
}

extern "C" fn view_set_display_mode(this: Id, _: Sel, mode: isize) {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .display_mode = mode;
    post_notification("PDFViewDisplayModeChanged", this);
}

extern "C" fn view_display_direction(this: Id, _: Sel) -> isize {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.display_direction)
}

extern "C" fn view_set_display_direction(this: Id, _: Sel, direction: isize) {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .display_direction = direction;
}

extern "C" fn view_displays_page_breaks(this: Id, _: Sel) -> bool {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_none_or(|record| record.displays_page_breaks)
}

extern "C" fn view_set_displays_page_breaks(this: Id, _: Sel, breaks: bool) {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .displays_page_breaks = breaks;
}

pub(super) extern "C" fn view_display_box(this: Id, _: Sel) -> i32 {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(1, |record| record.display_box)
}

extern "C" fn view_set_display_box(this: Id, _: Sel, box_kind: i32) {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .display_box = box_kind;
    post_notification("PDFViewDisplayBoxChanged", this);
}

extern "C" fn view_displays_as_book(this: Id, _: Sel) -> bool {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_some_and(|record| record.displays_as_book)
}

extern "C" fn view_set_displays_as_book(this: Id, _: Sel, book: bool) {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .displays_as_book = book;
}

extern "C" fn view_delegate(this: Id, _: Sel) -> Id {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.delegate)
}

extern "C" fn view_set_delegate(this: Id, _: Sel, delegate: Id) {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .delegate = delegate;
}

extern "C" fn view_scale(this: Id, _: Sel) -> f64 {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(1.0, |record| record.scale_factor)
}

extern "C" fn view_set_scale(this: Id, _: Sel, scale: f64) {
    {
        let mut table = views().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let record = table.entry(this).or_default();
        record.scale_factor = scale.clamp(record.min_scale, record.max_scale);
    }
    post_notification("PDFViewScaleChanged", this);
}

extern "C" fn view_min_scale(this: Id, _: Sel) -> f64 {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(DEFAULT_MIN_SCALE, |record| record.min_scale)
}

extern "C" fn view_set_min_scale(this: Id, _: Sel, scale: f64) {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .min_scale = scale.max(0.05);
}

extern "C" fn view_max_scale(this: Id, _: Sel) -> f64 {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(DEFAULT_MAX_SCALE, |record| record.max_scale)
}

extern "C" fn view_set_max_scale(this: Id, _: Sel, scale: f64) {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .max_scale = scale.max(0.1);
}

extern "C" fn view_scale_to_fit(this: Id, _: Sel) -> f64 {
    view_scale(this, 0)
}

extern "C" fn view_auto_scales(this: Id, _: Sel) -> bool {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_some_and(|record| record.auto_scales)
}

extern "C" fn view_set_auto_scales(this: Id, _: Sel, auto: bool) {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .auto_scales = auto;
}

extern "C" fn view_can_zoom_in(this: Id, _: Sel) -> bool {
    view_scale(this, 0) < view_max_scale(this, 0)
}

extern "C" fn view_zoom_in(this: Id, _: Sel, _sender: Id) {
    let next = view_scale(this, 0) * ZOOM_STEP;
    view_set_scale(this, 0, next);
}

extern "C" fn view_can_zoom_out(this: Id, _: Sel) -> bool {
    view_scale(this, 0) > view_min_scale(this, 0)
}

extern "C" fn view_zoom_out(this: Id, _: Sel, _sender: Id) {
    let next = view_scale(this, 0) / ZOOM_STEP;
    view_set_scale(this, 0, next);
}

extern "C" fn view_area_of_interest(this: Id, _: Sel, _point: Point) -> isize {
    if view_current_page(this, 0) != 0 {
        1
    } else {
        0
    }
}

extern "C" fn view_area_of_interest_mouse(this: Id, _: Sel, _event: Id) -> isize {
    view_area_of_interest(this, 0, Point::default())
}

extern "C" fn view_perform_action(this: Id, _: Sel, action: Id) {
    if action == 0 {
        return;
    }
    if runtime::is_kind_of(action, runtime::class_named("PDFActionGoTo")) {
        let dest = runtime::send(action, "destination", &[]);
        view_go_to_destination(this, 0, dest);
    } else if runtime::is_kind_of(action, runtime::class_named("PDFActionNamed")) {
        match runtime::send(action, "name", &[]) as isize {
            1 => view_go_next(this, 0, this),
            2 => view_go_previous(this, 0, this),
            3 => view_go_first(this, 0, this),
            4 => view_go_last(this, 0, this),
            5 => view_go_back(this, 0, this),
            6 => view_go_forward(this, 0, this),
            8 => view_zoom_in(this, 0, this),
            9 => view_zoom_out(this, 0, this),
            _ => {}
        }
    }
}

extern "C" fn view_selection(this: Id, _: Sel) -> Id {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.selection)
}

extern "C" fn view_set_selection(this: Id, _: Sel, selection: Id) {
    {
        let mut table = views().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let record = table.entry(this).or_default();
        counted::keep(selection);
        let old = std::mem::replace(&mut record.selection, selection);
        counted::release(old);
    }
    post_notification("PDFViewSelectionChanged", this);
}

extern "C" fn view_set_selection_animate(this: Id, _: Sel, selection: Id, _animate: bool) {
    view_set_selection(this, 0, selection);
}

extern "C" fn view_clear_selection(this: Id, _: Sel) {
    view_set_selection(this, 0, 0);
}

extern "C" fn view_select_all(this: Id, _: Sel, _sender: Id) {
    let document = view_document(this, 0);
    if document != 0 {
        let all = runtime::send(document, "selectionForEntireDocument", &[]);
        view_set_selection(this, 0, all);
    }
}

extern "C" fn view_visible_pages(this: Id, _: Sel) -> Id {
    let page_object = view_current_page(this, 0);
    if page_object == 0 {
        collections::array_from(&[])
    } else {
        collections::array_from(&[page_object])
    }
}

extern "C" fn view_row_size(this: Id, _: Sel, page_object: Id) -> Size {
    let scale = view_scale(this, 0);
    let bounds = page_bounds_for_box(page_object, 0, view_display_box(this, 0));
    Size {
        width: bounds.size.width * scale,
        height: bounds.size.height * scale,
    }
}

extern "C" fn view_page_for_point(this: Id, _: Sel, _point: Point, _nearest: bool) -> Id {
    view_current_page(this, 0)
}

extern "C" fn view_convert_point_to_page(this: Id, _: Sel, point: Point, _page: Id) -> Point {
    let scale = view_scale(this, 0).max(0.01);
    Point {
        x: point.x / scale,
        y: point.y / scale,
    }
}

extern "C" fn view_convert_rect_to_page(this: Id, _: Sel, rect: Rect, _page: Id) -> Rect {
    let scale = view_scale(this, 0).max(0.01);
    Rect::new(
        rect.origin.x / scale,
        rect.origin.y / scale,
        rect.size.width / scale,
        rect.size.height / scale,
    )
}

extern "C" fn view_convert_point_from_page(this: Id, _: Sel, point: Point, _page: Id) -> Point {
    let scale = view_scale(this, 0);
    Point {
        x: point.x * scale,
        y: point.y * scale,
    }
}

extern "C" fn view_convert_rect_from_page(this: Id, _: Sel, rect: Rect, _page: Id) -> Rect {
    let scale = view_scale(this, 0);
    Rect::new(
        rect.origin.x * scale,
        rect.origin.y * scale,
        rect.size.width * scale,
        rect.size.height * scale,
    )
}

extern "C" fn view_document_view(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn view_draw_page(this: Id, _: Sel, page_object: Id) {
    if page_object != 0 {
        runtime::send(page_object, "drawWithBox:", &[view_display_box(this, 0) as usize]);
    }
}

extern "C" fn view_draw_page_context(this: Id, _: Sel, page_object: Id, context_id: Id) {
    if page_object != 0 {
        runtime::send(
            page_object,
            "drawWithBox:toContext:",
            &[view_display_box(this, 0) as usize, context_id],
        );
    }
}

extern "C" fn view_is_markup(this: Id, _: Sel) -> bool {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_some_and(|record| record.markup_mode)
}

extern "C" fn view_set_markup(this: Id, _: Sel, enabled: bool) {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(this)
        .or_default()
        .markup_mode = enabled;
}

extern "C" fn view_ignore_none(_this: Id, _: Sel) {}
extern "C" fn view_ignore_one(_this: Id, _: Sel, _first: Id) {}
extern "C" fn view_ignore_two(_this: Id, _: Sel, _first: Id, _second: Id) {}
extern "C" fn view_ignore_three(_this: Id, _: Sel, _first: Id, _second: Id, _third: Id) {}

// ----- PDFThumbnailView -----

extern "C" fn thumb_pdf_view(this: Id, _: Sel) -> Id {
    property_get(this, "pdfThumbView").unwrap_or(0) as Id
}

extern "C" fn thumb_set_pdf_view(this: Id, _: Sel, view: Id) {
    property_set(this, "pdfThumbView", view as u64);
}

extern "C" fn thumb_size(this: Id, _: Sel) -> Size {
    let width = property_get(this, "pdfThumbWidth").map_or(64.0, f64::from_bits);
    let height = property_get(this, "pdfThumbHeight").map_or(64.0, f64::from_bits);
    Size { width, height }
}

extern "C" fn thumb_set_size(this: Id, _: Sel, size: Size) {
    property_set(this, "pdfThumbWidth", size.width.to_bits());
    property_set(this, "pdfThumbHeight", size.height.to_bits());
}

extern "C" fn thumb_selected_pages(this: Id, _: Sel) -> Id {
    let view = thumb_pdf_view(this, 0);
    if view == 0 {
        collections::array_from(&[])
    } else {
        view_visible_pages(view, 0)
    }
}

extern "C" fn thumb_max_columns(this: Id, _: Sel) -> usize {
    property_get(this, "pdfThumbMaxColumns").unwrap_or(0) as usize
}

extern "C" fn thumb_set_max_columns(this: Id, _: Sel, columns: usize) {
    property_set(this, "pdfThumbMaxColumns", columns as u64);
}

extern "C" fn thumb_label_font(this: Id, _: Sel) -> Id {
    property_get(this, "pdfThumbLabelFont").unwrap_or(0) as Id
}

extern "C" fn thumb_set_label_font(this: Id, _: Sel, font: Id) {
    property_set_object(this, "pdfThumbLabelFont", font);
}

extern "C" fn thumb_allows_dragging(this: Id, _: Sel) -> bool {
    property_get(this, "pdfThumbAllowsDragging").unwrap_or(0) != 0
}

extern "C" fn thumb_set_allows_dragging(this: Id, _: Sel, dragging: bool) {
    property_set(this, "pdfThumbAllowsDragging", u64::from(dragging));
}

extern "C" fn thumb_layout_mode(this: Id, _: Sel) -> isize {
    property_get(this, "pdfThumbLayoutMode").unwrap_or(0) as isize
}

extern "C" fn thumb_set_layout_mode(this: Id, _: Sel, mode: isize) {
    property_set(this, "pdfThumbLayoutMode", mode as u64);
}
