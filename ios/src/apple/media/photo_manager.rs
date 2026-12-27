//! Stand-in for Apple's PhotoKit image manager and request options, reporting denied access.
//!
//! Used by `crate::apple::register` to provide `PHImageManager`, `PHImageRequestOptions`,
//! `PHVideoRequestOptions`, and `PHImageManagerMaximumSize`. Because this host has no photo
//! library access, every asset request delivers `nil` with a `PHPhotosErrorDomain` access-denied
//! error, matching an iPhone where Photos permission was denied.
//!
//! Uses `crate::apple::core_data::{collections, run_loop, string}`,
//! `crate::apple::graphics::geometry::{Point, Rect, Size}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: error/size constants and request tracking, `register`, options
//! properties and copying, and `PHImageManager` request/cancellation handlers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, Registry};

const OBJECT_INSTANCE_SIZE: usize = 8;
const PHOTOS_ERROR_DOMAIN: &str = "PHPhotosErrorDomain";
/// `PHPhotosErrorAccessUserDenied` (`3311`).
const ACCESS_USER_DENIED: isize = 3311;
/// `PHImageRequestOptionsResizeModeFast`, the documented default for `PHImageRequestOptions`.
const RESIZE_MODE_FAST: isize = 1;
/// `UIImageOrientationUp`.
const UI_IMAGE_ORIENTATION_UP: isize = 0;
/// `kCGImagePropertyOrientationUp`.
const IMAGE_PROPERTY_ORIENTATION_UP: u32 = 1;
const BOOL_BYTE_MASK: usize = 0xFF;
const PROGRESS_HANDLER_KEY: &str = "progressHandler";

/// Pending asynchronous request IDs mapped to whether `cancelImageRequest:` cancelled them.
static PENDING_REQUESTS: Mutex<Option<HashMap<i32, bool>>> = Mutex::new(None);
static NEXT_REQUEST_ID: AtomicI32 = AtomicI32::new(1);

#[derive(Clone, Copy)]
enum DeliveryKind {
    /// `(id result, NSDictionary *info)` for image, live photo, player item, and export session.
    ObjectAndInfo,
    /// `(NSData *imageData, NSString *dataUTI, UIImageOrientation orientation, NSDictionary *info)`.
    ImageData,
    /// `(NSData *imageData, NSString *dataUTI, CGImagePropertyOrientation orientation, NSDictionary *info)`.
    ImageDataAndOrientation,
    /// `(AVAsset *asset, AVAudioMix *audioMix, NSDictionary *info)`.
    VideoAsset,
}

/// Registers `PHImageManager`, `PHImageRequestOptions`, `PHVideoRequestOptions`, and
/// `PHImageManagerMaximumSize`.
pub fn register(registry: &mut Registry) {
    registry.data(
        "PHImageManagerMaximumSize",
        leak(Size {
            width: -1.0,
            height: -1.0,
        }),
    );

    let image_options = counted_options_class("PHImageRequestOptions");
    methods(
        image_options,
        &[
            ("version", options_version as usize),
            ("setVersion:", options_set_version as usize),
            ("deliveryMode", options_delivery_mode as usize),
            ("setDeliveryMode:", options_set_delivery_mode as usize),
            ("resizeMode", image_options_resize_mode as usize),
            ("setResizeMode:", image_options_set_resize_mode as usize),
            ("normalizedCropRect", image_options_crop_rect as usize),
            ("setNormalizedCropRect:", image_options_set_crop_rect as usize),
            ("isNetworkAccessAllowed", options_network_allowed as usize),
            ("setNetworkAccessAllowed:", options_set_network_allowed as usize),
            ("isSynchronous", image_options_synchronous as usize),
            ("setSynchronous:", image_options_set_synchronous as usize),
            ("progressHandler", options_progress_handler as usize),
            ("setProgressHandler:", options_set_progress_handler as usize),
            ("allowSecondaryDegradedImage", image_options_secondary_degraded as usize),
            (
                "setAllowSecondaryDegradedImage:",
                image_options_set_secondary_degraded as usize,
            ),
            ("preferHDR", image_options_prefer_high_dynamic_range as usize),
            ("setPreferHDR:", image_options_set_prefer_high_dynamic_range as usize),
            ("copyWithZone:", image_options_copy as usize),
        ],
    );

    let video_options = counted_options_class("PHVideoRequestOptions");
    methods(
        video_options,
        &[
            ("isNetworkAccessAllowed", options_network_allowed as usize),
            ("setNetworkAccessAllowed:", options_set_network_allowed as usize),
            ("version", options_version as usize),
            ("setVersion:", options_set_version as usize),
            ("deliveryMode", options_delivery_mode as usize),
            ("setDeliveryMode:", options_set_delivery_mode as usize),
            ("progressHandler", options_progress_handler as usize),
            ("setProgressHandler:", options_set_progress_handler as usize),
            ("copyWithZone:", video_options_copy as usize),
        ],
    );

    let manager = define_class("PHImageManager", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(manager, &[("defaultManager", default_manager as usize)]);
    methods(
        manager,
        &[
            (
                "requestImageForAsset:targetSize:contentMode:options:resultHandler:",
                request_image as usize,
            ),
            (
                "requestImageDataForAsset:options:resultHandler:",
                request_image_data as usize,
            ),
            (
                "requestImageDataAndOrientationForAsset:options:resultHandler:",
                request_image_data_and_orientation as usize,
            ),
            (
                "requestLivePhotoForAsset:targetSize:contentMode:options:resultHandler:",
                request_live_photo as usize,
            ),
            (
                "requestPlayerItemForVideo:options:resultHandler:",
                request_player_item as usize,
            ),
            (
                "requestExportSessionForVideo:options:exportPreset:resultHandler:",
                request_export_session as usize,
            ),
            (
                "requestAVAssetForVideo:options:resultHandler:",
                request_video_asset as usize,
            ),
            ("cancelImageRequest:", cancel_image_request as usize),
        ],
    );
}

fn counted_options_class(name: &str) -> Class {
    let class = define_class(name, "NSObject", OBJECT_INSTANCE_SIZE);
    counted::count_class(class);
    methods(
        class,
        &[
            ("init", options_init as usize),
            ("retain", options_retain as usize),
            ("release", options_release as usize),
            ("autorelease", options_autorelease as usize),
            ("retainCount", options_retain_count as usize),
        ],
    );
    class
}

fn release_progress_handler(object: Id) {
    let stored = property_get(object, PROGRESS_HANDLER_KEY).unwrap_or(0) as usize;
    if stored != 0 {
        property_set(object, PROGRESS_HANDLER_KEY, 0);
        block_release(stored as *mut BlockHeader);
    }
}

extern "C" fn options_init(this: Id, _selector: Sel) -> Id {
    if this != 0 && !counted::is_tracked(this) {
        counted::track(this, release_progress_handler);
    }
    this
}

extern "C" fn options_retain(this: Id, _selector: Sel) -> Id {
    counted::root_retain(this)
}

extern "C" fn options_release(this: Id, _selector: Sel) {
    counted::root_release(this);
}

extern "C" fn options_autorelease(this: Id, _selector: Sel) -> Id {
    counted::autorelease(this)
}

extern "C" fn options_retain_count(this: Id, _selector: Sel) -> usize {
    counted::count(this).unwrap_or(1)
}

define_property!(options_version, options_set_version, "version", isize, 0);
define_property!(
    options_delivery_mode,
    options_set_delivery_mode,
    "deliveryMode",
    isize,
    0
);
define_property!(
    image_options_resize_mode,
    image_options_set_resize_mode,
    "resizeMode",
    isize,
    RESIZE_MODE_FAST
);
define_property!(
    options_network_allowed,
    options_set_network_allowed,
    "networkAccessAllowed",
    bool,
    false
);
define_property!(
    image_options_synchronous,
    image_options_set_synchronous,
    "synchronous",
    bool,
    false
);
define_property!(
    image_options_secondary_degraded,
    image_options_set_secondary_degraded,
    "allowSecondaryDegradedImage",
    bool,
    false
);
define_property!(
    image_options_prefer_high_dynamic_range,
    image_options_set_prefer_high_dynamic_range,
    "preferHDR",
    bool,
    false
);

extern "C" fn image_options_crop_rect(this: Id, _selector: Sel) -> Rect {
    let read = |key| property_get(this, key).map(f64::from_bits).unwrap_or(0.0);
    Rect {
        origin: Point {
            x: read("cropX"),
            y: read("cropY"),
        },
        size: Size {
            width: read("cropWidth"),
            height: read("cropHeight"),
        },
    }
}

extern "C" fn image_options_set_crop_rect(this: Id, _selector: Sel, rect: Rect) {
    property_set(this, "cropX", rect.origin.x.to_bits());
    property_set(this, "cropY", rect.origin.y.to_bits());
    property_set(this, "cropWidth", rect.size.width.to_bits());
    property_set(this, "cropHeight", rect.size.height.to_bits());
}

extern "C" fn options_progress_handler(this: Id, _selector: Sel) -> usize {
    property_get(this, PROGRESS_HANDLER_KEY).unwrap_or(0) as usize
}

extern "C" fn options_set_progress_handler(this: Id, _selector: Sel, handler: usize) {
    let previous = property_get(this, PROGRESS_HANDLER_KEY).unwrap_or(0) as usize;
    if previous == handler {
        return;
    }
    let copied = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut BlockHeader) as usize
    };
    property_set(this, PROGRESS_HANDLER_KEY, copied as u64);
    if copied != 0 && !counted::is_tracked(this) {
        counted::track(this, release_progress_handler);
    }
    if previous != 0 {
        block_release(previous as *mut BlockHeader);
    }
}

extern "C" fn image_options_copy(this: Id, _selector: Sel, _zone: usize) -> Id {
    let class = runtime::send(this, "class", &[]) as Class;
    let clone = options_init(runtime::alloc_instance(class), 0);
    options_set_version(clone, 0, options_version(this, 0));
    options_set_delivery_mode(clone, 0, options_delivery_mode(this, 0));
    image_options_set_resize_mode(clone, 0, image_options_resize_mode(this, 0));
    image_options_set_crop_rect(clone, 0, image_options_crop_rect(this, 0));
    options_set_network_allowed(clone, 0, u8::from(options_network_allowed(this, 0)));
    image_options_set_synchronous(clone, 0, u8::from(image_options_synchronous(this, 0)));
    image_options_set_secondary_degraded(clone, 0, u8::from(image_options_secondary_degraded(this, 0)));
    image_options_set_prefer_high_dynamic_range(clone, 0, u8::from(image_options_prefer_high_dynamic_range(this, 0)));
    options_set_progress_handler(clone, 0, options_progress_handler(this, 0));
    clone
}

extern "C" fn video_options_copy(this: Id, _selector: Sel, _zone: usize) -> Id {
    let class = runtime::send(this, "class", &[]) as Class;
    let clone = options_init(runtime::alloc_instance(class), 0);
    options_set_network_allowed(clone, 0, u8::from(options_network_allowed(this, 0)));
    options_set_version(clone, 0, options_version(this, 0));
    options_set_delivery_mode(clone, 0, options_delivery_mode(this, 0));
    options_set_progress_handler(clone, 0, options_progress_handler(this, 0));
    clone
}

extern "C" fn default_manager(_class: Class, _selector: Sel) -> Id {
    static INSTANCE: OnceLock<Id> = OnceLock::new();
    *INSTANCE.get_or_init(|| runtime::alloc_instance(runtime::class_named("PHImageManager")))
}

fn next_request_id() -> i32 {
    loop {
        let current = NEXT_REQUEST_ID.load(Ordering::Relaxed);
        let next = if current == i32::MAX { 1 } else { current + 1 };
        if NEXT_REQUEST_ID
            .compare_exchange(current, next, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            return current;
        }
    }
}

fn is_synchronous(options: Id) -> bool {
    options != 0 && runtime::send(options, "isSynchronous", &[]) & BOOL_BYTE_MASK != 0
}

fn result_info(request_id: i32, cancelled: bool) -> Id {
    let mut entries = vec![
        (
            string::hand_out("PHImageResultRequestIDKey"),
            collections::number_int(request_id as i64),
        ),
        (
            string::hand_out("PHImageResultIsDegradedKey"),
            collections::number_bool(false),
        ),
    ];
    if cancelled {
        entries.push((string::hand_out("PHImageCancelledKey"), collections::number_bool(true)));
    } else {
        let error = extras::error_autoreleased(PHOTOS_ERROR_DOMAIN, ACCESS_USER_DENIED, "User denied access");
        entries.push((string::hand_out("PHImageErrorKey"), error));
    }
    collections::dictionary_from(&entries)
}

fn invoke_result(handler: usize, info: Id, kind: DeliveryKind) {
    let invoke = unsafe { (*(handler as *const BlockHeader)).invoke };
    match kind {
        DeliveryKind::ObjectAndInfo => {
            let call: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
            call(handler, 0, info);
        }
        DeliveryKind::ImageData => {
            let call: extern "C" fn(usize, Id, Id, isize, Id) = unsafe { std::mem::transmute(invoke) };
            call(handler, 0, 0, UI_IMAGE_ORIENTATION_UP, info);
        }
        DeliveryKind::ImageDataAndOrientation => {
            let call: extern "C" fn(usize, Id, Id, u32, Id) = unsafe { std::mem::transmute(invoke) };
            call(handler, 0, 0, IMAGE_PROPERTY_ORIENTATION_UP, info);
        }
        DeliveryKind::VideoAsset => {
            let call: extern "C" fn(usize, Id, Id, Id) = unsafe { std::mem::transmute(invoke) };
            call(handler, 0, 0, info);
        }
    }
}

fn finish_request(synchronous: bool, handler: usize, kind: DeliveryKind) -> i32 {
    let request_id = next_request_id();
    crate::log!("PHImageManager: photo asset request {request_id} denied (no photo library access here)");
    if handler == 0 {
        return request_id;
    }
    if synchronous {
        let info = result_info(request_id, false);
        invoke_result(handler, info, kind);
        return request_id;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    if copied == 0 {
        return request_id;
    }
    PENDING_REQUESTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(request_id, false);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let cancelled = PENDING_REQUESTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|table| table.remove(&request_id))
            .unwrap_or(false);
        let info = result_info(request_id, cancelled);
        invoke_result(copied, info, kind);
        block_release(copied as *mut BlockHeader);
    })));
    request_id
}

extern "C" fn request_image(
    _this: Id,
    _selector: Sel,
    _asset: Id,
    _target_size: Size,
    _content_mode: isize,
    options: Id,
    handler: usize,
) -> i32 {
    finish_request(is_synchronous(options), handler, DeliveryKind::ObjectAndInfo)
}

extern "C" fn request_image_data(_this: Id, _selector: Sel, _asset: Id, options: Id, handler: usize) -> i32 {
    finish_request(is_synchronous(options), handler, DeliveryKind::ImageData)
}

extern "C" fn request_image_data_and_orientation(
    _this: Id,
    _selector: Sel,
    _asset: Id,
    options: Id,
    handler: usize,
) -> i32 {
    finish_request(is_synchronous(options), handler, DeliveryKind::ImageDataAndOrientation)
}

extern "C" fn request_live_photo(
    _this: Id,
    _selector: Sel,
    _asset: Id,
    _target_size: Size,
    _content_mode: isize,
    _options: Id,
    handler: usize,
) -> i32 {
    finish_request(false, handler, DeliveryKind::ObjectAndInfo)
}

extern "C" fn request_player_item(_this: Id, _selector: Sel, _asset: Id, _options: Id, handler: usize) -> i32 {
    finish_request(false, handler, DeliveryKind::ObjectAndInfo)
}

extern "C" fn request_export_session(
    _this: Id,
    _selector: Sel,
    _asset: Id,
    _options: Id,
    _export_preset: Id,
    handler: usize,
) -> i32 {
    finish_request(false, handler, DeliveryKind::ObjectAndInfo)
}

extern "C" fn request_video_asset(_this: Id, _selector: Sel, _asset: Id, _options: Id, handler: usize) -> i32 {
    finish_request(false, handler, DeliveryKind::VideoAsset)
}

extern "C" fn cancel_image_request(_this: Id, _selector: Sel, request_id: i32) {
    if let Some(entry) = PENDING_REQUESTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&request_id))
    {
        *entry = true;
    }
}
