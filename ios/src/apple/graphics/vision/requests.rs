//! Vision `VNRequest` hierarchy, all concrete analysis requests, and `VNCoreMLModel`.
//!
//! Used by `super::{register, handlers}`. Uses `core_data`, `graphics::geometry`,
//! `shared::{counted, described, object, properties}`, `apple_objects::runtime`, and
//! `apple_system::mach` for completion handler blocks.
//!
//! Main parts, in order: request class tables, `register`, completion-handler storage and
//! invocation, `regionOfInterest` rect accessors, `VNTargetedImageRequest` target storage,
//! and `VNCoreMLModel` / `VNCoreMLRequest` integration.

use std::collections::HashMap;
use std::sync::Mutex;

use super::write_vision_error;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::described::describe;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const DEFAULT_ROI: Rect = Rect {
    origin: Point { x: 0.0, y: 0.0 },
    size: Size {
        width: 1.0,
        height: 1.0,
    },
};

static REQUEST_ROIS: Mutex<Option<HashMap<Id, Rect>>> = Mutex::new(None);
static TARGET_IMAGES: Mutex<Option<HashMap<Id, Id>>> = Mutex::new(None);

use super::request_tables::{current_revision_for_class, REQUEST_CLASSES, SUPPORTED_SYMBOLOGIES};

/// Registers `VNRequest`, all subclasses, and `VNCoreMLModel`.
pub(super) fn register() {
    describe(REQUEST_CLASSES);

    let base = runtime::class_named("VNRequest");
    class_methods(
        base,
        &[
            ("supportedRevisions", request_supported_revisions as usize),
            ("currentRevision", request_current_revision as usize),
            ("defaultRevision", request_current_revision as usize),
        ],
    );
    methods(
        base,
        &[
            ("init", request_init as usize),
            ("initWithCompletionHandler:", request_init_completion as usize),
            ("completionHandler", request_completion_handler as usize),
            ("dealloc", request_dealloc as usize),
            (
                "supportedComputeStageDevicesAndReturnError:",
                request_compute_devices as usize,
            ),
        ],
    );

    let image_based = runtime::class_named("VNImageBasedRequest");
    methods(
        image_based,
        &[
            ("regionOfInterest", request_roi as usize),
            ("setRegionOfInterest:", request_set_roi as usize),
        ],
    );

    let barcodes = runtime::class_named("VNDetectBarcodesRequest");
    class_methods(
        barcodes,
        &[("supportedSymbologies", barcode_supported_symbologies as usize)],
    );
    methods(
        barcodes,
        &[(
            "supportedSymbologiesAndReturnError:",
            barcode_supported_symbologies_error as usize,
        )],
    );

    let targeted = runtime::class_named("VNTargetedImageRequest");
    methods(
        targeted,
        &[
            ("initWithTargetedCGImage:options:", targeted_init_cg as usize),
            (
                "initWithTargetedCGImage:options:completionHandler:",
                targeted_init_cg_completion as usize,
            ),
            (
                "initWithTargetedCGImage:orientation:options:",
                targeted_init_cg_ori as usize,
            ),
            (
                "initWithTargetedCGImage:orientation:options:completionHandler:",
                targeted_init_cg_ori_completion as usize,
            ),
            ("initWithTargetedCIImage:options:", targeted_init_ci as usize),
            (
                "initWithTargetedCIImage:options:completionHandler:",
                targeted_init_ci_completion as usize,
            ),
            (
                "initWithTargetedCIImage:orientation:options:",
                targeted_init_ci_ori as usize,
            ),
            (
                "initWithTargetedCIImage:orientation:options:completionHandler:",
                targeted_init_ci_ori_completion as usize,
            ),
            ("initWithTargetedCVPixelBuffer:options:", targeted_init_pb as usize),
            (
                "initWithTargetedCVPixelBuffer:options:completionHandler:",
                targeted_init_pb_completion as usize,
            ),
            (
                "initWithTargetedCVPixelBuffer:orientation:options:",
                targeted_init_pb_ori as usize,
            ),
            (
                "initWithTargetedCVPixelBuffer:orientation:options:completionHandler:",
                targeted_init_pb_ori_completion as usize,
            ),
            ("initWithTargetedImageURL:options:", targeted_init_url as usize),
            (
                "initWithTargetedImageURL:options:completionHandler:",
                targeted_init_url_completion as usize,
            ),
            (
                "initWithTargetedImageURL:orientation:options:",
                targeted_init_url_ori as usize,
            ),
            (
                "initWithTargetedImageURL:orientation:options:completionHandler:",
                targeted_init_url_ori_completion as usize,
            ),
            ("initWithTargetedImageData:options:", targeted_init_data as usize),
            (
                "initWithTargetedImageData:options:completionHandler:",
                targeted_init_data_completion as usize,
            ),
            (
                "initWithTargetedImageData:orientation:options:",
                targeted_init_data_ori as usize,
            ),
            (
                "initWithTargetedImageData:orientation:options:completionHandler:",
                targeted_init_data_ori_completion as usize,
            ),
            ("initWithTargetedCMSampleBuffer:options:", targeted_init_pb as usize),
            (
                "initWithTargetedCMSampleBuffer:options:completionHandler:",
                targeted_init_pb_completion as usize,
            ),
            (
                "initWithTargetedCMSampleBuffer:orientation:options:",
                targeted_init_pb_ori as usize,
            ),
            (
                "initWithTargetedCMSampleBuffer:orientation:options:completionHandler:",
                targeted_init_pb_ori_completion as usize,
            ),
        ],
    );

    let stateful = runtime::class_named("VNStatefulRequest");
    methods(
        stateful,
        &[
            (
                "initWithFrameAnalysisSpacing:completionHandler:",
                stateful_init as usize,
            ),
            ("frameAnalysisSpacing", stateful_spacing as usize),
        ],
    );

    let trajectories = runtime::class_named("VNDetectTrajectoriesRequest");
    methods(
        trajectories,
        &[
            (
                "initWithFrameAnalysisSpacing:trajectoryLength:completionHandler:",
                trajectory_init as usize,
            ),
            ("targetFrameTime", stateful_spacing as usize),
            ("setTargetFrameTime:", trajectory_set_time as usize),
        ],
    );

    let track_object = runtime::class_named("VNTrackObjectRequest");
    methods(
        track_object,
        &[
            ("initWithDetectedObjectObservation:", track_init as usize),
            (
                "initWithDetectedObjectObservation:completionHandler:",
                track_init_completion as usize,
            ),
        ],
    );

    let track_rect = runtime::class_named("VNTrackRectangleRequest");
    methods(
        track_rect,
        &[
            ("initWithRectangleObservation:", track_init as usize),
            (
                "initWithRectangleObservation:completionHandler:",
                track_init_completion as usize,
            ),
        ],
    );

    let coreml_model = runtime::class_named("VNCoreMLModel");
    class_methods(coreml_model, &[("modelForMLModel:error:", coreml_model_make as usize)]);

    let coreml_request = runtime::class_named("VNCoreMLRequest");
    methods(
        coreml_request,
        &[
            ("initWithModel:", coreml_request_init as usize),
            (
                "initWithModel:completionHandler:",
                coreml_request_init_completion as usize,
            ),
        ],
    );
}

/// Calls a request's completionHandler block (`void (^)(VNRequest *, NSError *)`).
pub(super) fn invoke_completion(request: Id, error: Id) {
    let block = property_get(request, "completionHandler").unwrap_or(0) as usize;
    if block == 0 {
        return;
    }
    let copied = block_copy(block as *mut BlockHeader) as usize;
    if copied == 0 {
        return;
    }
    let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
    let call: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
    call(copied, request, error);
    block_release(copied as *mut BlockHeader);
}

/// Returns a retained copy of the targeted `CIImage` stored on a `VNTargetedImageRequest`, if any.
pub(super) fn targeted_ci_image(request: Id) -> Id {
    let image = TARGET_IMAGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&request).copied())
        .unwrap_or(0);
    if image != 0 {
        counted::autorelease(counted::retain(image))
    } else {
        0
    }
}

/// Returns whether `revision` is within the supported revision range for `class_name`.
pub(super) fn is_supported_revision(class_name: &str, revision: usize) -> bool {
    let maximum = current_revision_for_class(class_name);
    revision >= 1 && revision <= maximum
}

/// Returns whether a request class requires Apple's trained ML weights or unsupported tracking/homography.
pub(super) fn is_unsupported_ml_request(class_name: &str) -> bool {
    matches!(
        class_name,
        "VNDetectFaceRectanglesRequest"
            | "VNDetectFaceLandmarksRequest"
            | "VNDetectFaceCaptureQualityRequest"
            | "VNDetectTextRectanglesRequest"
            | "VNRecognizeTextRequest"
            | "VNClassifyImageRequest"
            | "VNRecognizeAnimalsRequest"
            | "VNDetectHumanRectanglesRequest"
            | "VNDetectHumanBodyPoseRequest"
            | "VNDetectHumanBodyPose3DRequest"
            | "VNDetectHumanHandPoseRequest"
            | "VNDetectAnimalBodyPoseRequest"
            | "VNGeneratePersonSegmentationRequest"
            | "VNGeneratePersonInstanceMaskRequest"
            | "VNGenerateForegroundInstanceMaskRequest"
            | "VNGenerateOpticalFlowRequest"
            | "VNTrackOpticalFlowRequest"
            | "VNDetectDocumentSegmentationRequest"
            | "VNCalculateImageAestheticsScoresRequest"
            | "VNDetectTrajectoriesRequest"
            | "VNTrackObjectRequest"
            | "VNTrackRectangleRequest"
            | "VNHomographicImageRegistrationRequest"
            | "VNTrackHomographicImageRegistrationRequest"
    )
}

fn initialize_subclass_defaults(request: Id) {
    let class_name = {
        let state = runtime::lock();
        state.class_name(state.class_of(request))
    };
    let revision = current_revision_for_class(&class_name);
    property_set(request, "revision", revision as u64);
    match class_name.as_str() {
        "VNRecognizeTextRequest" => {
            let lang = string::make("en_US");
            let list = counted::autorelease(collections::array_from(&[lang]));
            counted::release(lang);
            property_set_object(request, "recognitionLanguages", list);
        }
        "VNDetectBarcodesRequest" => {
            property_set_object(request, "symbologies", symbology_array());
        }
        _ => {}
    }
}

extern "C" fn request_dealloc(this: Id, _: Sel) {
    if let Some(table) = REQUEST_ROIS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&this);
    }
    let old_target = TARGET_IMAGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&this));
    let old_block = property_get(this, "completionHandler").unwrap_or(0) as usize;
    if old_block != 0 {
        property_set(this, "completionHandler", 0);
        block_release(old_block as *mut BlockHeader);
    }
    if let Some(image) = old_target {
        if image != 0 {
            counted::release(image);
        }
    }
    super::call_nsobject_dealloc(this);
}

fn store_completion(request: Id, handler: usize) {
    let old = property_get(request, "completionHandler").unwrap_or(0) as usize;
    if old != 0 {
        block_release(old as *mut BlockHeader);
    }
    let copied = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut BlockHeader) as usize
    };
    property_set(request, "completionHandler", copied as u64);
}

extern "C" fn request_init(this: Id, _: Sel) -> Id {
    initialize_subclass_defaults(this);
    this
}

extern "C" fn request_init_completion(this: Id, _: Sel, handler: usize) -> Id {
    initialize_subclass_defaults(this);
    store_completion(this, handler);
    this
}

extern "C" fn request_completion_handler(this: Id, _: Sel) -> usize {
    property_get(this, "completionHandler").unwrap_or(0) as usize
}

extern "C" fn request_current_revision(class: Class, _: Sel) -> usize {
    let class_name = runtime::lock().class_name(class);
    current_revision_for_class(&class_name)
}

extern "C" fn request_supported_revisions(class: Class, _: Sel) -> Id {
    let class_name = runtime::lock().class_name(class);
    let max_revision = current_revision_for_class(&class_name);
    let index_set = runtime::class_named("NSIndexSet");
    if max_revision <= 1 {
        return runtime::send(index_set, "indexSetWithIndex:", &[1]);
    }
    #[repr(C)]
    struct IndexRange {
        location: usize,
        length: usize,
    }
    let selector = runtime::sel("indexSetWithIndexesInRange:");
    if let Some(implementation) = runtime::imp_for(index_set, selector) {
        let call: extern "C" fn(Class, Sel, IndexRange) -> Id = unsafe { std::mem::transmute(implementation) };
        return call(
            index_set,
            selector,
            IndexRange {
                location: 1,
                length: max_revision,
            },
        );
    }
    runtime::send(index_set, "indexSetWithIndex:", &[max_revision])
}

extern "C" fn request_compute_devices(_: Id, _: Sel, _error: *mut Id) -> Id {
    counted::autorelease(collections::dictionary_from(&[]))
}

extern "C" fn request_roi(this: Id, _: Sel) -> Rect {
    REQUEST_ROIS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).copied())
        .unwrap_or(DEFAULT_ROI)
}

extern "C" fn request_set_roi(this: Id, _: Sel, rect: Rect) {
    REQUEST_ROIS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, rect);
}

fn symbology_array() -> Id {
    let items: Vec<Id> = SUPPORTED_SYMBOLOGIES.iter().map(|name| string::make(name)).collect();
    let array = counted::autorelease(collections::array_from(&items));
    for item in items {
        counted::release(item);
    }
    array
}

extern "C" fn barcode_supported_symbologies(_: Class, _: Sel) -> Id {
    symbology_array()
}

extern "C" fn barcode_supported_symbologies_error(this: Id, _: Sel, error_out: *mut Id) -> Id {
    let revision = property_get(this, "revision").unwrap_or(1) as usize;
    if !is_supported_revision("VNDetectBarcodesRequest", revision) {
        write_vision_error(
            error_out,
            super::ERROR_UNSUPPORTED_REVISION,
            "The requested Vision revision is not supported",
        );
        return 0;
    }
    symbology_array()
}

fn store_target(request: Id, ci_image: Id, handler: usize) -> Id {
    initialize_subclass_defaults(request);
    let old = if ci_image != 0 {
        TARGET_IMAGES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(request, counted::retain(ci_image))
    } else {
        TARGET_IMAGES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|table| table.remove(&request))
    };
    if let Some(previous) = old {
        if previous != 0 {
            counted::release(previous);
        }
    }
    store_completion(request, handler);
    request
}

extern "C" fn targeted_init_cg(this: Id, _: Sel, cg_image: Id, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCGImage:", &[cg_image]);
    store_target(this, ci, 0)
}

extern "C" fn targeted_init_cg_completion(this: Id, _: Sel, cg_image: Id, _options: Id, handler: usize) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCGImage:", &[cg_image]);
    store_target(this, ci, handler)
}

extern "C" fn targeted_init_cg_ori(this: Id, _: Sel, cg_image: Id, _orientation: u32, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCGImage:", &[cg_image]);
    store_target(this, ci, 0)
}

extern "C" fn targeted_init_cg_ori_completion(
    this: Id,
    _: Sel,
    cg_image: Id,
    _orientation: u32,
    _options: Id,
    handler: usize,
) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCGImage:", &[cg_image]);
    store_target(this, ci, handler)
}

extern "C" fn targeted_init_ci(this: Id, _: Sel, ci_image: Id, _options: Id) -> Id {
    store_target(this, ci_image, 0)
}

extern "C" fn targeted_init_ci_completion(this: Id, _: Sel, ci_image: Id, _options: Id, handler: usize) -> Id {
    store_target(this, ci_image, handler)
}

extern "C" fn targeted_init_ci_ori(this: Id, _: Sel, ci_image: Id, _orientation: u32, _options: Id) -> Id {
    store_target(this, ci_image, 0)
}

extern "C" fn targeted_init_ci_ori_completion(
    this: Id,
    _: Sel,
    ci_image: Id,
    _orientation: u32,
    _options: Id,
    handler: usize,
) -> Id {
    store_target(this, ci_image, handler)
}

extern "C" fn targeted_init_pb(this: Id, _: Sel, buffer: Id, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCVPixelBuffer:", &[buffer]);
    store_target(this, ci, 0)
}

extern "C" fn targeted_init_pb_completion(this: Id, _: Sel, buffer: Id, _options: Id, handler: usize) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCVPixelBuffer:", &[buffer]);
    store_target(this, ci, handler)
}

extern "C" fn targeted_init_pb_ori(this: Id, _: Sel, buffer: Id, _orientation: u32, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCVPixelBuffer:", &[buffer]);
    store_target(this, ci, 0)
}

extern "C" fn targeted_init_pb_ori_completion(
    this: Id,
    _: Sel,
    buffer: Id,
    _orientation: u32,
    _options: Id,
    handler: usize,
) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithCVPixelBuffer:", &[buffer]);
    store_target(this, ci, handler)
}

extern "C" fn targeted_init_url(this: Id, _: Sel, url: Id, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithContentsOfURL:", &[url]);
    store_target(this, ci, 0)
}

extern "C" fn targeted_init_url_completion(this: Id, _: Sel, url: Id, _options: Id, handler: usize) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithContentsOfURL:", &[url]);
    store_target(this, ci, handler)
}

extern "C" fn targeted_init_url_ori(this: Id, _: Sel, url: Id, _orientation: u32, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithContentsOfURL:", &[url]);
    store_target(this, ci, 0)
}

extern "C" fn targeted_init_url_ori_completion(
    this: Id,
    _: Sel,
    url: Id,
    _orientation: u32,
    _options: Id,
    handler: usize,
) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithContentsOfURL:", &[url]);
    store_target(this, ci, handler)
}

extern "C" fn targeted_init_data(this: Id, _: Sel, raw_data: Id, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithData:", &[raw_data]);
    store_target(this, ci, 0)
}

extern "C" fn targeted_init_data_completion(this: Id, _: Sel, raw_data: Id, _options: Id, handler: usize) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithData:", &[raw_data]);
    store_target(this, ci, handler)
}

extern "C" fn targeted_init_data_ori(this: Id, _: Sel, raw_data: Id, _orientation: u32, _options: Id) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithData:", &[raw_data]);
    store_target(this, ci, 0)
}

extern "C" fn targeted_init_data_ori_completion(
    this: Id,
    _: Sel,
    raw_data: Id,
    _orientation: u32,
    _options: Id,
    handler: usize,
) -> Id {
    let ci = runtime::send(runtime::class_named("CIImage"), "imageWithData:", &[raw_data]);
    store_target(this, ci, handler)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MediaTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

extern "C" fn stateful_init(this: Id, _: Sel, _spacing: MediaTime, handler: usize) -> Id {
    initialize_subclass_defaults(this);
    store_completion(this, handler);
    this
}

extern "C" fn stateful_spacing(_: Id, _: Sel) -> MediaTime {
    MediaTime::default()
}

extern "C" fn trajectory_init(this: Id, _: Sel, _spacing: MediaTime, length: isize, handler: usize) -> Id {
    initialize_subclass_defaults(this);
    property_set(this, "trajectoryLength", length as u64);
    store_completion(this, handler);
    this
}

extern "C" fn trajectory_set_time(_: Id, _: Sel, _time: MediaTime) {}

extern "C" fn track_init(this: Id, _: Sel, observation: Id) -> Id {
    initialize_subclass_defaults(this);
    property_set_object(this, "inputObservation", observation);
    this
}

extern "C" fn track_init_completion(this: Id, _: Sel, observation: Id, handler: usize) -> Id {
    initialize_subclass_defaults(this);
    property_set_object(this, "inputObservation", observation);
    store_completion(this, handler);
    this
}

extern "C" fn coreml_model_make(class: Class, _: Sel, model: Id, error_out: *mut Id) -> Id {
    if model == 0 {
        write_vision_error(error_out, super::ERROR_INVALID_ARGUMENT, "MLModel is nil");
        return 0;
    }
    let object = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(object, "mlModel", model);
    object
}

extern "C" fn coreml_request_init(this: Id, _: Sel, model: Id) -> Id {
    initialize_subclass_defaults(this);
    property_set_object(this, "model", model);
    this
}

extern "C" fn coreml_request_init_completion(this: Id, _: Sel, model: Id, handler: usize) -> Id {
    initialize_subclass_defaults(this);
    property_set_object(this, "model", model);
    store_completion(this, handler);
    this
}
