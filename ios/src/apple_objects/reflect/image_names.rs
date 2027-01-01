//! Which file a class comes from, class lookup by name, and the runtime's two hooks.
//!
//! Used by `super::register`, `super::system_code`, `objc_getClass` and its relatives, and `NSClassFromString`
//! (`look_up_class`). Uses `super::super::runtime`, `super::classes` and
//! `crate::loader::images`.
//!
//! The game's classes name the file they are in. Our stand-ins name the Apple library that
//! has the class on an iPhone, told by the name's beginning. Classes made while running
//! have no file.
//!
//! Main parts, in order: framework table, `look_up_class`, `register`, the hook setters
//! and default hooks, then the image-name queries.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use rustc_hash::FxHashMap as HashMap;

use crate::apple_system::threads::lasting::Lasting;
use crate::loader::images::{self, Loaded};
use crate::loader::symbols::{leak_cstr, Registry};

use super::super::runtime::{self, cstr, lock, Class, Id};
use super::{class_read_only, classes, read};

const CLASS_RO_NAME_OFFSET: usize = 24;
const POINTER_BYTES: usize = 8;
const RUNTIME_LIBRARY: &str = "/usr/lib/libobjc.A.dylib";
/// Class-name beginnings and the framework that has such classes.
const FRAMEWORK_PREFIXES: &[(&str, &str)] = &[
    ("NS", "Foundation"),
    ("UI", "UIKit"),
    ("CA", "QuartzCore"),
    ("CI", "CoreImage"),
    ("CL", "CoreLocation"),
    ("CM", "CoreMotion"),
    ("CT", "CoreTelephony"),
    ("CK", "CloudKit"),
    ("AV", "AVFoundation"),
    ("GK", "GameKit"),
    ("GC", "GameController"),
    ("GL", "GLKit"),
    ("SK", "StoreKit"),
    ("MF", "MessageUI"),
    ("MK", "MapKit"),
    ("MP", "MediaPlayer"),
    ("EA", "OpenGLES"),
    ("WK", "WebKit"),
    ("PH", "Photos"),
    ("LA", "LocalAuthentication"),
    ("UN", "UserNotifications"),
    ("SF", "SafariServices"),
    ("AD", "iAd"),
    ("AS", "AuthenticationServices"),
    ("AB", "AddressBook"),
    ("CN", "Contacts"),
    ("EK", "EventKit"),
    ("PK", "PassKit"),
    ("SL", "Social"),
    ("AC", "Accounts"),
    ("MC", "MultipeerConnectivity"),
    ("SC", "SceneKit"),
    ("MT", "Metal"),
    ("NW", "Network"),
];

/// The installed hooks (0: the runtime's own answer).
static GET_CLASS_HOOK: AtomicUsize = AtomicUsize::new(0);
static GET_IMAGE_NAME_HOOK: AtomicUsize = AtomicUsize::new(0);

/// Names the game's class hook is being asked about, for each thread.
static ASKING: Lasting<RefCell<BTreeSet<String>>> = Lasting::new();

type GetClassHook = extern "C" fn(*const libc::c_char, *mut Class) -> u8;
type GetImageNameHook = extern "C" fn(Class, *mut usize) -> u8;

/// The class named `name` as `objc_getClass` finds it, through the game's hook if any.
pub(crate) fn look_up_class(name: *const libc::c_char) -> Class {
    if name.is_null() {
        return 0;
    }
    let wanted = unsafe { cstr(name as usize) };
    let found = runtime::class_named(&wanted);
    let hook = GET_CLASS_HOOK.load(Ordering::Acquire);
    runtime::set_up_swift_class(found);
    // As Apple's runtime: the hook is asked only about names not found, and not again
    // for a name this thread is already asking it about.
    if found != 0 || hook == 0 || !ASKING.with(|asking| asking.borrow_mut().insert(wanted.clone())) {
        return found;
    }
    let hook: GetClassHook = unsafe { std::mem::transmute(hook) };
    let mut class = 0;
    let answered = hook(name, &mut class) != 0;
    ASKING.with(|asking| asking.borrow_mut().remove(&wanted));
    if answered {
        class
    } else {
        0
    }
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("objc_setHook_getClass", set_get_class_hook as usize);
    registry.function("objc_setHook_getImageName", set_get_image_name_hook as usize);
    registry.function("objc_addLoadImageFunc", add_load_image_function as usize);
    registry.function("class_getImageName", class_get_image_name as usize);
    registry.function("objc_copyImageNames", copy_image_names as usize);
    registry.function("objc_copyClassNamesForImage", copy_class_names_for_image as usize);
}

/// The new hook takes over; the one it replaces is handed back for it to call.
extern "C" fn set_get_class_hook(hook: usize, previous: *mut usize) {
    set_hook(&GET_CLASS_HOOK, hook, default_get_class as usize, previous);
}

extern "C" fn set_get_image_name_hook(hook: usize, previous: *mut usize) {
    set_hook(&GET_IMAGE_NAME_HOOK, hook, default_get_image_name as usize, previous);
}

fn set_hook(installed: &AtomicUsize, hook: usize, default: usize, previous: *mut usize) {
    if hook == 0 || previous.is_null() {
        return;
    }
    let old = installed.swap(hook, Ordering::AcqRel);
    unsafe { *previous = if old == 0 { default } else { old } };
}

extern "C" fn default_get_class(name: *const libc::c_char, class: *mut Class) -> u8 {
    let found = runtime::class_named(&unsafe { cstr(name as usize) });
    unsafe { *class = found };
    u8::from(found != 0)
}

extern "C" fn default_get_image_name(class: Class, name: *mut usize) -> u8 {
    let found = image_name(class);
    unsafe { *name = found };
    u8::from(found != 0)
}

/// objc_addLoadImageFunc: `function(header)` hears of every file loaded already, and of each
/// later one before its `+load` methods run. That is when dyld's own callbacks run here too.
extern "C" fn add_load_image_function(function: usize) {
    images::register_add_callback(function);
}

extern "C" fn class_get_image_name(class: Class) -> usize {
    if class == 0 {
        return 0;
    }
    let hook = GET_IMAGE_NAME_HOOK.load(Ordering::Acquire);
    if hook == 0 {
        return image_name(class);
    }
    let hook: GetImageNameHook = unsafe { std::mem::transmute(hook) };
    let mut name = 0;
    if hook(class, &mut name) != 0 {
        name
    } else {
        0
    }
}

/// The path of the file or library that has `class`, as a C string (0: none).
fn image_name(class: Class) -> usize {
    if let Some(file) = images::image_containing(class) {
        return file.path_address;
    }
    let (name, partner) = {
        let runtime = lock();
        match runtime.classes.get(&class) {
            Some(record) => (record.name.clone(), record.partner),
            None => return 0,
        }
    };
    if classes::is_made_at_runtime(class) || classes::is_made_at_runtime(partner) {
        return 0;
    }
    system_path(&library_of(&name))
}

/// Where an iPhone keeps the class of this name.
pub(super) fn library_of(class_name: &str) -> String {
    if matches!(class_name, "NSObject" | "Object" | "Protocol") {
        return RUNTIME_LIBRARY.into();
    }
    if class_name == "ASIdentifierManager" {
        return "/System/Library/Frameworks/AdSupport.framework/AdSupport".into();
    }
    let framework = FRAMEWORK_PREFIXES
        .iter()
        .find(|(prefix, _)| {
            class_name
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with(|next: char| next.is_ascii_uppercase()))
        })
        .map_or("CoreFoundation", |(_, framework)| framework);
    format!("/System/Library/Frameworks/{framework}.framework/{framework}")
}

pub(super) fn system_path(path: &str) -> usize {
    static PATHS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
    *PATHS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::default)
        .entry(path.to_string())
        .or_insert_with(|| leak_cstr(path))
}

fn has_classes(file: &Loaded) -> bool {
    ["__DATA", "__DATA_CONST", "__DATA_DIRTY"]
        .iter()
        .any(|segment| file.image.section(segment, "__objc_imageinfo").is_some())
}

/// The libraries our stand-in classes stand for.
fn system_libraries() -> BTreeSet<String> {
    classes::registered_classes()
        .into_iter()
        .filter(|&class| images::image_containing(class).is_none() && !classes::is_made_at_runtime(class))
        .map(|class| library_of(&lock().class_name(class)))
        .collect()
}

/// objc_copyImageNames: a malloc'd list, ending in NULL, of the files with classes.
extern "C" fn copy_image_names(count: *mut u32) -> usize {
    let mut names: Vec<usize> = images::all_images()
        .into_iter()
        .filter(|file| has_classes(file))
        .map(|file| file.path_address)
        .collect();
    names.extend(system_libraries().iter().map(|path| system_path(path)));
    malloc_names(&names, count)
}

/// Names of the classes in one file, in a malloc'd list ending in NULL; the names
/// themselves stay owned by the program.
extern "C" fn copy_class_names_for_image(image: *const libc::c_char, count: *mut u32) -> usize {
    if image.is_null() {
        return malloc_names(&[], count);
    }
    let path = unsafe { cstr(image as usize) };
    let file = images::all_images().into_iter().find(|file| file.path == path);
    let chosen: Vec<Id> = match file {
        Some(file) => runtime::image_classes()
            .into_iter()
            .filter(|&class| class >= file.start && class < file.end)
            .collect(),
        None => classes_of_library(&path),
    };
    let names: Vec<usize> = chosen
        .into_iter()
        .map(|class| unsafe { read::<usize>(class_read_only(class) + CLASS_RO_NAME_OFFSET) })
        .collect();
    malloc_names(&names, count)
}

/// The classes of ours that stand for those of one of Apple's libraries.
pub(super) fn classes_of_library(path: &str) -> Vec<Class> {
    classes::registered_classes()
        .into_iter()
        .filter(|&class| images::image_containing(class).is_none() && !classes::is_made_at_runtime(class))
        .filter(|&class| library_of(&lock().class_name(class)) == path)
        .collect()
}

fn malloc_names(names: &[usize], count: *mut u32) -> usize {
    if !count.is_null() {
        unsafe { *count = names.len() as u32 };
    }
    if names.is_empty() {
        return 0;
    }
    let list = unsafe { libc::calloc(names.len() + 1, POINTER_BYTES) } as *mut usize;
    for (index, &name) in names.iter().enumerate() {
        unsafe { *list.add(index) = name };
    }
    list as usize
}
