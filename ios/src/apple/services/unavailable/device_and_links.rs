//! DeviceCheck (`DCDevice`) and LinkPresentation (`LPLinkMetadata`, `LPMetadataProvider`, `LPLinkView`).
//!
//! Used by `super::register`. `DCDevice` reports unsupported (`isSupported == NO`) and fails
//! token generation with `DCErrorFeatureUnsupported`.
//!
//! `LPLinkMetadata` stores, copies, and securely archives link metadata; `LPMetadataProvider`
//! loads local file URLs (extracting `<title>`) or returns `LPErrorMetadataFetchFailed`/Cancelled;
//! `LPLinkView` renders the link title and host in a `UIView`.
//!
//! Uses `super::super::extras`, `crate::apple::core_data::string`,
//! `crate::apple::graphics::geometry::Rect`, `crate::apple::shared::{counted, done_blocks, object,
//! properties, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: error constants, `register`, `DCDevice`, `LPLinkMetadata`,
//! `LPMetadataProvider`, and `LPLinkView`.

use std::sync::OnceLock;

use super::super::extras;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks, stubs};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_SIZE: usize = 8;
const DEVICE_CHECK_ERROR_DOMAIN: &str = "com.apple.devicecheck.error";
/// `DCErrorFeatureUnsupported`.
const DEVICE_CHECK_UNSUPPORTED: isize = 1;
const LINK_ERROR_DOMAIN: &str = "LPErrorDomain";
/// `LPErrorMetadataFetchFailed` and `LPErrorMetadataFetchCancelled`.
const LINK_ERROR_FETCH_FAILED: isize = 2;
const LINK_ERROR_FETCH_CANCELLED: isize = 3;
const DEFAULT_FETCH_TIMEOUT: f64 = 30.0;

const METADATA_KEYS: [&str; 7] = [
    "originalURL",
    "URL",
    "title",
    "iconProvider",
    "imageProvider",
    "remoteVideoURL",
    "videoProvider",
];

/// Registers `DCDevice`, `LPLinkMetadata`, `LPMetadataProvider`, and `LPLinkView`.
pub(super) fn register() {
    register_device_check();
    register_link_metadata();
    register_metadata_provider();
    register_link_view();
}

fn register_device_check() {
    let device = define_class("DCDevice", "NSObject", OBJECT_SIZE);
    class_methods(device, &[("currentDevice", device_current as usize)]);
    methods(
        device,
        &[
            ("isSupported", stubs::return_false as usize),
            ("generateTokenWithCompletionHandler:", device_generate_token as usize),
        ],
    );
}

fn register_link_metadata() {
    let metadata = define_class("LPLinkMetadata", "NSObject", OBJECT_SIZE);
    class_methods(metadata, &[("supportsSecureCoding", stubs::return_true as usize)]);
    methods(
        metadata,
        &[
            ("originalURL", metadata_original_url as usize),
            ("setOriginalURL:", metadata_set_original_url as usize),
            ("URL", metadata_url as usize),
            ("setURL:", metadata_set_url as usize),
            ("title", metadata_title as usize),
            ("setTitle:", metadata_set_title as usize),
            ("iconProvider", metadata_icon_provider as usize),
            ("setIconProvider:", metadata_set_icon_provider as usize),
            ("imageProvider", metadata_image_provider as usize),
            ("setImageProvider:", metadata_set_image_provider as usize),
            ("remoteVideoURL", metadata_remote_video_url as usize),
            ("setRemoteVideoURL:", metadata_set_remote_video_url as usize),
            ("videoProvider", metadata_video_provider as usize),
            ("setVideoProvider:", metadata_set_video_provider as usize),
            ("copyWithZone:", metadata_copy as usize),
            ("encodeWithCoder:", metadata_encode as usize),
            ("initWithCoder:", metadata_decode as usize),
        ],
    );
}

fn register_metadata_provider() {
    let provider = define_class("LPMetadataProvider", "NSObject", OBJECT_SIZE);
    methods(
        provider,
        &[
            ("shouldFetchSubresources", provider_should_fetch_subresources as usize),
            (
                "setShouldFetchSubresources:",
                provider_set_should_fetch_subresources as usize,
            ),
            ("timeout", provider_timeout as usize),
            ("setTimeout:", provider_set_timeout as usize),
            (
                "startFetchingMetadataForURL:completionHandler:",
                provider_start_url as usize,
            ),
            (
                "startFetchingMetadataForRequest:completionHandler:",
                provider_start_request as usize,
            ),
            ("cancel", provider_cancel as usize),
        ],
    );
}

fn register_link_view() {
    let view = define_class("LPLinkView", "UIView", OBJECT_SIZE);
    methods(
        view,
        &[
            ("initWithURL:", link_view_init_with_url as usize),
            ("initWithMetadata:", link_view_init_with_metadata as usize),
            ("metadata", link_view_metadata as usize),
            ("setMetadata:", link_view_set_metadata as usize),
        ],
    );
}

// ----- DeviceCheck -----

extern "C" fn device_current(_: Class, _: Sel) -> Id {
    static CURRENT: OnceLock<Id> = OnceLock::new();
    *CURRENT.get_or_init(|| runtime::alloc_instance(runtime::class_named("DCDevice")))
}

extern "C" fn device_generate_token(_this: Id, _: Sel, completion: usize) {
    let error = extras::error(
        DEVICE_CHECK_ERROR_DOMAIN,
        DEVICE_CHECK_UNSUPPORTED,
        "DeviceCheck is not supported on this device.",
    );
    done_blocks::tell_words(completion, [0, error, 0], vec![error]);
}

// ----- LPLinkMetadata -----

fn stored_object(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn set_retained_copy(this: Id, key: &'static str, value: Id) {
    if value == 0 {
        property_set_object(this, key, 0);
        return;
    }
    let copied = if runtime::responds(value, "copy") {
        runtime::send(value, "copy", &[])
    } else {
        counted::retain(value)
    };
    property_set_object(this, key, copied);
    counted::release(copied);
}

extern "C" fn metadata_original_url(this: Id, _: Sel) -> Id {
    stored_object(this, "originalURL")
}

extern "C" fn metadata_set_original_url(this: Id, _: Sel, value: Id) {
    set_retained_copy(this, "originalURL", value);
}

extern "C" fn metadata_url(this: Id, _: Sel) -> Id {
    stored_object(this, "URL")
}

extern "C" fn metadata_set_url(this: Id, _: Sel, value: Id) {
    set_retained_copy(this, "URL", value);
}

extern "C" fn metadata_title(this: Id, _: Sel) -> Id {
    stored_object(this, "title")
}

extern "C" fn metadata_set_title(this: Id, _: Sel, value: Id) {
    set_retained_copy(this, "title", value);
}

extern "C" fn metadata_icon_provider(this: Id, _: Sel) -> Id {
    stored_object(this, "iconProvider")
}

extern "C" fn metadata_set_icon_provider(this: Id, _: Sel, value: Id) {
    property_set_object(this, "iconProvider", value);
}

extern "C" fn metadata_image_provider(this: Id, _: Sel) -> Id {
    stored_object(this, "imageProvider")
}

extern "C" fn metadata_set_image_provider(this: Id, _: Sel, value: Id) {
    property_set_object(this, "imageProvider", value);
}

extern "C" fn metadata_remote_video_url(this: Id, _: Sel) -> Id {
    stored_object(this, "remoteVideoURL")
}

extern "C" fn metadata_set_remote_video_url(this: Id, _: Sel, value: Id) {
    set_retained_copy(this, "remoteVideoURL", value);
}

extern "C" fn metadata_video_provider(this: Id, _: Sel) -> Id {
    stored_object(this, "videoProvider")
}

extern "C" fn metadata_set_video_provider(this: Id, _: Sel, value: Id) {
    property_set_object(this, "videoProvider", value);
}

extern "C" fn metadata_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let copy = runtime::alloc_instance(runtime::send(this, "class", &[]));
    for key in METADATA_KEYS {
        let value = stored_object(this, key);
        if value != 0 {
            property_set_object(copy, key, value);
        }
    }
    copy
}

extern "C" fn metadata_encode(this: Id, _: Sel, coder: Id) {
    if coder == 0 {
        return;
    }
    for key in ["originalURL", "URL", "title", "remoteVideoURL"] {
        let value = stored_object(this, key);
        if value != 0 {
            runtime::send(coder, "encodeObject:forKey:", &[value, string::hand_out(key)]);
        }
    }
}

extern "C" fn metadata_decode(this: Id, _: Sel, coder: Id) -> Id {
    if coder != 0 {
        let url_class = runtime::class_named("NSURL");
        let string_class = runtime::class_named("NSString");
        for (key, class) in [
            ("originalURL", url_class),
            ("URL", url_class),
            ("title", string_class),
            ("remoteVideoURL", url_class),
        ] {
            let decoded = runtime::send(coder, "decodeObjectOfClass:forKey:", &[class, string::hand_out(key)]);
            if decoded != 0 {
                property_set_object(this, key, decoded);
            }
        }
    }
    this
}

// ----- LPMetadataProvider -----

extern "C" fn provider_should_fetch_subresources(this: Id, _: Sel) -> bool {
    property_get(this, "shouldFetchSubresources").unwrap_or(1) != 0
}

extern "C" fn provider_set_should_fetch_subresources(this: Id, _: Sel, value: u8) {
    property_set(this, "shouldFetchSubresources", u64::from(value != 0));
}

extern "C" fn provider_timeout(this: Id, _: Sel) -> f64 {
    property_get(this, "timeout")
        .map(f64::from_bits)
        .unwrap_or(DEFAULT_FETCH_TIMEOUT)
}

extern "C" fn provider_set_timeout(this: Id, _: Sel, value: f64) {
    property_set(this, "timeout", value.to_bits());
}

extern "C" fn provider_cancel(this: Id, _: Sel) {
    property_set(this, "cancelled", 1);
}

extern "C" fn provider_start_request(this: Id, selector: Sel, request: Id, completion: usize) {
    let url = if request != 0 {
        runtime::send(request, "URL", &[])
    } else {
        0
    };
    provider_start_url(this, selector, url, completion);
}

extern "C" fn provider_start_url(this: Id, _: Sel, url: Id, completion: usize) {
    if property_get(this, "cancelled").unwrap_or(0) != 0 {
        let error = extras::error(
            LINK_ERROR_DOMAIN,
            LINK_ERROR_FETCH_CANCELLED,
            "Metadata fetch cancelled.",
        );
        done_blocks::tell_words(completion, [0, error, 0], vec![error]);
        return;
    }
    if url == 0 {
        let error = extras::error(LINK_ERROR_DOMAIN, LINK_ERROR_FETCH_FAILED, "URL must not be nil.");
        done_blocks::tell_words(completion, [0, error, 0], vec![error]);
        return;
    }
    let is_file = runtime::send(url, "isFileURL", &[]) & 0xFF != 0;
    if is_file {
        let path_object = runtime::send(url, "path", &[]);
        if path_object != 0 {
            let path = string::get(path_object);
            if let Ok(contents) = std::fs::read_to_string(&path) {
                let metadata = runtime::alloc_instance(runtime::class_named("LPLinkMetadata"));
                set_retained_copy(metadata, "originalURL", url);
                set_retained_copy(metadata, "URL", url);
                let title_text = extract_html_title(&contents).unwrap_or_else(|| {
                    std::path::Path::new(&path)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("")
                        .to_string()
                });
                let title = string::make(&title_text);
                property_set_object(metadata, "title", title);
                counted::release(title);
                done_blocks::tell_words(completion, [metadata, 0, 0], vec![metadata]);
                return;
            }
        }
    }
    let error = extras::error(LINK_ERROR_DOMAIN, LINK_ERROR_FETCH_FAILED, "Metadata fetch failed.");
    done_blocks::tell_words(completion, [0, error, 0], vec![error]);
}

/// Extracts `<title>...</title>` text from an HTML document, if present.
fn extract_html_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let start = open + lower[open..].find('>')? + 1;
    let close = start + lower[start..].find("</title>")?;
    let title = html[start..close].trim();
    (!title.is_empty()).then(|| title.to_string())
}

// ----- LPLinkView -----

fn init_link_view_base(this: Id) -> Id {
    type InitWithFrame = extern "C" fn(Id, Sel, Rect) -> Id;
    let selector = runtime::sel("initWithFrame:");
    let view_class = runtime::class_named("UIView");
    let frame = Rect {
        origin: Point::default(),
        size: Size {
            width: 240.0,
            height: 64.0,
        },
    };
    let implementation = runtime::lock().lookup(view_class, selector);
    if let Some(implementation) = implementation {
        let init: InitWithFrame = unsafe { std::mem::transmute(implementation) };
        init(this, selector, frame)
    } else {
        this
    }
}

extern "C" fn link_view_init_with_url(this: Id, _: Sel, url: Id) -> Id {
    let this = init_link_view_base(this);
    if this == 0 {
        return 0;
    }
    let metadata = runtime::alloc_instance(runtime::class_named("LPLinkMetadata"));
    if url != 0 {
        set_retained_copy(metadata, "originalURL", url);
        set_retained_copy(metadata, "URL", url);
    }
    link_view_set_metadata(this, 0, metadata);
    counted::release(metadata);
    this
}

extern "C" fn link_view_init_with_metadata(this: Id, _: Sel, metadata: Id) -> Id {
    let this = init_link_view_base(this);
    if this == 0 {
        return 0;
    }
    link_view_set_metadata(this, 0, metadata);
    this
}

extern "C" fn link_view_metadata(this: Id, _: Sel) -> Id {
    stored_object(this, "metadata")
}

extern "C" fn link_view_set_metadata(this: Id, _: Sel, metadata: Id) {
    set_retained_copy(this, "metadata", metadata);
    let label = match stored_object(this, "titleLabel") {
        0 => {
            let label = runtime::send(
                runtime::send(runtime::class_named("UILabel"), "alloc", &[]),
                "init",
                &[],
            );
            if label != 0 {
                runtime::send(this, "addSubview:", &[label]);
                property_set_object(this, "titleLabel", label);
                counted::release(label);
            }
            label
        }
        existing => existing,
    };
    if label == 0 {
        return;
    }
    let display = if metadata != 0 {
        let title = metadata_title(metadata, 0);
        if title != 0 && !string::get(title).is_empty() {
            title
        } else {
            let url = match metadata_url(metadata, 0) {
                0 => metadata_original_url(metadata, 0),
                found => found,
            };
            if url != 0 {
                runtime::send(url, "absoluteString", &[])
            } else {
                string::hand_out("")
            }
        }
    } else {
        string::hand_out("")
    };
    runtime::send(label, "setText:", &[display]);
}
