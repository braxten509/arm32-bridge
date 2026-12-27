//! `UINib` file lookup, archive caching, instantiation pipeline, and main nib startup.
//!
//! Used by `super::register` (via `register`), `crate::apple::services::app` (via `load_main_nib`),
//! and UIKit callers invoking `+[UINib nibWithNibName:bundle:]` or `-[NSBundle loadNibNamed:...]`.
//!
//! Uses `super::{archive, decoder, outlet_collection, placeholders}`,
//! `crate::apple::core_data::{collections, data, plist, string}`,
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::system_information`, and `crate::loader::try_app_folder`.
//!
//! Main parts, in order: cache and layout constants, `NibFile`, public main-nib helpers, `register`,
//! bundle lookup and instantiation helpers, and Objective-C `UINib`/`NSBundle` methods.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::archive::{parse, Archive};
use super::decoder::{decode_object, finish_coder, new_coder, with_state};
use super::outlet_collection::with_nib_placeholders;
use super::placeholders::with_keyed_proxies;
use crate::apple::core_data::{collections, data, plist, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::system_information;
use crate::loader::try_app_folder;

const NIB_FILE_OFFSET: usize = 8;
const NIB_INSTANCE_SIZE: usize = 16;
const KEYED_PLIST_MAGIC: &[u8; 8] = b"bplist00";

/// Parsed nib archives cached by `(bundle_folder, nib_name)` so repeated loads skip disk parsing.
static READ_NIBS: Mutex<Option<HashMap<(String, String), NibPayload>>> = Mutex::new(None);

#[derive(Clone)]
enum NibPayload {
    Archive(Arc<Archive>),
    KeyedPlist(Arc<Vec<u8>>),
}

struct NibFile {
    payload: NibPayload,
    bundle: Id,
}

/// Returns the main nib name from `Info.plist`, checking the device-specific variant first.
pub fn main_nib_name(info: &plist::Value, tablet: bool) -> Option<String> {
    let variant = if tablet {
        "NSMainNibFile~ipad"
    } else {
        "NSMainNibFile~iphone"
    };
    [variant, "NSMainNibFile"]
        .into_iter()
        .find_map(|key| match info.get(key) {
            Some(plist::Value::String(name)) if !name.is_empty() => Some(name.clone()),
            _ => None,
        })
}

/// Loads the main nib named in `info` with `app` as owner and retains its top-level objects.
///
/// Mirrors what `UIApplicationMain` runs before launch callbacks so outlets populate the app
/// delegate and main window. Returns 0 when `info` specifies no main nib or loading fails.
pub fn load_main_nib_from(info: &plist::Value, bundle: Id, app: Id, tablet: bool) -> Id {
    let Some(name) = main_nib_name(info, tablet) else {
        return 0;
    };
    let top = runtime::send(bundle, "loadNibNamed:owner:options:", &[string::make(&name), app, 0]);
    if top == 0 {
        crate::log!("main nib {name}: can't be opened");
        return 0;
    }
    crate::log!("main nib {name}: {} objects", collections::array_items(top).len());
    runtime::send(top, "retain", &[])
}

/// Loads the running app's main nib from its bundle `Info.plist`, or returns 0 if none is configured.
pub fn load_main_nib(app: Id) -> Id {
    let Some(app_folder) = try_app_folder() else {
        return 0;
    };
    let Some(info) = std::fs::read(format!("{app_folder}/Info.plist"))
        .ok()
        .and_then(|bytes| plist::parse(&bytes))
    else {
        return 0;
    };
    let tablet = system_information::device_model().starts_with("iPad");
    load_main_nib_from(
        &info,
        runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]),
        app,
        tablet,
    )
}

/// Registers `UINib` and attaches `-loadNibNamed:owner:options:` to `NSBundle`.
pub(super) fn register() {
    let nib = define_class("UINib", "NSObject", NIB_INSTANCE_SIZE);
    class_methods(
        nib,
        &[
            ("nibWithNibName:bundle:", nib_with_name as usize),
            ("nibWithData:bundle:", nib_with_data as usize),
        ],
    );
    methods(
        nib,
        &[
            ("initWithCoder:", nib_init_with_coder as usize),
            ("instantiateWithOwner:options:", nib_instantiate as usize),
        ],
    );
    methods(
        runtime::class_named("NSBundle"),
        &[("loadNibNamed:owner:options:", bundle_load_nib as usize)],
    );
}

fn nib_file(nib: Id) -> Option<&'static NibFile> {
    let file = unsafe { *((nib + NIB_FILE_OFFSET) as *const *const NibFile) };
    (nib != 0 && !file.is_null()).then(|| unsafe { &*file })
}

fn set_nib_file(nib: Id, archive: Archive, bundle: Id) -> Id {
    set_shared_nib_file(nib, NibPayload::Archive(Arc::new(archive)), bundle)
}

fn set_shared_nib_file(nib: Id, payload: NibPayload, bundle: Id) -> Id {
    unsafe { *((nib + NIB_FILE_OFFSET) as *mut *const NibFile) = Box::into_raw(Box::new(NibFile { payload, bundle })) };
    nib
}

fn parse_nib_payload(bytes: &[u8]) -> Result<NibPayload, String> {
    if bytes.starts_with(KEYED_PLIST_MAGIC) {
        return Ok(NibPayload::KeyedPlist(Arc::new(bytes.to_vec())));
    }
    parse(bytes).map(|archive| NibPayload::Archive(Arc::new(archive)))
}

fn nib_from_bytes(bytes: &[u8], bundle: Id, place: &str) -> Id {
    match parse_nib_payload(bytes) {
        Ok(payload) => set_shared_nib_file(runtime::alloc_instance(runtime::class_named("UINib")), payload, bundle),
        Err(error) => {
            crate::log!("UINib: {place} can't be read: {error}");
            0
        }
    }
}

/// Finds and reads the compiled nib bytes for `name` inside `folder`.
///
/// Checks device-suffixed `~iphone`/`~ipad` variants before unsuffixed files, searching the bundle
/// root before `en.lproj`, `English.lproj`, and `Base.lproj`. Handles `.nib` directory packages by
/// reading `runtime.nib` or the last `.nib` file inside.
fn find_nib(folder: &str, name: &str) -> Option<(String, Vec<u8>)> {
    let name = name.strip_suffix(".nib").unwrap_or(name);
    let device = if system_information::device_model().starts_with("iPad") {
        "~ipad"
    } else {
        "~iphone"
    };
    let places: Vec<String> = if name.starts_with('/') {
        vec![String::new()]
    } else {
        ["", "en.lproj/", "English.lproj/", "Base.lproj/"]
            .iter()
            .map(|place| format!("{folder}/{place}"))
            .collect()
    };
    for place in &places {
        for file in [format!("{name}{device}.nib"), format!("{name}.nib")] {
            let path = PathBuf::from(format!("{place}{file}"));
            let inner = if path.is_dir() {
                let mut files: Vec<_> = std::fs::read_dir(&path)
                    .ok()?
                    .filter_map(|entry| entry.ok().map(|item| item.path()))
                    .filter(|candidate| candidate.extension().is_some_and(|extension| extension == "nib"))
                    .collect();
                files.sort();
                let runtime_nib = path.join("runtime.nib");
                if runtime_nib.is_file() {
                    Some(runtime_nib)
                } else {
                    files.pop()
                }
            } else {
                path.is_file().then_some(path)
            };
            if let Some(found) = inner {
                if let Ok(bytes) = std::fs::read(&found) {
                    return Some((found.to_string_lossy().into_owned(), bytes));
                }
            }
        }
    }
    None
}

/// Instantiates a nib's objects in UIKit's order and returns its top-level objects array.
///
/// Decodes connections, top-level objects, visible windows, all objects, accessibility entries,
/// and key-value pairs; applies configurations and connections; wakes non-placeholder objects;
/// shows visible windows; and finishes the coder.
fn instantiate_keyed_nib(bytes: &[u8], owner: Id, externals: Id) -> Id {
    let raw = counted::autorelease(data::make(bytes));
    let unarchiver = runtime::send(
        runtime::send(runtime::class_named("NSKeyedUnarchiver"), "alloc", &[]),
        "initForReadingWithData:",
        &[raw],
    );
    if unarchiver == 0 {
        return counted::autorelease(collections::array_from(&[]));
    }
    let ((connections, top, windows, objects, accessibility, attributes), placeholders) =
        with_keyed_proxies(owner, externals, || {
            let root = |key: &str| {
                let decoded = runtime::send(unarchiver, "decodeObjectForKey:", &[string::make(key)]);
                collections::array_items(decoded)
            };
            (
                root("UINibConnectionsKey"),
                root("UINibTopLevelObjectsKey"),
                root("UINibVisibleWindowsKey"),
                root("UINibObjectsKey"),
                root("UINibAccessibilityConfigurationsKey"),
                root("UINibKeyValuePairsKey"),
            )
        });
    let mut held_placeholders = placeholders.clone();
    if owner != 0 && !held_placeholders.contains(&owner) {
        held_placeholders.push(owner);
    }
    with_nib_placeholders(&held_placeholders, || {
        for (list, message) in [
            (&accessibility, "applyConfiguration"),
            (&attributes, "apply"),
            (&connections, "connect"),
        ] {
            for &item in list {
                if item != 0 && runtime::responds(item, message) {
                    runtime::send(item, message, &[]);
                }
            }
        }
    });
    let is_real = |object: &Id| *object != 0 && *object != owner && !placeholders.contains(object);
    for object in objects.iter().filter(|object| is_real(object)) {
        if runtime::responds(*object, "awakeFromNib") {
            runtime::send(*object, "awakeFromNib", &[]);
        }
    }
    for window in windows.iter().filter(|window| is_real(window)) {
        if runtime::responds(*window, "makeKeyAndVisible") {
            runtime::send(*window, "makeKeyAndVisible", &[]);
        }
    }
    runtime::send(unarchiver, "finishDecoding", &[]);
    counted::release(unarchiver);
    let filtered: Vec<Id> = top.into_iter().filter(|object| is_real(object)).collect();
    counted::autorelease(collections::array_from(&filtered))
}

fn instantiate(file: &NibFile, owner: Id, options: Id) -> Id {
    let externals = if options == 0 {
        0
    } else {
        runtime::send(options, "objectForKey:", &[string::make("UINibExternalObjects")])
    };
    let archive = match &file.payload {
        NibPayload::Archive(archive) => archive.clone(),
        NibPayload::KeyedPlist(bytes) => return instantiate_keyed_nib(bytes, owner, externals),
    };
    let coder = new_coder(archive, file.bundle, owner, externals);
    let root = |key: &str| collections::array_items(decode_object(coder, 0, string::make(key)));
    let connections = root("UINibConnectionsKey");
    let top = root("UINibTopLevelObjectsKey");
    let windows = root("UINibVisibleWindowsKey");
    let objects = root("UINibObjectsKey");
    let accessibility = root("UINibAccessibilityConfigurationsKey");
    let attributes = root("UINibKeyValuePairsKey");
    let variations = decode_object(coder, 0, string::hand_out("UINibTraitStorageListsKey"));
    let placeholders = with_state(coder, |state| state.placeholders.clone()).unwrap_or_default();
    with_nib_placeholders(&placeholders, || {
        for (list, message) in [
            (&accessibility, "applyConfiguration"),
            (&attributes, "apply"),
            (&connections, "connect"),
        ] {
            for &item in list.iter() {
                if item != 0 && runtime::responds(item, message) {
                    runtime::send(item, message, &[]);
                }
            }
        }
    });
    crate::apple::screens::storyboard::trait_storage::install(variations);
    let real = |object: &Id| *object != 0 && !placeholders.contains(object);
    for object in objects.iter().filter(|object| real(object)) {
        if runtime::responds(*object, "awakeFromNib") {
            runtime::send(*object, "awakeFromNib", &[]);
        }
    }
    for window in windows.iter().filter(|window| real(window)) {
        if runtime::responds(*window, "makeKeyAndVisible") {
            runtime::send(*window, "makeKeyAndVisible", &[]);
        }
    }
    let top: Vec<Id> = top.into_iter().filter(|object| real(object)).collect();
    let lent = with_state(coder, |state| std::mem::take(&mut state.lent)).unwrap_or_default();
    lent.into_iter().for_each(counted::game_autorelease);
    finish_coder(coder);
    counted::autorelease(collections::array_from(&top))
}

extern "C" fn nib_with_name(_: Class, _: Sel, name: Id, bundle: Id) -> Id {
    let bundle = if bundle == 0 {
        runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[])
    } else {
        bundle
    };
    let folder = string::get(runtime::send(bundle, "bundlePath", &[]));
    let name = string::get(name);
    let key = (folder.clone(), name.clone());
    let known = READ_NIBS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(Default::default)
        .get(&key)
        .cloned();
    if let Some(archive) = known {
        return set_shared_nib_file(runtime::alloc_instance(runtime::class_named("UINib")), archive, bundle);
    }
    let Some((path, bytes)) = find_nib(&folder, &name) else {
        crate::log!("UINib: no nib named {name} in {folder}");
        return 0;
    };
    match parse_nib_payload(&bytes) {
        Ok(payload) => {
            READ_NIBS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(Default::default)
                .insert(key, payload.clone());
            set_shared_nib_file(runtime::alloc_instance(runtime::class_named("UINib")), payload, bundle)
        }
        Err(error) => {
            crate::log!("UINib: {path} can't be read: {error}");
            0
        }
    }
}

extern "C" fn nib_with_data(_: Class, _: Sel, bytes: Id, bundle: Id) -> Id {
    nib_from_bytes(&data::bytes(bytes), bundle, "nib data")
}

/// Decodes a nested `UINib` archived inside another nib (such as a table prototype cell nib).
extern "C" fn nib_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let bytes = runtime::send(coder, "decodeObjectForKey:", &[string::make("archiveData")]);
    let bundle = with_state(coder, |state| state.bundle).unwrap_or(0);
    match parse(&data::bytes(bytes)) {
        Ok(archive) => set_nib_file(this, archive, bundle),
        Err(error) => {
            crate::log!("UINib: a nib inside a nib can't be read: {error}");
            0
        }
    }
}

extern "C" fn nib_instantiate(this: Id, _: Sel, owner: Id, options: Id) -> Id {
    match nib_file(this) {
        Some(file) => instantiate(file, owner, options),
        None => 0,
    }
}

extern "C" fn bundle_load_nib(this: Id, _: Sel, name: Id, owner: Id, options: Id) -> Id {
    let nib = nib_with_name(0, 0, name, this);
    if nib == 0 {
        return 0;
    }
    nib_instantiate(nib, 0, owner, options)
}
