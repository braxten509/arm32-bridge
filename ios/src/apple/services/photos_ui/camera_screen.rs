//! `UIImagePickerController` with the phone's camera app and Android's photo picker.
//!
//! The camera app takes the photo or the film; the photo picker shows the library.
//!
//! Used by `super::register` and `super::picker` (with the answer). Without a camera and a photo library the
//! class stays as `screens::controls::picture_picker` made it. Uses `media::video_assets::capture` for the
//! cameras and the player's permission.
//!
//! Choosing from the library needs no permission: the game gets a copy of the one thing chosen.
//!
//! Main parts, in order: `register`, what there is, opening, and telling the game.

use std::sync::atomic::{AtomicU64, Ordering};

use super::picker;
use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::{collections, data, string};
use crate::apple::media::video_assets::capture;
use crate::apple::screens::controls::tell;
use crate::apple::services::phone_services;
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_release, BlockHeader};

/// `UIImagePickerControllerSourceType`: the library, the camera and the saved photos.
const LIBRARY: isize = 0;
const CAMERA: isize = 1;
const SAVED: isize = 2;
/// `UIImagePickerControllerCameraDeviceFront`.
const FRONT: isize = 1;
/// `UIImagePickerControllerCameraCaptureModeVideo`.
const FILM_MODE: isize = 1;
/// `UIImagePickerControllerQualityTypeLow`.
const LOW_QUALITY: isize = 2;
const PICTURE: &str = "public.image";
const FILM: &str = "public.movie";
const FILM_ENDINGS: [&str; 6] = ["mp4", "mov", "m4v", "3gp", "webm", "mkv"];

fn has_library() -> bool {
    phone_services::offers("photos")
}

fn has_any_camera() -> bool {
    capture::has_camera(false) || capture::has_camera(true)
}

/// To be run after the phone's cameras and services are known.
pub fn register() {
    if !has_any_camera() && !has_library() {
        return;
    }
    let class = runtime::class_named("UIImagePickerController");
    class_methods(
        class,
        &[
            ("isSourceTypeAvailable:", has_source as usize),
            ("availableMediaTypesForSourceType:", kinds as usize),
            ("isCameraDeviceAvailable:", has_side as usize),
            ("isFlashAvailableForCameraDevice:", has_flash as usize),
            ("availableCaptureModesForCameraDevice:", modes as usize),
        ],
    );
    methods(class, &[("gamebridgeAnswerShown", shown as usize)]);
}

// ----- What there is -----

extern "C" fn has_source(_: Class, _: Sel, source: isize) -> bool {
    match source {
        CAMERA => has_any_camera(),
        LIBRARY | SAVED => has_library(),
        _ => false,
    }
}

extern "C" fn kinds(class: Class, selector: Sel, source: isize) -> Id {
    if !has_source(class, selector, source) {
        return 0;
    }
    collections::array_autoreleased(&[string::hand_out(PICTURE), string::hand_out(FILM)])
}

extern "C" fn has_side(_: Class, _: Sel, side: isize) -> bool {
    capture::has_camera(side == FRONT)
}

extern "C" fn has_flash(_: Class, _: Sel, side: isize) -> bool {
    capture::has_light(side == FRONT)
}

/// Photos and films.
extern "C" fn modes(_: Class, _: Sel, side: isize) -> Id {
    if !capture::has_camera(side == FRONT) {
        return 0;
    }
    let numbers = [0, FILM_MODE as i64].map(|mode| counted::autorelease(collections::number_int(mode)));
    collections::array_autoreleased(&numbers)
}

// ----- Opening -----

fn number(screen: Id, key: &'static str, usual: isize) -> isize {
    property_get(screen, key).map_or(usual, |value| value as isize)
}

/// Whether the game's `mediaTypes` ask for pictures and for films; unset means pictures.
fn wanted(screen: Id) -> (bool, bool) {
    let types = property_get(screen, "mediaTypes").unwrap_or(0) as Id;
    if types == 0 {
        return (true, false);
    }
    let types: Vec<String> = collections::array_items(types).into_iter().map(string::get).collect();
    let films = types.iter().any(|kind| kind == FILM);
    (types.iter().any(|kind| kind == PICTURE) || !films, films)
}

extern "C" fn shown(this: Id, _: Sel) {
    match number(this, "sourceType", LIBRARY) {
        CAMERA if has_any_camera() => open_camera(this),
        LIBRARY | SAVED if has_library() => {
            let chosen = match wanted(this) {
                (true, false) => "image/*",
                (false, true) => "video/*",
                _ => "",
            };
            picker::open_for(this, chosen, 1);
        }
        _ => {
            crate::log!("photo picker shown: its source isn't here, telling the game the user cancelled");
            cancelled(this);
        }
    }
}

/// Asks the player if nobody did yet, then opens the camera app as the screen is set up.
fn open_camera(screen: Id) {
    counted::retain(screen);
    let answered = answer_block(Box::new(move |words: [usize; 3]| {
        // Told on another thread.
        crate::apple::screens::controls::later(move || {
            if words[0] & 0xFF != 0 {
                open_camera_app(screen);
            } else {
                cancelled(screen);
            }
            counted::release(screen);
        });
    }));
    capture::request(answered);
    block_release(answered as *mut BlockHeader);
}

fn open_camera_app(screen: Id) {
    let front = number(screen, "cameraDevice", 0) == FRONT;
    let (pictures, films) = wanted(screen);
    let film = films && (!pictures || number(screen, "cameraCaptureMode", 0) == FILM_MODE);
    let mut words = String::from(if film { "film" } else { "camera" });
    let mut most_seconds = 1;
    if film {
        if number(screen, "videoQuality", 1) == LOW_QUALITY {
            words.push_str(" small");
        }
        let seconds = f64::from_bits(property_get(screen, "videoMaximumDuration").unwrap_or(0));
        most_seconds = if seconds > 0.0 { seconds.ceil() as i32 } else { 600 };
    }
    if front {
        words.push_str(" front");
    }
    picker::open_for(screen, &words, most_seconds);
}

fn delegate(screen: Id) -> Id {
    runtime::send(screen, "delegate", &[])
}

fn cancelled(screen: Id) {
    tell(delegate(screen), "imagePickerControllerDidCancel:", &[screen]);
}

// ----- Telling the game -----

/// Moves a copy into the game's own temporary folder, where an iPhone would put it.
fn keep_temporary(file: &str, ending: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let kept = format!("{}/tmp/picked-{}-{number}.{ending}", bundle::home(), std::process::id());
    let moved = std::fs::rename(file, &kept).or_else(|_| {
        std::fs::copy(file, &kept)?;
        std::fs::remove_file(file)
    });
    match moved {
        Ok(()) => kept,
        Err(_) => file.to_string(),
    }
}

fn url_of(path: &str) -> Id {
    runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::hand_out(path)],
    )
}

/// What the camera app took or the player chose, or none when they went back.
pub(super) fn finish(screen: Id, file: Option<&String>) {
    let Some(file) = file else {
        return cancelled(screen);
    };
    let ending = std::path::Path::new(file)
        .extension()
        .and_then(|ending| ending.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let named = |key: &str, value: Id| (string::hand_out(key), value);
    if FILM_ENDINGS.contains(&ending.as_str()) {
        let url = url_of(&keep_temporary(file, &ending));
        let info = [
            named("UIImagePickerControllerMediaType", string::hand_out(FILM)),
            named("UIImagePickerControllerMediaURL", url),
        ];
        return finished(screen, &info, 0);
    }
    // From its bytes, so that a file with the player's photo need not stay.
    let bytes = std::fs::read(file);
    let from_library = number(screen, "sourceType", LIBRARY) != CAMERA;
    let kept = from_library.then(|| keep_temporary(file, &ending));
    if !from_library {
        let _ = std::fs::remove_file(file);
    }
    let picture = bytes.map_or(0, |bytes| {
        let bytes = counted::autorelease(data::make(&bytes));
        runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[bytes])
    });
    if picture == 0 {
        return cancelled(screen);
    }
    let mut info = vec![
        named("UIImagePickerControllerMediaType", string::hand_out(PICTURE)),
        named("UIImagePickerControllerOriginalImage", picture),
    ];
    // Android has no crop step, so what an iPhone would give as cut out is the whole picture.
    if property_get(screen, "allowsEditing").unwrap_or(0) != 0 {
        info.push(named("UIImagePickerControllerEditedImage", picture));
    }
    if let Some(kept) = kept {
        info.push(named("UIImagePickerControllerImageURL", url_of(&kept)));
    }
    finished(screen, &info, picture);
}

/// Tells the delegate, the older way (with `picture` alone) where that is the only one it knows.
fn finished(screen: Id, info: &[(Id, Id)], picture: Id) {
    let listener = delegate(screen);
    let message = "imagePickerController:didFinishPickingMediaWithInfo:";
    if picture != 0 && listener != 0 && !runtime::responds(listener, message) {
        let older = "imagePickerController:didFinishPickingImage:editingInfo:";
        tell(listener, older, &[screen, picture, 0]);
        return;
    }
    let info = collections::dictionary_from(info);
    tell(listener, message, &[screen, info]);
    counted::release(info);
}
