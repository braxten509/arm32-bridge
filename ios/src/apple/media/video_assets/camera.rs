//! Camera capture stand-ins (`AVCaptureDevice`, `AVCaptureSession`, and `AVCaptureVideoDataOutput`).
//!
//! Used by `super::register` to report denied access and zero capture devices, matching an iPhone
//! where camera permission was denied.
//!
//! Uses `super::{call_later, ERROR_DOMAIN, ERROR_NOT_AUTHORIZED}`, `super::super::core_video`,
//! `crate::apple::services::extras`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, `crate::fw::{collections, string}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: authorization constant, `register`, capture-device handlers, capture
//! session handlers, and video-data-output handlers.

use super::super::core_video;
use super::{call_later, ERROR_DOMAIN, ERROR_NOT_AUTHORIZED};
use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple::shared::stubs::{ignore_bool, return_false, return_false_for_object, return_nothing};
use crate::apple_objects::runtime::{Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// `AVAuthorizationStatusDenied`.
const AUTHORIZATION_DENIED: isize = 2;

/// Registers the `AVCapture*` classes and `AVCaptureSessionPreset*` string constants.
pub(super) fn register(registry: &mut Registry) {
    let device = define_class("AVCaptureDevice", "NSObject", 8);
    class_methods(
        device,
        &[
            ("devices", devices as usize),
            ("devicesWithMediaType:", devices_with_type as usize),
            ("defaultDeviceWithMediaType:", default_device as usize),
            ("authorizationStatusForMediaType:", authorization_status as usize),
            ("requestAccessForMediaType:completionHandler:", request_access as usize),
        ],
    );
    let _capture_input = define_class("AVCaptureInput", "NSObject", 8);
    let input = define_class("AVCaptureDeviceInput", "AVCaptureInput", 8);
    class_methods(input, &[("deviceInputWithDevice:error:", device_input as usize)]);
    methods(input, &[("initWithDevice:error:", device_input_init as usize)]);
    let session = define_class("AVCaptureSession", "NSObject", 8);
    methods(
        session,
        &[
            ("init", session_init as usize),
            ("sessionPreset", session_preset as usize),
            ("setSessionPreset:", session_set_preset as usize),
            ("canSetSessionPreset:", session_yes as usize),
            ("canAddInput:", return_false_for_object as usize),
            ("addInput:", session_add_input as usize),
            ("canAddOutput:", session_yes as usize),
            ("addOutput:", session_add_output as usize),
            ("removeOutput:", session_remove_output as usize),
            ("inputs", session_inputs as usize),
            ("outputs", session_outputs as usize),
            ("startRunning", session_start as usize),
            ("stopRunning", return_nothing as usize),
            ("beginConfiguration", return_nothing as usize),
            ("commitConfiguration", return_nothing as usize),
            ("isRunning", return_false as usize),
            ("isInterrupted", return_false as usize),
        ],
    );
    let _capture_output = define_class("AVCaptureOutput", "NSObject", 8);
    let data_output = define_class("AVCaptureVideoDataOutput", "AVCaptureOutput", 8);
    methods(
        data_output,
        &[
            ("init", data_output_init as usize),
            ("videoSettings", data_output_settings as usize),
            ("setVideoSettings:", data_output_set_settings as usize),
            ("setSampleBufferDelegate:queue:", data_output_set_delegate as usize),
            ("sampleBufferDelegate", data_output_delegate as usize),
            ("availableVideoCVPixelFormatTypes", data_output_formats as usize),
            ("setAlwaysDiscardsLateVideoFrames:", ignore_bool as usize),
            ("connectionWithMediaType:", data_output_no_connection as usize),
            ("connections", data_output_empty as usize),
        ],
    );

    for preset in [
        "Photo",
        "High",
        "Medium",
        "Low",
        "352x288",
        "640x480",
        "1280x720",
        "1920x1080",
        "3840x2160",
        "iFrame960x540",
        "iFrame1280x720",
        "InputPriority",
    ] {
        let name: &'static str = Box::leak(format!("AVCaptureSessionPreset{preset}").into_boxed_str());
        registry.data(name, leak(string::make(name)));
    }
}

fn empty_list() -> Id {
    collections::array_from(&[])
}

extern "C" fn devices(_class: Class, _selector: Sel) -> Id {
    empty_list()
}

extern "C" fn devices_with_type(_class: Class, _selector: Sel, _media: Id) -> Id {
    empty_list()
}

extern "C" fn default_device(_class: Class, _selector: Sel, media: Id) -> Id {
    crate::log!("AVCaptureDevice: no {} device here", string::get(media));
    0
}

/// Returns `AVAuthorizationStatusDenied` (`2`).
extern "C" fn authorization_status(_class: Class, _selector: Sel, _media: Id) -> isize {
    AUTHORIZATION_DENIED
}

/// Denies camera or microphone access asynchronously on the main thread, matching iOS.
extern "C" fn request_access(_class: Class, _selector: Sel, media: Id, handler: usize) {
    crate::log!(
        "AVCaptureDevice: {} access asked for; answered no (no camera or microphone here)",
        string::get(media)
    );
    call_later(handler, |invoke, block| {
        let invoke_block: extern "C" fn(usize, bool) = unsafe { std::mem::transmute(invoke) };
        invoke_block(block, false);
    });
}

extern "C" fn device_input(_class: Class, _selector: Sel, _device: Id, error: *mut Id) -> Id {
    if !error.is_null() {
        unsafe { *error = extras::error(ERROR_DOMAIN, ERROR_NOT_AUTHORIZED, "Cannot use the camera: no access") };
    }
    0
}

extern "C" fn device_input_init(this: Id, selector: Sel, device: Id, error: *mut Id) -> Id {
    let _ = this;
    device_input(0, selector, device, error)
}

extern "C" fn session_init(this: Id, _selector: Sel) -> Id {
    property_set(this, "preset", string::make("AVCaptureSessionPresetHigh") as u64);
    property_set(this, "outputs", empty_list() as u64);
    this
}

extern "C" fn session_preset(this: Id, _selector: Sel) -> Id {
    property_get(this, "preset").unwrap_or(0) as Id
}

extern "C" fn session_set_preset(this: Id, _selector: Sel, preset: Id) {
    property_set_held(this, "preset", preset);
}

extern "C" fn session_yes(_this: Id, _selector: Sel, _value: Id) -> bool {
    true
}

extern "C" fn session_add_input(_this: Id, _selector: Sel, _input: Id) {
    crate::log!("AVCaptureSession: an input was added, but there is no camera; nothing will be captured");
}

extern "C" fn session_add_output(this: Id, _selector: Sel, output: Id) {
    let mut list = collections::array_items(property_get(this, "outputs").unwrap_or(0) as Id);
    list.push(output);
    property_set(this, "outputs", collections::array_from(&list) as u64);
}

extern "C" fn session_remove_output(this: Id, _selector: Sel, output: Id) {
    let list: Vec<Id> = collections::array_items(property_get(this, "outputs").unwrap_or(0) as Id)
        .into_iter()
        .filter(|&existing| existing != output)
        .collect();
    property_set(this, "outputs", collections::array_from(&list) as u64);
}

extern "C" fn session_outputs(this: Id, _selector: Sel) -> Id {
    property_get(this, "outputs").unwrap_or_else(|| empty_list() as u64) as Id
}

extern "C" fn session_inputs(_this: Id, _selector: Sel) -> Id {
    empty_list()
}

extern "C" fn session_start(_this: Id, _selector: Sel) {
    crate::log!("AVCaptureSession: started with no camera; no frames will come");
}

extern "C" fn data_output_init(this: Id, _selector: Sel) -> Id {
    this
}

extern "C" fn data_output_settings(this: Id, _selector: Sel) -> Id {
    property_get(this, "videoSettings").unwrap_or(0) as Id
}

extern "C" fn data_output_set_settings(this: Id, _selector: Sel, settings: Id) {
    property_set_held(this, "videoSettings", settings);
}

extern "C" fn data_output_set_delegate(this: Id, _selector: Sel, delegate: Id, queue: Id) {
    property_set(this, "delegate", delegate as u64);
    property_set_held(this, "queue", queue);
}

extern "C" fn data_output_delegate(this: Id, _selector: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn data_output_formats(_this: Id, _selector: Sel) -> Id {
    let list: Vec<Id> = [
        core_video::FORMAT_420V,
        core_video::FORMAT_420F,
        core_video::FORMAT_BGRA,
    ]
    .iter()
    .map(|&format| collections::number_int(format as i64))
    .collect();
    collections::array_from(&list)
}

extern "C" fn data_output_no_connection(_this: Id, _selector: Sel, _media: Id) -> Id {
    0
}

extern "C" fn data_output_empty(_this: Id, _selector: Sel) -> Id {
    empty_list()
}
