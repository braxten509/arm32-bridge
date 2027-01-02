//! `UIDocumentInteractionController`: file UTI/name/icon metadata, Quick Look preview, and action menus.
//!
//! Used by `super::register_late`. Uses `super::{document_overlay, helpers, phone_documents, phone_share}`,
//! `screens::views`, `core_data::{collections, run_loop, string}`, `graphics::{drawing, geometry}`,
//! `services::phone_services`, `shared`, and `apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, URL/UTI/name/icon properties, presenting previews,
//! presenting options and open-in menus, and dismissing overlays.

use std::path::Path;

use super::document_overlay::{
    build_menu_overlay, build_preview_overlay, overlay_layout_subviews, PreviewPayload, OVERLAY_CLASS,
};
use super::helpers::{copied, get_id, tell, text_of, view_class, OBJECT_INSTANCE_SIZE};
use super::phone_documents::mime_of;
use super::phone_share::{self, SERVICE};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::drawing::symbol_picture;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views::key_window;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const MENU_NONE: u64 = 0;
const MENU_OPTIONS: u64 = 1;
const MENU_OPEN_IN: u64 = 2;

const MAX_TEXT_PREVIEW_BYTES: usize = 65_536;

/// Registers `UIDocumentInteractionController` and its overlay view.
pub(super) fn register() {
    let controller = define_class("UIDocumentInteractionController", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(controller, &[("interactionControllerWithURL:", with_url as usize)]);
    methods(
        controller,
        &[
            ("URL", url as usize),
            ("setURL:", set_url as usize),
            ("UTI", uti as usize),
            ("setUTI:", set_uti as usize),
            ("name", name as usize),
            ("setName:", set_name as usize),
            ("annotation", annotation as usize),
            ("setAnnotation:", set_annotation as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("icons", icons as usize),
            ("gestureRecognizers", gesture_recognizers as usize),
            ("presentPreviewAnimated:", present_preview as usize),
            (
                "presentOptionsMenuFromRect:inView:animated:",
                present_options_from_rect as usize,
            ),
            (
                "presentOptionsMenuFromBarButtonItem:animated:",
                present_options_from_item as usize,
            ),
            (
                "presentOpenInMenuFromRect:inView:animated:",
                present_open_in_from_rect as usize,
            ),
            (
                "presentOpenInMenuFromBarButtonItem:animated:",
                present_open_in_from_item as usize,
            ),
            ("dismissPreviewAnimated:", dismiss_preview as usize),
            ("dismissMenuAnimated:", dismiss_menu as usize),
        ],
    );
    let overlay = view_class(OVERLAY_CLASS, "UIView");
    methods(
        overlay,
        &[
            ("_documentClosePreview:", close_preview_tapped as usize),
            ("_documentQuickLook:", quick_look_tapped as usize),
            ("_documentCopy:", copy_tapped as usize),
            ("_documentShareOut:", share_out_tapped as usize),
            ("_documentCancelMenu:", cancel_menu_tapped as usize),
            ("layoutSubviews", overlay_layout_subviews as usize),
        ],
    );
}

// ----- Properties -----

extern "C" fn with_url(class: Class, _: Sel, file_url: Id) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    set_url(made, 0, file_url);
    counted::autorelease(made)
}

extern "C" fn url(this: Id, _: Sel) -> Id {
    get_id(this, "URL")
}

extern "C" fn set_url(this: Id, _: Sel, file_url: Id) {
    property_set_object(this, "URL", file_url);
}

fn file_path(this: Id) -> String {
    let link = get_id(this, "URL");
    if link == 0 {
        return String::new();
    }
    text_of(runtime::send(link, "path", &[]))
}

fn uti_for_path(path: &str) -> &'static str {
    let extension = Path::new(path)
        .extension()
        .and_then(|part| part.to_str())
        .map(|part| part.to_ascii_lowercase());
    match extension.as_deref() {
        Some("pdf") => "com.adobe.pdf",
        Some("png") => "public.png",
        Some("jpg") | Some("jpeg") => "public.jpeg",
        Some("gif") => "com.compuserve.gif",
        Some("webp") => "org.webmproject.webp",
        Some("txt") | Some("log") | Some("md") => "public.plain-text",
        Some("html") | Some("htm") => "public.html",
        Some("json") => "public.json",
        Some("xml") | Some("plist") => "public.xml",
        Some("mp4") | Some("m4v") => "public.mpeg-4",
        Some("mov") => "com.apple.quicktime-movie",
        Some("mp3") => "public.mp3",
        Some("wav") => "com.microsoft.waveform-audio",
        Some("zip") => "public.zip-archive",
        _ => "public.data",
    }
}

extern "C" fn uti(this: Id, _: Sel) -> Id {
    let explicit = get_id(this, "UTI");
    if explicit != 0 {
        return explicit;
    }
    let path = file_path(this);
    if path.is_empty() {
        return 0;
    }
    string::hand_out(uti_for_path(&path))
}

extern "C" fn set_uti(this: Id, _: Sel, value: Id) {
    property_set_object(this, "UTI", copied(value));
}

extern "C" fn name(this: Id, _: Sel) -> Id {
    let explicit = get_id(this, "name");
    if explicit != 0 {
        return explicit;
    }
    let path = file_path(this);
    let file_name = Path::new(&path)
        .file_name()
        .and_then(|part| part.to_str())
        .unwrap_or("");
    if file_name.is_empty() {
        0
    } else {
        string::hand_out(file_name)
    }
}

extern "C" fn set_name(this: Id, _: Sel, value: Id) {
    property_set_object(this, "name", copied(value));
}

extern "C" fn annotation(this: Id, _: Sel) -> Id {
    get_id(this, "annotation")
}

extern "C" fn set_annotation(this: Id, _: Sel, value: Id) {
    property_set_object(this, "annotation", value);
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

extern "C" fn icons(_this: Id, _: Sel) -> Id {
    let small = symbol_picture("doc", 32.0, 0.0);
    let large = symbol_picture("doc", 64.0, 0.0);
    let mut pictures = Vec::new();
    if small != 0 {
        pictures.push(small);
    }
    if large != 0 {
        pictures.push(large);
    }
    collections::array_autoreleased(&pictures)
}

extern "C" fn gesture_recognizers(this: Id, _: Sel) -> Id {
    let stored = get_id(this, "documentGestures");
    if stored != 0 {
        return stored;
    }
    let list = collections::array_from(&[]);
    property_set_object(this, "documentGestures", list);
    counted::release(list);
    get_id(this, "documentGestures")
}

// ----- Preview -----

fn load_preview_payload(path: &str) -> Option<PreviewPayload> {
    if path.is_empty() || !Path::new(path).is_file() {
        return None;
    }
    let image = runtime::send(
        runtime::class_named("UIImage"),
        "imageWithContentsOfFile:",
        &[string::hand_out(path)],
    );
    if image != 0 {
        return Some(PreviewPayload::Image(image));
    }
    let bytes = std::fs::read(path).ok()?;
    let slice = &bytes[..bytes.len().min(MAX_TEXT_PREVIEW_BYTES)];
    let text = std::str::from_utf8(slice).ok()?;
    Some(PreviewPayload::Text(text.to_string()))
}

extern "C" fn present_preview(this: Id, _: Sel, _animated: u8) -> bool {
    let path = file_path(this);
    let Some(payload) = load_preview_payload(&path) else {
        return false;
    };
    let listener = delegate(this, 0);
    let host_controller =
        if listener != 0 && runtime::responds(listener, "documentInteractionControllerViewControllerForPreview:") {
            runtime::send(
                listener,
                "documentInteractionControllerViewControllerForPreview:",
                &[this],
            )
        } else {
            0
        };
    let window = key_window();
    if host_controller == 0 || window == 0 {
        return false;
    }
    dismiss_preview_internal(this);
    tell(listener, "documentInteractionControllerWillBeginPreview:", &[this]);

    let title_text = text_of(name(this, 0));
    let overlay = build_preview_overlay(this, window, &title_text, payload);

    runtime::send(window, "addSubview:", &[overlay]);
    property_set_object(this, "documentPreviewOverlay", overlay);
    counted::release(overlay);
    true
}

fn dismiss_preview_internal(this: Id) {
    let overlay = get_id(this, "documentPreviewOverlay");
    if overlay == 0 {
        return;
    }
    runtime::send(overlay, "removeFromSuperview", &[]);
    property_set_object(this, "documentPreviewOverlay", 0);
    tell(
        delegate(this, 0),
        "documentInteractionControllerDidEndPreview:",
        &[this],
    );
}

extern "C" fn dismiss_preview(this: Id, _: Sel, _animated: u8) {
    dismiss_preview_internal(this);
}

// ----- Options and Open-In menus -----

fn show_menu(this: Id, kind: u64) -> bool {
    let path = file_path(this);
    let window = key_window();
    if path.is_empty() || window == 0 {
        return false;
    }
    // As on an iPhone, the menu doesn't show when no app can open the file.
    let words = [path.clone(), mime_of_controller(this)];
    let opens = phone_share::on_phone()
        && phone_services::ask_now(SERVICE, "can_view", &[&words[0], &words[1]]).as_deref() == Some("1");
    if kind == MENU_OPEN_IN && phone_share::on_phone() && !opens {
        return false;
    }
    dismiss_menu_internal(this);
    let listener = delegate(this, 0);
    let will_message = if kind == MENU_OPTIONS {
        "documentInteractionControllerWillPresentOptionsMenu:"
    } else {
        "documentInteractionControllerWillPresentOpenInMenu:"
    };
    tell(listener, will_message, &[this]);

    let mut rows: Vec<(&str, &str)> = Vec::new();
    if kind == MENU_OPTIONS && load_preview_payload(&path).is_some() {
        rows.push(("Quick Look", "_documentQuickLook:"));
    }
    if opens {
        rows.push(("Open in…", "_documentShareOut:"));
    }
    rows.push(("Copy", "_documentCopy:"));

    let overlay = build_menu_overlay(this, window, &rows);
    runtime::send(window, "addSubview:", &[overlay]);
    property_set_object(this, "documentMenuOverlay", overlay);
    property_set(this, "documentMenuKind", kind);
    counted::release(overlay);
    true
}

fn dismiss_menu_internal(this: Id) {
    let overlay = get_id(this, "documentMenuOverlay");
    if overlay == 0 {
        return;
    }
    let kind = property_get(this, "documentMenuKind").unwrap_or(MENU_NONE);
    runtime::send(overlay, "removeFromSuperview", &[]);
    property_set_object(this, "documentMenuOverlay", 0);
    property_set(this, "documentMenuKind", MENU_NONE);
    let did_message = if kind == MENU_OPTIONS {
        "documentInteractionControllerDidDismissOptionsMenu:"
    } else {
        "documentInteractionControllerDidDismissOpenInMenu:"
    };
    tell(delegate(this, 0), did_message, &[this]);
}

extern "C" fn present_options_from_rect(this: Id, _: Sel, _area: Rect, _view: Id, _animated: u8) -> bool {
    show_menu(this, MENU_OPTIONS)
}

extern "C" fn present_options_from_item(this: Id, _: Sel, _item: Id, _animated: u8) -> bool {
    show_menu(this, MENU_OPTIONS)
}

extern "C" fn present_open_in_from_rect(this: Id, _: Sel, _area: Rect, _view: Id, _animated: u8) -> bool {
    show_menu(this, MENU_OPEN_IN)
}

extern "C" fn present_open_in_from_item(this: Id, _: Sel, _item: Id, _animated: u8) -> bool {
    show_menu(this, MENU_OPEN_IN)
}

extern "C" fn dismiss_menu(this: Id, _: Sel, _animated: u8) {
    dismiss_menu_internal(this);
}

// ----- Overlay actions -----

extern "C" fn close_preview_tapped(overlay: Id, _: Sel, _sender: Id) {
    let owner = property_get(overlay, "documentOwner").unwrap_or(0) as Id;
    if owner != 0 {
        dismiss_preview_internal(owner);
    }
}

extern "C" fn quick_look_tapped(overlay: Id, _: Sel, _sender: Id) {
    let owner = property_get(overlay, "documentOwner").unwrap_or(0) as Id;
    if owner != 0 {
        dismiss_menu_internal(owner);
        present_preview(owner, 0, 1);
    }
}

extern "C" fn copy_tapped(overlay: Id, _: Sel, _sender: Id) {
    let owner = property_get(overlay, "documentOwner").unwrap_or(0) as Id;
    if owner == 0 {
        return;
    }
    let listener = delegate(owner, 0);
    let copy_selector = runtime::sel("copy:");
    let handled = listener != 0
        && runtime::responds(listener, "documentInteractionController:canPerformAction:")
        && runtime::send(
            listener,
            "documentInteractionController:canPerformAction:",
            &[owner, copy_selector],
        ) & 0xFF
            != 0
        && runtime::responds(listener, "documentInteractionController:performAction:")
        && runtime::send(
            listener,
            "documentInteractionController:performAction:",
            &[owner, copy_selector],
        ) & 0xFF
            != 0;
    if !handled {
        let board = runtime::send(runtime::class_named("UIPasteboard"), "generalPasteboard", &[]);
        let link = get_id(owner, "URL");
        if board != 0 && link != 0 {
            runtime::send(board, "setURL:", &[link]);
        }
    }
    dismiss_menu_internal(owner);
}

fn mime_of_controller(this: Id) -> String {
    mime_of(&text_of(uti(this, 0)))
}

/// Hands the file to an app of the phone that the player picks.
extern "C" fn share_out_tapped(overlay: Id, _: Sel, _sender: Id) {
    let owner = property_get(overlay, "documentOwner").unwrap_or(0) as Id;
    if owner == 0 {
        return;
    }
    let words = [file_path(owner), mime_of_controller(owner)];
    counted::retain(owner);
    dismiss_menu_internal(owner);
    let sent = phone_services::ask_and_wait_for_news(SERVICE, "view", &[&words[0], &words[1]], None, move |news| {
        run_loop::later::later(move || shared_out(owner, news));
    });
    if !sent {
        counted::release(owner);
    }
}

/// Tells the delegate which app the file went to, when the player chose one.
fn shared_out(owner: Id, news: Option<News>) {
    let app = news
        .filter(|news| news.event == "done")
        .and_then(|news| news.words.first().cloned());
    if let Some(app) = app {
        let app = string::hand_out(&app);
        let listener = delegate(owner, 0);
        tell(
            listener,
            "documentInteractionController:willBeginSendingToApplication:",
            &[owner, app],
        );
        tell(
            listener,
            "documentInteractionController:didEndSendingToApplication:",
            &[owner, app],
        );
    }
    counted::release(owner);
}

extern "C" fn cancel_menu_tapped(overlay: Id, _: Sel, _sender: Id) {
    let owner = property_get(overlay, "documentOwner").unwrap_or(0) as Id;
    if owner != 0 {
        dismiss_menu_internal(owner);
    }
}
