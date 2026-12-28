//! Photos: `AVCapturePhotoOutput` with its `AVCapturePhoto`s, and the older `AVCaptureStillImageOutput`.
//!
//! Used by `super` for registration and by `loader::android_camera`, which brings the taken photos.
//! Uses `super::session` for the camera and `media::core_video` for the older output's samples.
//!
//! Main parts, in order: `register`, asking for a photo, `photo_came`, telling the game, the photo
//! object, and how a photo says which way up it is.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::super::ERROR_DOMAIN;
use super::cameras::ask_app;
use super::devices::camera_of;
use super::session::{angle, connection_of, device_of, is_mirrored, is_running, number_of};
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::core_data::{collections, data, string};
use crate::apple::media::core_video::{self, CmTime};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, block_copy, block_release, BlockHeader};

/// `AVErrorSessionNotRunning` and `AVErrorUnknown`.
const NOT_RUNNING: isize = -11803;
const UNKNOWN: isize = -11800;
const JPEG: &str = "jpeg";
const BYTES: &str = "photoData";

const CLASSES: &[Described] = &[
    Described {
        name: "AVCaptureResolvedPhotoSettings",
        properties: &[("uniqueID", Whole(0)), ("flashEnabled", Flag(false))],
        ..BARE
    },
    Described {
        name: "AVCapturePhoto",
        properties: &[
            ("resolvedSettings", Strong),
            ("rawPhoto", Flag(false)),
            ("photoCount", Whole(1)),
        ],
        ..BARE
    },
];

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Dimensions {
    width: i32,
    height: i32,
}

/// Who waits for a photo; its objects are held.
enum Asker {
    /// An `AVCapturePhotoOutput`, its delegate and the settings as they came out.
    Delegate { output: Id, delegate: Id, resolved: Id },
    /// The older output's block.
    Block(usize),
}

struct Waiting {
    asker: Asker,
    /// The way up, as Exif numbers it.
    way_up: u8,
}

static WAITING: Mutex<Option<HashMap<u64, Waiting>>> = Mutex::new(None);

pub(super) fn register() {
    describe(CLASSES);
    let output = runtime::class_named("AVCapturePhotoOutput");
    methods(
        output,
        &[
            ("capturePhotoWithSettings:delegate:", take as usize),
            ("availablePhotoCodecTypes", codecs as usize),
            ("supportedFlashModes", flash_modes as usize),
        ],
    );
    methods(
        runtime::class_named("AVCapturePhotoSettings"),
        &[("uniqueID", settings_number as usize)],
    );
    let older = runtime::class_named("AVCaptureStillImageOutput");
    class_methods(older, &[("jpegStillImageNSDataRepresentation:", sample_bytes as usize)]);
    methods(
        older,
        &[
            ("availableImageDataCodecTypes", codecs as usize),
            (
                "captureStillImageAsynchronouslyFromConnection:completionHandler:",
                take_older as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("AVCaptureResolvedPhotoSettings"),
        &[("photoDimensions", dimensions as usize)],
    );
    methods(
        runtime::class_named("AVCapturePhoto"),
        &[
            ("fileDataRepresentation", file_bytes as usize),
            ("CGImageRepresentation", picture as usize),
            ("timestamp", timestamp as usize),
            ("metadata", facts as usize),
            ("pixelBuffer", nothing as usize),
            ("previewPixelBuffer", nothing as usize),
        ],
    );
}

/// Whether an output takes photos, for which the camera is set up only then.
pub(super) fn is_photo_output(output: Id) -> bool {
    ["AVCapturePhotoOutput", "AVCaptureStillImageOutput"]
        .iter()
        .any(|name| runtime::is_kind_of(output, runtime::class_named(name)))
}

extern "C" fn nothing(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn codecs(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[string::hand_out(JPEG)])
}

fn session_of(output: Id) -> Id {
    property_get(output, "session").unwrap_or(0) as Id
}

/// Off, on and automatic where the camera has a light, else off alone.
extern "C" fn flash_modes(this: Id, _: Sel) -> Id {
    let has_light = match session_of(this) {
        0 => false,
        session => device_of(session)
            .and_then(camera_of)
            .is_some_and(|camera| camera.has_light),
    };
    let modes: Vec<Id> = (0..if has_light { 3 } else { 1 })
        .map(|mode| counted::autorelease(collections::number_int(mode)))
        .collect();
    collections::array_autoreleased(&modes)
}

/// Each settings object has a number of its own.
extern "C" fn settings_number(this: Id, _: Sel) -> i64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let known = property_get(this, "settingsNumber").unwrap_or_else(|| {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        property_set(this, "settingsNumber", number);
        number
    });
    known as i64
}

// ----- Asking for a photo -----

/// Has the camera take a photo; whoever asked hears of it on the main thread.
fn ask(output: Id, flash: u64, asker: Asker) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let session = session_of(output);
    let connection = connection_of(output);
    let way_up = if connection == 0 {
        1
    } else {
        way_up(angle(connection), is_mirrored(connection, 0))
    };
    let waiting = Waiting { asker, way_up };
    let runs = session != 0 && is_running(session, 0) && connection != 0;
    if !runs {
        return later(move || tell(waiting, None, NOT_RUNNING));
    }
    lock().get_or_insert_with(HashMap::new).insert(number, waiting);
    let words = [number_of(session), number, flash].map(|word| word.to_string());
    if !ask_app("photo", &words.each_ref().map(String::as_str)) {
        photo_came(number, None);
    }
}

fn lock() -> std::sync::MutexGuard<'static, Option<HashMap<u64, Waiting>>> {
    WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn later(work: impl FnOnce() + Send + 'static) {
    run_loop::post(Work::Native(Box::new(work)));
}

extern "C" fn take(this: Id, _: Sel, settings: Id, delegate: Id) {
    let flash = match settings {
        0 => 0,
        settings => runtime::send(settings, "flashMode", &[]) as u64,
    };
    let resolved = runtime::alloc_instance(runtime::class_named("AVCaptureResolvedPhotoSettings"));
    if settings != 0 {
        property_set(resolved, "uniqueID", settings_number(settings, 0) as u64);
    }
    property_set(resolved, "flashEnabled", u64::from(flash == 1));
    if let Some(camera) = Some(session_of(this))
        .filter(|&session| session != 0)
        .and_then(device_of)
        .and_then(camera_of)
    {
        property_set(resolved, "photoWidth", u64::from(camera.photo.0));
        property_set(resolved, "photoHeight", u64::from(camera.photo.1));
    }
    for object in [this, delegate].into_iter().filter(|&object| object != 0) {
        counted::retain(object);
    }
    let asker = Asker::Delegate {
        output: this,
        delegate,
        resolved,
    };
    ask(this, flash, asker);
}

extern "C" fn take_older(this: Id, _: Sel, _connection: Id, handler: usize) {
    let light = Some(session_of(this))
        .filter(|&session| session != 0)
        .and_then(device_of);
    let flash = light.map_or(0, |device| runtime::send(device, "flashMode", &[]) as u64);
    let block = match handler {
        0 => 0,
        handler => block_copy(handler as *mut BlockHeader) as usize,
    };
    ask(this, flash, Asker::Block(block));
}

/// Photo `number` from the phone app as a JPEG file, lying as an iPhone's camera lies; nothing if it
/// could not be taken.
pub fn photo_came(number: u64, jpeg: Option<Vec<u8>>) {
    let waiting = lock().as_mut().and_then(|waiting| waiting.remove(&number));
    if let Some(waiting) = waiting {
        later(move || {
            let jpeg = jpeg.map(|jpeg| marked(&jpeg, waiting.way_up));
            tell(waiting, jpeg, UNKNOWN);
        });
    }
}

// ----- Telling the game -----

fn now() -> CmTime {
    CmTime::new(mach::now_nanos() as i64, 1_000_000_000)
}

fn tell(waiting: Waiting, jpeg: Option<Vec<u8>>, problem: isize) {
    let error = match jpeg {
        Some(_) => 0,
        None => extras::error_autoreleased(ERROR_DOMAIN, problem, "The operation could not be completed"),
    };
    match waiting.asker {
        Asker::Delegate {
            output,
            delegate,
            resolved,
        } => {
            tell_delegate([output, delegate, resolved], jpeg, error);
            for object in [output, delegate, resolved].into_iter().filter(|&object| object != 0) {
                counted::release(object);
            }
        }
        Asker::Block(0) => {}
        Asker::Block(block) => {
            let sample = jpeg.map_or(0, sample_with);
            counted::retain(error);
            let made = [sample, error].into_iter().filter(|&object| object != 0).collect();
            done_blocks::tell_words(block, [sample as usize, error as usize, 0], made);
            block_release(block as *mut BlockHeader);
        }
    }
}

/// The messages of one photo in the order an iPhone sends them.
fn tell_delegate([output, delegate, resolved]: [Id; 3], jpeg: Option<Vec<u8>>, error: Id) {
    let say = |message: &str, words: &[Id]| {
        if delegate != 0 && runtime::responds(delegate, message) {
            runtime::send(delegate, message, words);
        }
    };
    if jpeg.is_some() {
        for part in ["willBeginCapture", "willCapturePhoto", "didCapturePhoto"] {
            say(
                &format!("captureOutput:{part}ForResolvedSettings:"),
                &[output, resolved],
            );
        }
    }
    let photo = jpeg.map_or(0, |jpeg| {
        let photo = runtime::alloc_instance(runtime::class_named("AVCapturePhoto"));
        property_set_object(photo, "resolvedSettings", resolved);
        property_set_new(photo, BYTES, data::make(&jpeg));
        property_set(photo, "takenAt", now().value as u64);
        counted::autorelease(photo)
    });
    say("captureOutput:didFinishProcessingPhoto:error:", &[output, photo, error]);
    say(
        "captureOutput:didFinishCaptureForResolvedSettings:error:",
        &[output, resolved, error],
    );
}

/// The older output's `CMSampleBuffer` around a JPEG file.
fn sample_with(jpeg: Vec<u8>) -> Id {
    let size = jpeg.len();
    let block = core_video::make_block_part(jpeg);
    let sample =
        core_video::make_sample_with_parts(block, 0, now(), CmTime::INVALID, CmTime::INVALID, 1, vec![size], true);
    core_video::released(block);
    sample
}

extern "C" fn sample_bytes(_: Class, _: Sel, sample: Id) -> Id {
    let block = match sample {
        0 => 0,
        sample => core_video::sample_data_buffer(sample),
    };
    let bytes = core_video::with_part_ref(block, |part| part.bytes().to_vec());
    bytes.map_or(0, |bytes| counted::autorelease(data::make(&bytes)))
}

// ----- The photo object -----

extern "C" fn file_bytes(this: Id, _: Sel) -> Id {
    property_get(this, BYTES).unwrap_or(0) as Id
}

/// The picture as the camera lay, so not turned upright.
extern "C" fn picture(this: Id, _: Sel) -> Id {
    let image = runtime::send(
        runtime::class_named("UIImage"),
        "imageWithData:",
        &[file_bytes(this, 0)],
    );
    match image {
        0 => 0,
        image => runtime::send(image, "CGImage", &[]),
    }
}

extern "C" fn timestamp(this: Id, _: Sel) -> CmTime {
    CmTime::new(property_get(this, "takenAt").unwrap_or(0) as i64, 1_000_000_000)
}

extern "C" fn facts(_: Id, _: Sel) -> Id {
    runtime::send(runtime::class_named("NSDictionary"), "dictionary", &[])
}

extern "C" fn dimensions(this: Id, _: Sel) -> Dimensions {
    let side = |key| property_get(this, key).unwrap_or(0) as i32;
    Dimensions {
        width: side("photoWidth"),
        height: side("photoHeight"),
    }
}

// ----- Which way up -----

/// Exif's number for a picture to be turned clockwise by `angle` and then mirrored.
fn way_up(angle: i32, mirrored: bool) -> u8 {
    match (angle, mirrored) {
        (90, false) => 6,
        (180, false) => 3,
        (270, false) => 8,
        (0, true) => 2,
        (90, true) => 5,
        (180, true) => 4,
        (270, true) => 7,
        _ => 1,
    }
}

/// A JPEG file that says which way up it is, in place of what it said of itself before.
fn marked(jpeg: &[u8], way_up: u8) -> Vec<u8> {
    const START: [u8; 2] = [0xFF, 0xD8];
    /// The part of a JPEG file that cameras write their notes into.
    const NOTES: u8 = 0xE1;
    /// Where the notes end and the picture begins.
    const PICTURE: u8 = 0xDA;
    if !jpeg.starts_with(&START) {
        return jpeg.to_vec();
    }
    // A list of one entry: tag 0x0112 (orientation), one short number.
    let mut notes = b"Exif\0\0MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    notes.extend_from_slice(&[way_up, 0, 0, 0, 0, 0, 0]);
    let mut out = Vec::with_capacity(jpeg.len() + notes.len() + 4);
    out.extend_from_slice(&START);
    out.extend_from_slice(&[0xFF, NOTES]);
    out.extend_from_slice(&(notes.len() as u16 + 2).to_be_bytes());
    out.extend_from_slice(&notes);
    let mut at = START.len();
    while let Some(&[0xFF, kind, high, low]) = jpeg.get(at..at + 4) {
        let end = at + 2 + usize::from(u16::from_be_bytes([high, low]));
        if kind == PICTURE || end > jpeg.len() {
            break;
        }
        if kind != NOTES {
            out.extend_from_slice(&jpeg[at..end]);
        }
        at = end;
    }
    out.extend_from_slice(&jpeg[at..]);
    out
}
