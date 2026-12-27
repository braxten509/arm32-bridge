//! `UIURLDragPreviewView`: a card view showing a dragged link's title and address.
//!
//! Used by `super::{register, items}` and `UITargetedDragPreview`. Uses `super::super::{fonts, helpers}`,
//! `screens::traits`, `core_data::string`, `graphics::{geometry, layers}`, `shared`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: layout constants, `register`, class constructors, properties, and laying out
//! the title and link labels.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::fonts::{font, BOLD_FONT, SYSTEM_FONT};
use crate::apple::screens::controls::helpers::{copied, get_id, new_view_named, text_of, view_class};
use crate::apple::screens::traits::{shade_color, Shade};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const PADDING_X: f64 = 12.0;
const PADDING_Y: f64 = 8.0;
const LINE_GAP: f64 = 2.0;
const CORNER_RADIUS: f64 = 10.0;
const TITLE_SIZE: f64 = 14.0;
const ADDRESS_SIZE: f64 = 12.0;
const MAX_WIDTH: f64 = 280.0;
const MIN_WIDTH: f64 = 80.0;

const CARD_FILL: Shade = ([0.97, 0.97, 0.98, 0.98], [0.16, 0.16, 0.18, 0.98]);
const TITLE_COLOR: Shade = ([0.08, 0.08, 0.10, 1.0], [0.95, 0.95, 0.97, 1.0]);
const ADDRESS_COLOR: Shade = ([0.42, 0.42, 0.46, 1.0], [0.64, 0.64, 0.68, 1.0]);

/// Registers `UIURLDragPreviewView` and URL preview helpers on `UITargetedDragPreview`.
pub(super) fn register() {
    let preview_view = view_class("UIURLDragPreviewView", "UIView");
    class_methods(
        preview_view,
        &[
            ("viewWithTitle:URL:", view_with_title_url as usize),
            ("viewWithURL:", view_with_url as usize),
            ("viewWithTitle:URLText:", view_with_title_text as usize),
            ("viewWithURLText:", view_with_text as usize),
        ],
    );
    methods(
        preview_view,
        &[
            ("title", title as usize),
            ("setTitle:", set_title as usize),
            ("url", url as usize),
            ("setUrl:", set_url as usize),
            ("urlText", url_text as usize),
            ("setUrlText:", set_url_text as usize),
        ],
    );
    let targeted = runtime::class_named("UITargetedDragPreview");
    if targeted != 0 {
        class_methods(
            targeted,
            &[
                ("previewForURL:target:", targeted_for_url as usize),
                ("previewForURL:title:target:", targeted_for_url_title as usize),
            ],
        );
        methods(
            targeted,
            &[
                ("initForURL:target:", init_targeted_url as usize),
                ("initForURL:title:target:", init_targeted_url_title as usize),
            ],
        );
    }
}

/// Builds an autoreleased `UIURLDragPreviewView` for a link and optional title.
pub(super) fn make_url_view(title_text: Id, link: Id) -> Id {
    let class = runtime::class_named("UIURLDragPreviewView");
    view_with_title_url(class, 0, title_text, link)
}

// ----- Class constructors -----

fn create_card(class: Class, title_text: Id, link: Id, raw_text: Id) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    let card = crate::apple::screens::controls::helpers::call_rect(allocated, "initWithFrame:", Rect::default());
    property_set_object(card, "title", copied(title_text));
    property_set_object(card, "url", copied(link));
    let resolved_text = if raw_text != 0 {
        copied(raw_text)
    } else if link != 0 {
        copied(display_address(link))
    } else {
        0
    };
    property_set_object(card, "urlText", resolved_text);
    rebuild_card(card);
    counted::autorelease(card)
}

fn display_address(link: Id) -> Id {
    let host = runtime::send(link, "host", &[]);
    if host != 0 && !text_of(host).is_empty() {
        return host;
    }
    runtime::send(link, "absoluteString", &[])
}

extern "C" fn view_with_title_url(class: Class, _: Sel, title_text: Id, link: Id) -> Id {
    create_card(class, title_text, link, 0)
}

extern "C" fn view_with_url(class: Class, _: Sel, link: Id) -> Id {
    create_card(class, 0, link, 0)
}

extern "C" fn view_with_title_text(class: Class, _: Sel, title_text: Id, raw_text: Id) -> Id {
    create_card(class, title_text, 0, raw_text)
}

extern "C" fn view_with_text(class: Class, _: Sel, raw_text: Id) -> Id {
    create_card(class, 0, 0, raw_text)
}

// ----- Properties -----

extern "C" fn title(this: Id, _: Sel) -> Id {
    get_id(this, "title")
}

extern "C" fn set_title(this: Id, _: Sel, value: Id) {
    property_set_object(this, "title", copied(value));
    rebuild_card(this);
}

extern "C" fn url(this: Id, _: Sel) -> Id {
    get_id(this, "url")
}

extern "C" fn set_url(this: Id, _: Sel, value: Id) {
    property_set_object(this, "url", copied(value));
    if value != 0 {
        property_set_object(this, "urlText", copied(display_address(value)));
    }
    rebuild_card(this);
}

extern "C" fn url_text(this: Id, _: Sel) -> Id {
    get_id(this, "urlText")
}

extern "C" fn set_url_text(this: Id, _: Sel, value: Id) {
    property_set_object(this, "urlText", copied(value));
    rebuild_card(this);
}

// ----- Card layout -----

fn rebuild_card(card: Id) {
    for key in ["titleLabel", "addressLabel"] {
        let old = get_id(card, key);
        if old != 0 {
            runtime::send(old, "removeFromSuperview", &[]);
            property_set_object(card, key, 0);
        }
    }
    runtime::send(card, "setBackgroundColor:", &[shade_color(CARD_FILL)]);
    let layer = runtime::send(card, "layer", &[]);
    send_struct(layer, "setCornerRadius:", CORNER_RADIUS);
    runtime::send(card, "setClipsToBounds:", &[1]);

    let title_words = text_of(get_id(card, "title"));
    let address_words = text_of(get_id(card, "urlText"));
    let mut y = PADDING_Y;
    let mut content_width = MIN_WIDTH;

    if !title_words.is_empty() {
        let label = make_label(&title_words, BOLD_FONT, TITLE_SIZE, TITLE_COLOR);
        let fitted = crate::apple::screens::controls::helpers::frame_of(label);
        let width = fitted.size.width.min(MAX_WIDTH - PADDING_X * 2.0);
        let height = fitted.size.height.max(TITLE_SIZE + 4.0);
        send_struct(label, "setFrame:", Rect::new(PADDING_X, y, width, height));
        runtime::send(card, "addSubview:", &[label]);
        property_set_object(card, "titleLabel", label);
        counted::release(label);
        content_width = content_width.max(width);
        y += height + LINE_GAP;
    }

    if !address_words.is_empty() {
        let label = make_label(&address_words, SYSTEM_FONT, ADDRESS_SIZE, ADDRESS_COLOR);
        let fitted = crate::apple::screens::controls::helpers::frame_of(label);
        let width = fitted.size.width.min(MAX_WIDTH - PADDING_X * 2.0);
        let height = fitted.size.height.max(ADDRESS_SIZE + 4.0);
        send_struct(label, "setFrame:", Rect::new(PADDING_X, y, width, height));
        runtime::send(card, "addSubview:", &[label]);
        property_set_object(card, "addressLabel", label);
        counted::release(label);
        content_width = content_width.max(width);
        y += height;
    } else if title_words.is_empty() {
        y += TITLE_SIZE + 4.0;
    }

    let total_width = (content_width + PADDING_X * 2.0).min(MAX_WIDTH);
    let total_height = y + PADDING_Y;
    send_struct(card, "setFrame:", Rect::new(0.0, 0.0, total_width, total_height));
}

fn make_label(words: &str, weight: &str, size: f64, color: Shade) -> Id {
    let label = new_view_named("UILabel", Rect::default());
    runtime::send(label, "setText:", &[string::hand_out(words)]);
    runtime::send(label, "setFont:", &[font(weight, size)]);
    runtime::send(label, "setTextColor:", &[shade_color(color)]);
    runtime::send(label, "sizeToFit", &[]);
    label
}

// ----- UITargetedDragPreview URL initializers -----

extern "C" fn init_targeted_url(this: Id, selector: Sel, link: Id, target: Id) -> Id {
    init_targeted_url_title(this, selector, link, 0, target)
}

extern "C" fn init_targeted_url_title(this: Id, _: Sel, link: Id, title_text: Id, target: Id) -> Id {
    let card = make_url_view(title_text, link);
    let parameters = counted::autorelease(runtime::send(
        runtime::class_named("UIDragPreviewParameters"),
        "new",
        &[],
    ));
    runtime::send(this, "initWithView:parameters:target:", &[card, parameters, target])
}

extern "C" fn targeted_for_url(class: Class, _: Sel, link: Id, target: Id) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(allocated, "initForURL:target:", &[link, target]))
}

extern "C" fn targeted_for_url_title(class: Class, _: Sel, link: Id, title_text: Id, target: Id) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(
        allocated,
        "initForURL:title:target:",
        &[link, title_text, target],
    ))
}
