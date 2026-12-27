//! Vision `VNImageRequestHandler`, `VNSequenceRequestHandler`, and `VNVideoProcessor` registration.
//!
//! Used by `super::register` and `super::execution`. Uses `super::{algorithms, execution}`,
//! `shared::{counted, described, object}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: handler image storage, `HANDLER_CLASSES`, `register`, and
//! `VNImageRequestHandler` / `VNSequenceRequestHandler` initializers, teardown, and perform methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::algorithms::GrayImage;
use super::execution::run_requests_on_image;
use super::{call_nsobject_dealloc, ERROR_UNSUPPORTED_REVISION, VISION_ERROR_DOMAIN};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

static HANDLER_IMAGES: Mutex<Option<HashMap<Id, Id>>> = Mutex::new(None);
pub(super) static SEQUENCE_PREVIOUS: Mutex<Option<HashMap<Id, GrayImage>>> = Mutex::new(None);

const HANDLER_CLASSES: &[Described] = &[
    Described {
        name: "VNImageRequestHandler",
        ..BARE
    },
    Described {
        name: "VNSequenceRequestHandler",
        ..BARE
    },
    Described {
        name: "VNVideoProcessorCadence",
        ..BARE
    },
    Described {
        name: "VNVideoProcessorFrameRateCadence",
        parent: "VNVideoProcessorCadence",
        properties: &[("frameRate", Kind::Whole(0))],
        of_object: &[("initWithFrameRate:", Answer::Fill(&["frameRate"]))],
        ..BARE
    },
    Described {
        name: "VNVideoProcessorTimeIntervalCadence",
        parent: "VNVideoProcessorCadence",
        properties: &[("timeInterval", Kind::Real(0.0))],
        of_object: &[("initWithTimeInterval:", Answer::Fill(&["timeInterval"]))],
        ..BARE
    },
    Described {
        name: "VNVideoProcessorRequestProcessingOptions",
        properties: &[("cadence", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "VNVideoProcessor",
        properties: &[("url", Kind::Copied)],
        of_object: &[
            ("initWithURL:", Answer::Fill(&["url"])),
            ("addRequest:processingOptions:error:", Answer::Whole(1)),
            ("addRequest:withProcessingOptions:error:", Answer::Whole(1)),
            ("removeRequest:error:", Answer::Whole(1)),
            (
                "analyzeTimeRange:error:",
                Answer::Fails(
                    1,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Video analysis unsupported",
                ),
            ),
            (
                "analyzeWithTimeRange:error:",
                Answer::Fails(
                    1,
                    VISION_ERROR_DOMAIN,
                    ERROR_UNSUPPORTED_REVISION,
                    "Video analysis unsupported",
                ),
            ),
            ("cancel", Answer::Nothing),
        ],
        ..BARE
    },
];

/// Registers `VNImageRequestHandler`, `VNSequenceRequestHandler`, and `VNVideoProcessor*`.
pub(super) fn register() {
    describe(HANDLER_CLASSES);

    let image_handler = runtime::class_named("VNImageRequestHandler");
    methods(
        image_handler,
        &[
            ("initWithCGImage:options:", handler_init_cg as usize),
            ("initWithCGImage:orientation:options:", handler_init_cg_ori as usize),
            ("initWithCIImage:options:", handler_init_ci as usize),
            ("initWithCIImage:orientation:options:", handler_init_ci_ori as usize),
            ("initWithCVPixelBuffer:options:", handler_init_pb as usize),
            (
                "initWithCVPixelBuffer:orientation:options:",
                handler_init_pb_ori as usize,
            ),
            (
                "initWithCVPixelBuffer:depthData:orientation:options:",
                handler_init_pb_depth as usize,
            ),
            ("initWithURL:options:", handler_init_url as usize),
            ("initWithURL:orientation:options:", handler_init_url_ori as usize),
            ("initWithData:options:", handler_init_data as usize),
            ("initWithData:orientation:options:", handler_init_data_ori as usize),
            ("initWithCMSampleBuffer:options:", handler_init_pb as usize),
            (
                "initWithCMSampleBuffer:orientation:options:",
                handler_init_pb_ori as usize,
            ),
            (
                "initWithCMSampleBuffer:depthData:orientation:options:",
                handler_init_pb_depth as usize,
            ),
            ("performRequests:error:", handler_perform as usize),
            ("dealloc", handler_dealloc as usize),
        ],
    );

    let sequence_handler = runtime::class_named("VNSequenceRequestHandler");
    methods(
        sequence_handler,
        &[
            ("performRequests:onCGImage:error:", seq_perform_cg as usize),
            (
                "performRequests:onCGImage:orientation:error:",
                seq_perform_cg_ori as usize,
            ),
            ("performRequests:onCIImage:error:", seq_perform_ci as usize),
            (
                "performRequests:onCIImage:orientation:error:",
                seq_perform_ci_ori as usize,
            ),
            ("performRequests:onCVPixelBuffer:error:", seq_perform_pb as usize),
            (
                "performRequests:onCVPixelBuffer:orientation:error:",
                seq_perform_pb_ori as usize,
            ),
            ("performRequests:onImageURL:error:", seq_perform_url as usize),
            (
                "performRequests:onImageURL:orientation:error:",
                seq_perform_url_ori as usize,
            ),
            ("performRequests:onImageData:error:", seq_perform_data as usize),
            (
                "performRequests:onImageData:orientation:error:",
                seq_perform_data_ori as usize,
            ),
            ("performRequests:onCMSampleBuffer:error:", seq_perform_pb as usize),
            (
                "performRequests:onCMSampleBuffer:orientation:error:",
                seq_perform_pb_ori as usize,
            ),
            ("dealloc", seq_dealloc as usize),
        ],
    );
}

fn orient_ci(ci_image: Id, orientation: u32) -> Id {
    if ci_image == 0 || orientation <= 1 {
        ci_image
    } else {
        runtime::send(ci_image, "imageByApplyingOrientation:", &[orientation as usize])
    }
}

fn store_handler_image(this: Id, ci_image: Id) -> Id {
    let old = if ci_image != 0 {
        HANDLER_IMAGES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(this, counted::retain(ci_image))
    } else {
        HANDLER_IMAGES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|table| table.remove(&this))
    };
    if let Some(previous) = old {
        if previous != 0 {
            counted::release(previous);
        }
    }
    this
}

extern "C" fn handler_dealloc(this: Id, _: Sel) {
    let old = HANDLER_IMAGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&this));
    if let Some(image) = old {
        if image != 0 {
            counted::release(image);
        }
    }
    call_nsobject_dealloc(this);
}

extern "C" fn seq_dealloc(this: Id, _: Sel) {
    if let Some(table) = SEQUENCE_PREVIOUS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&this);
    }
    call_nsobject_dealloc(this);
}

extern "C" fn handler_init_cg(this: Id, _: Sel, cg_image: Id, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCGImage:", &[cg_image]);
    store_handler_image(this, ci)
}

extern "C" fn handler_init_cg_ori(this: Id, _: Sel, cg_image: Id, orientation: u32, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCGImage:", &[cg_image]);
    store_handler_image(this, orient_ci(ci, orientation))
}

extern "C" fn handler_init_ci(this: Id, _: Sel, ci_image: Id, _options: Id) -> Id {
    store_handler_image(this, ci_image)
}

extern "C" fn handler_init_ci_ori(this: Id, _: Sel, ci_image: Id, orientation: u32, _options: Id) -> Id {
    store_handler_image(this, orient_ci(ci_image, orientation))
}

extern "C" fn handler_init_pb(this: Id, _: Sel, buffer: Id, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCVPixelBuffer:", &[buffer]);
    store_handler_image(this, ci)
}

extern "C" fn handler_init_pb_ori(this: Id, _: Sel, buffer: Id, orientation: u32, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCVPixelBuffer:", &[buffer]);
    store_handler_image(this, orient_ci(ci, orientation))
}

extern "C" fn handler_init_pb_depth(this: Id, _: Sel, buffer: Id, _depth: Id, orientation: u32, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCVPixelBuffer:", &[buffer]);
    store_handler_image(this, orient_ci(ci, orientation))
}

extern "C" fn handler_init_url(this: Id, _: Sel, url: Id, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithContentsOfURL:", &[url]);
    store_handler_image(this, ci)
}

extern "C" fn handler_init_url_ori(this: Id, _: Sel, url: Id, orientation: u32, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithContentsOfURL:", &[url]);
    store_handler_image(this, orient_ci(ci, orientation))
}

extern "C" fn handler_init_data(this: Id, _: Sel, raw_data: Id, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithData:", &[raw_data]);
    store_handler_image(this, ci)
}

extern "C" fn handler_init_data_ori(this: Id, _: Sel, raw_data: Id, orientation: u32, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithData:", &[raw_data]);
    store_handler_image(this, orient_ci(ci, orientation))
}

extern "C" fn handler_perform(this: Id, _: Sel, requests_array: Id, error_out: *mut Id) -> bool {
    let ci_image = HANDLER_IMAGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).copied())
        .unwrap_or(0);
    run_requests_on_image(0, requests_array, ci_image, error_out)
}

extern "C" fn seq_perform_cg(this: Id, _: Sel, requests_array: Id, cg_image: Id, error_out: *mut Id) -> bool {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCGImage:", &[cg_image]);
    run_requests_on_image(this, requests_array, ci, error_out)
}

extern "C" fn seq_perform_cg_ori(
    this: Id,
    _: Sel,
    requests_array: Id,
    cg_image: Id,
    orientation: u32,
    error_out: *mut Id,
) -> bool {
    let ci = orient_ci(
        runtime::send(runtime::class_named("CIImage"), "imageWithCGImage:", &[cg_image]),
        orientation,
    );
    run_requests_on_image(this, requests_array, ci, error_out)
}

extern "C" fn seq_perform_ci(this: Id, _: Sel, requests_array: Id, ci_image: Id, error_out: *mut Id) -> bool {
    run_requests_on_image(this, requests_array, ci_image, error_out)
}

extern "C" fn seq_perform_ci_ori(
    this: Id,
    _: Sel,
    requests_array: Id,
    ci_image: Id,
    orientation: u32,
    error_out: *mut Id,
) -> bool {
    run_requests_on_image(this, requests_array, orient_ci(ci_image, orientation), error_out)
}

extern "C" fn seq_perform_pb(this: Id, _: Sel, requests_array: Id, buffer: Id, error_out: *mut Id) -> bool {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCVPixelBuffer:", &[buffer]);
    run_requests_on_image(this, requests_array, ci, error_out)
}

extern "C" fn seq_perform_pb_ori(
    this: Id,
    _: Sel,
    requests_array: Id,
    buffer: Id,
    orientation: u32,
    error_out: *mut Id,
) -> bool {
    let ci = orient_ci(
        runtime::send(runtime::class_named("CIImage"), "imageWithCVPixelBuffer:", &[buffer]),
        orientation,
    );
    run_requests_on_image(this, requests_array, ci, error_out)
}

extern "C" fn seq_perform_url(this: Id, _: Sel, requests_array: Id, url: Id, error_out: *mut Id) -> bool {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithContentsOfURL:", &[url]);
    run_requests_on_image(this, requests_array, ci, error_out)
}

extern "C" fn seq_perform_url_ori(
    this: Id,
    _: Sel,
    requests_array: Id,
    url: Id,
    orientation: u32,
    error_out: *mut Id,
) -> bool {
    let ci = orient_ci(
        runtime::send(runtime::class_named("CIImage"), "imageWithContentsOfURL:", &[url]),
        orientation,
    );
    run_requests_on_image(this, requests_array, ci, error_out)
}

extern "C" fn seq_perform_data(this: Id, _: Sel, requests_array: Id, raw_data: Id, error_out: *mut Id) -> bool {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithData:", &[raw_data]);
    run_requests_on_image(this, requests_array, ci, error_out)
}

extern "C" fn seq_perform_data_ori(
    this: Id,
    _: Sel,
    requests_array: Id,
    raw_data: Id,
    orientation: u32,
    error_out: *mut Id,
) -> bool {
    let ci = orient_ci(
        runtime::send(runtime::class_named("CIImage"), "imageWithData:", &[raw_data]),
        orientation,
    );
    run_requests_on_image(this, requests_array, ci, error_out)
}
