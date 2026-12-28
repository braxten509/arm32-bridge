//! `PHPickerViewController`: the player picks pictures or videos in Android's own photo picker.
//!
//! Used by `super::register`, and by `loader::android_photos` with the answer. Uses
//! `crate::apple::shared`, `crate::apple::core_data`, `screens::controls` and `super::filter`.
//!
//! Main parts, in order: the classes' table, `register`, opening the picker, its answer, and results.
//!
//! The picker never gives the game the whole library, only copies of what the player chose. Where
//! there is no picker (a computer), it answers as if the player closed it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::filter;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::screens::controls::{call_block_later_releasing, tell};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// The pickers waiting for their answer, each held until it comes.
static WAITING: Mutex<Option<HashMap<u64, Id>>> = Mutex::new(None);
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

const CONFIGURATION: &[(&str, Kind)] = &[
    ("preferredAssetRepresentationMode", Kind::Whole(0)),
    ("selection", Kind::Whole(0)),
    ("selectionLimit", Kind::Whole(1)),
    ("minimumSelectionLimit", Kind::Whole(0)),
    ("filter", Kind::Copied),
    ("preselectedAssetIdentifiers", Kind::Copied),
    ("mode", Kind::Whole(0)),
    ("edgesWithoutContentMargins", Kind::Whole(0)),
    ("disabledCapabilities", Kind::Whole(0)),
    ("metadataOptions", Kind::Strong),
    ("primaryButtonType", Kind::Whole(0)),
    ("secondaryButtonType", Kind::Whole(0)),
    ("containerIdentifier", Kind::Copied),
    ("prompt", Kind::Copied),
    ("title", Kind::Copied),
    ("photoLibrary", Kind::Strong),
];

/// What `updatePickerUsingConfiguration:` can change; a nil or unset value leaves things as they are.
const UPDATE: &[(&str, Kind)] = &[
    ("selectionLimit", Kind::Whole(-1)),
    ("minimumSelectionLimit", Kind::Whole(-1)),
    ("edgesWithoutContentMargins", Kind::Whole(-1)),
    ("prompt", Kind::Copied),
    ("title", Kind::Copied),
    ("primaryButtonType", Kind::Whole(-1)),
    ("secondaryButtonType", Kind::Whole(-1)),
    ("containerIdentifier", Kind::Copied),
];

const CLASSES: &[Described] = &[
    Described {
        name: "PHPickerConfiguration",
        properties: CONFIGURATION,
        of_object: &[("initWithPhotoLibrary:", Answer::Fill(&["photoLibrary"]))],
        ..BARE
    },
    Described {
        name: "PHPickerUpdateConfiguration",
        properties: UPDATE,
        ..BARE
    },
    Described {
        name: "PHPickerResult",
        properties: &[("itemProvider", Kind::Strong), ("assetIdentifier", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "PHPickerCapabilities",
        ..BARE
    },
    Described {
        name: "PHPickerViewController",
        parent: "UIViewController",
        properties: &[("configuration", Kind::Copied), ("delegate", Kind::Weak)],
        of_object: &[
            ("initWithConfiguration:", Answer::Fill(&["configuration"])),
            // These arrange pictures on Apple's picker screen; Android's picker keeps its own.
            ("deselectAssetsWithIdentifiers:", Answer::Nothing),
            ("moveAssetWithIdentifier:afterAssetWithIdentifier:", Answer::Nothing),
            ("scrollToInitialPosition", Answer::Nothing),
            ("zoomIn", Answer::Nothing),
            ("zoomOut", Answer::Nothing),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let picker = runtime::class_named("PHPickerViewController");
    methods(
        picker,
        &[
            // Sent once the screen is up, by presentations and popovers alike.
            ("gamebridgeAnswerShown", open as usize),
            ("updatePickerUsingConfiguration:", update as usize),
        ],
    );
    methods(
        runtime::class_named("PHPickerResult"),
        &[(
            "requestThumbnailImageURLForPreferredSize:resultHandler:",
            thumbnail as usize,
        )],
    );
}

fn waiting() -> std::sync::MutexGuard<'static, Option<HashMap<u64, Id>>> {
    WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

extern "C" fn open(this: Id, _: Sel) {
    let configuration = property_get(this, "configuration").unwrap_or(0) as Id;
    let (kinds, limit) = match configuration {
        0 => (filter::IMAGES | filter::VIDEOS, 1),
        configuration => (
            filter::kinds_of(property_get(configuration, "filter").unwrap_or(0) as Id),
            property_get(configuration, "selectionLimit").unwrap_or(1),
        ),
    };
    let kinds = match kinds {
        filter::IMAGES => "image/*",
        filter::VIDEOS => "video/*",
        _ => "",
    };
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    waiting()
        .get_or_insert_with(HashMap::new)
        .insert(token, counted::retain(this));
    // A limit of 0 means as many as the player likes.
    let limit = i32::try_from(limit).unwrap_or(i32::MAX);
    if !pick_media(token, kinds, limit) {
        crate::log!("PHPickerViewController: there is no photo picker here; closing it");
        media_picked(token, Vec::new());
    }
}

#[cfg(all(target_arch = "aarch64", target_os = "android"))]
fn pick_media(token: u64, kinds: &str, limit: i32) -> bool {
    crate::doors::services::pick_media(token, kinds, limit)
}

#[cfg(not(all(target_arch = "aarch64", target_os = "android")))]
fn pick_media(_token: u64, _kinds: &str, _limit: i32) -> bool {
    false
}

/// Opens the phone's camera app or its photo picker for a `UIImagePickerController`, which hears of the
/// file as `camera_screen::finish` says. `kinds` is what `IosPhotoPicker.kt` takes; `limit` is a film's
/// most seconds.
pub(super) fn open_for(screen: Id, kinds: &str, limit: i32) {
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    waiting()
        .get_or_insert_with(HashMap::new)
        .insert(token, counted::retain(screen));
    if !pick_media(token, kinds, limit) {
        media_picked(token, Vec::new());
    }
}

/// The files the player chose, from any thread; the delegate hears of them on the main one.
pub fn media_picked(token: u64, files: Vec<String>) {
    run_loop::post(run_loop::Work::Native(Box::new(move || finish(token, &files))));
}

fn finish(token: u64, files: &[String]) {
    let Some(picker) = waiting().as_mut().and_then(|waiting| waiting.remove(&token)) else {
        return;
    };
    if runtime::is_kind_of(picker, runtime::class_named("UIImagePickerController")) {
        super::camera_screen::finish(picker, files.first());
        return counted::release(picker);
    }
    let results: Vec<Id> = files.iter().filter_map(|file| result(file)).collect();
    let list = collections::array_from(&results);
    let delegate = property_get(picker, "delegate").unwrap_or(0) as Id;
    tell(delegate, "picker:didFinishPicking:", &[picker, list]);
    counted::release(list);
    for result in results {
        counted::release(result);
    }
    counted::release(picker);
}

/// A result whose item provider offers the chosen file, owned by the caller.
fn result(file: &str) -> Option<Id> {
    let path = string::make(file);
    let class = runtime::class_named("NSURL");
    let address = runtime::send(class, "fileURLWithPath:", &[path]);
    counted::release(path);
    let provider = runtime::send(runtime::class_named("NSItemProvider"), "alloc", &[]);
    let provider = runtime::send(provider, "initWithContentsOfURL:", &[address]);
    if provider == 0 {
        return None;
    }
    let name = std::path::Path::new(file).file_stem()?.to_string_lossy().into_owned();
    let name = string::make(&name);
    runtime::send(provider, "setSuggestedName:", &[name]);
    counted::release(name);
    let result = runtime::alloc_instance(runtime::class_named("PHPickerResult"));
    property_set_object(result, "itemProvider", provider);
    property_set_object(result, "file", address);
    counted::release(provider);
    Some(result)
}

/// `void (^)(NSURL *, NSError *)`: the chosen file itself serves as the picture of its own.
extern "C" fn thumbnail(this: Id, _: Sel, _least_size: isize, handler: usize) {
    let file = property_get(this, "file").unwrap_or(0) as Id;
    let kept = counted::retain(file);
    call_block_later_releasing(handler, [file as usize, 0, 0], vec![kept]);
}

extern "C" fn update(this: Id, _: Sel, changes: Id) {
    let configuration = property_get(this, "configuration").unwrap_or(0) as Id;
    if configuration == 0 || changes == 0 {
        return;
    }
    for &(key, kind) in UPDATE {
        let Some(value) = property_get(changes, key) else {
            continue;
        };
        match kind {
            Kind::Copied if value != 0 => property_set_object(configuration, key, value as Id),
            Kind::Whole(_) if value as isize >= 0 => {
                crate::apple::shared::properties::property_set(configuration, key, value);
            }
            _ => {}
        }
    }
}
