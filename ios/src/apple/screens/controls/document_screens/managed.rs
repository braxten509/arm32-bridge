//! `UIManagedDocument`: a document that is a folder holding a Core Data store.
//!
//! Used by `super`. Uses `super::{path_of, url_of}`, `controls::helpers`, `core_data`, `services::extras`,
//! `shared::{counted, object, properties}` and `apple_objects::runtime`.
//!
//! Opening adds the store to the context's coordinator, saving saves the context; the app may keep files of
//! its own beside the store.
//!
//! Main parts, in order: `register`, the Core Data objects, and reading and writing.

use std::path::Path;

use super::{path_of, url_of};
use crate::apple::core_data::{data, string};
use crate::apple::screens::controls::helpers::get_id;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CONTENT_FOLDER: &str = "StoreContent";
const STORE_NAME: &str = "persistentStore";
/// `NSMainQueueConcurrencyType`.
const MAIN_QUEUE: usize = 2;

pub(super) fn register() {
    let document = define_class("UIManagedDocument", "UIDocument", 8);
    class_methods(document, &[("persistentStoreName", store_name as usize)]);
    methods(
        document,
        &[
            ("managedObjectContext", context as usize),
            ("managedObjectModel", model as usize),
            ("persistentStoreOptions", options as usize),
            ("setPersistentStoreOptions:", set_options as usize),
            ("modelConfiguration", configuration as usize),
            ("setModelConfiguration:", set_configuration as usize),
            ("persistentStoreTypeForFileType:", store_type as usize),
            (
                "configurePersistentStoreCoordinatorForURL:ofType:modelConfiguration:storeOptions:error:",
                configure as usize,
            ),
            ("additionalContentPathComponent", additional_component as usize),
            ("additionalContentForURL:error:", additional_content as usize),
            (
                "writeAdditionalContent:toURL:originalContentsURL:error:",
                write_additional as usize,
            ),
            ("readAdditionalContentFromURL:error:", read_additional as usize),
            ("contentsForType:error:", contents as usize),
            ("readFromURL:error:", read as usize),
            (
                "writeContents:toURL:forSaveOperation:originalContentsURL:error:",
                write as usize,
            ),
            (
                "writeContents:andAttributes:safelyToURL:forSaveOperation:error:",
                write_safely as usize,
            ),
        ],
    );
}

extern "C" fn store_name(_: Class, _: Sel) -> Id {
    string::hand_out(STORE_NAME)
}

// ----- The Core Data objects -----

extern "C" fn model(this: Id, _: Sel) -> Id {
    let known = get_id(this, "managedObjectModel");
    if known != 0 {
        return known;
    }
    let class = runtime::class_named("NSManagedObjectModel");
    let made = runtime::send(class, "mergedModelFromBundles:", &[0]);
    property_set_object(this, "managedObjectModel", made);
    made
}

extern "C" fn context(this: Id, selector: Sel) -> Id {
    let known = get_id(this, "managedObjectContext");
    if known != 0 {
        return known;
    }
    let made = runtime::send(runtime::class_named("NSPersistentStoreCoordinator"), "alloc", &[]);
    let coordinator = runtime::send(made, "initWithManagedObjectModel:", &[model(this, selector)]);
    let made = runtime::send(runtime::class_named("NSManagedObjectContext"), "alloc", &[]);
    let context = runtime::send(made, "initWithConcurrencyType:", &[MAIN_QUEUE]);
    runtime::send(context, "setPersistentStoreCoordinator:", &[coordinator]);
    counted::release(coordinator);
    property_set_object(this, "managedObjectContext", context);
    counted::release(context);
    context
}

extern "C" fn options(this: Id, _: Sel) -> Id {
    get_id(this, "persistentStoreOptions")
}

fn copy_of(value: Id) -> Id {
    match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    }
}

extern "C" fn set_options(this: Id, _: Sel, value: Id) {
    let own = copy_of(value);
    property_set_object(this, "persistentStoreOptions", own);
    counted::release(own);
}

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    get_id(this, "modelConfiguration")
}

extern "C" fn set_configuration(this: Id, _: Sel, value: Id) {
    let own = copy_of(value);
    property_set_object(this, "modelConfiguration", own);
    counted::release(own);
}

extern "C" fn store_type(_this: Id, _: Sel, _file_type: Id) -> Id {
    string::hand_out("SQLite")
}

/// Adds the store at `url` to the context's coordinator; an app may override this to add it its own way.
extern "C" fn configure(
    this: Id,
    selector: Sel,
    url: Id,
    _file_type: Id,
    model_configuration: Id,
    store_options: Id,
    error: *mut Id,
) -> bool {
    let coordinator = runtime::send(context(this, selector), "persistentStoreCoordinator", &[]);
    let kind = runtime::send(
        this,
        "persistentStoreTypeForFileType:",
        &[runtime::send(this, "fileType", &[])],
    );
    let added = runtime::send(
        coordinator,
        "addPersistentStoreWithType:configuration:URL:options:error:",
        &[kind, model_configuration, url, store_options, error as usize],
    );
    added != 0
}

/// Opens, switches, or migrates the document's persistent store so it backs `folder`.
fn open_store(this: Id, folder: &str, error: *mut Id, migrate_existing: bool) -> bool {
    let current_folder = get_id(this, "storeFolder");
    let coordinator = runtime::send(context(this, 0), "persistentStoreCoordinator", &[]);
    let stores = crate::apple::core_data::collections::array_items(runtime::send(coordinator, "persistentStores", &[]));
    if current_folder != 0 && string::get(current_folder) == folder && !stores.is_empty() {
        return true;
    }
    let store_path = format!("{folder}/{CONTENT_FOLDER}/{STORE_NAME}");
    let store_url = url_of(&store_path);
    if let Some(&existing) = stores.first() {
        if migrate_existing {
            let kind = runtime::send(
                this,
                "persistentStoreTypeForFileType:",
                &[runtime::send(this, "fileType", &[])],
            );
            let options = runtime::send(this, "persistentStoreOptions", &[]);
            let migrated = runtime::send(
                coordinator,
                "migratePersistentStore:toURL:options:withType:error:",
                &[existing, store_url, options, kind, error as usize],
            );
            if migrated == 0 {
                return false;
            }
            let kept = string::make(folder);
            property_set_object(this, "storeFolder", kept);
            counted::release(kept);
            return true;
        }
        for old in stores {
            if runtime::send(coordinator, "removePersistentStore:error:", &[old, error as usize]) & 0xFF == 0 {
                return false;
            }
        }
        property_set_object(this, "storeFolder", 0);
    }
    let message = "configurePersistentStoreCoordinatorForURL:ofType:modelConfiguration:storeOptions:error:";
    let arguments = [
        store_url,
        runtime::send(this, "fileType", &[]),
        runtime::send(this, "modelConfiguration", &[]),
        runtime::send(this, "persistentStoreOptions", &[]),
        error as usize,
    ];
    let added = runtime::send(this, message, &arguments) & 0xFF != 0;
    if added {
        let kept = string::make(folder);
        property_set_object(this, "storeFolder", kept);
        counted::release(kept);
    }
    added
}

// ----- Reading and writing -----

fn fail(error: *mut Id, text: &str) -> bool {
    if !error.is_null() {
        let made = counted::autorelease(extras::error("NSCocoaErrorDomain", 256, text));
        // SAFETY: the caller's place for the error.
        unsafe { *error = made };
    }
    false
}

extern "C" fn additional_component(_this: Id, _: Sel) -> Id {
    string::hand_out("AdditionalContent")
}

extern "C" fn additional_content(_this: Id, _: Sel, _url: Id, _error: *mut Id) -> Id {
    0
}

extern "C" fn write_additional(_this: Id, _: Sel, _content: Id, _url: Id, _original: Id, _error: *mut Id) -> bool {
    true
}

extern "C" fn read_additional(_this: Id, _: Sel, _url: Id, _error: *mut Id) -> bool {
    true
}

/// The store writes itself; the document only needs something to hand on.
extern "C" fn contents(_this: Id, _: Sel, _file_type: Id, _error: *mut Id) -> Id {
    counted::autorelease(data::make(&[]))
}

extern "C" fn read(this: Id, _: Sel, url: Id, error: *mut Id) -> bool {
    let folder = path_of(url);
    if !Path::new(&folder).is_dir() {
        return fail(error, "no document at this address");
    }
    if !open_store(this, &folder, error, false) {
        return false;
    }
    let component = runtime::send(this, "additionalContentPathComponent", &[]);
    let extra = format!("{folder}/{}", string::get(component));
    if Path::new(&extra).exists() {
        let message = "readAdditionalContentFromURL:error:";
        return runtime::send(this, message, &[url_of(&extra), error as usize]) & 0xFF != 0;
    }
    true
}

extern "C" fn write(this: Id, _: Sel, _contents: Id, url: Id, _operation: isize, original: Id, error: *mut Id) -> bool {
    let folder = path_of(url);
    if folder.is_empty() || std::fs::create_dir_all(format!("{folder}/{CONTENT_FOLDER}")).is_err() {
        return fail(error, "the document's folder could not be made");
    }
    if !open_store(this, &folder, error, true) {
        return false;
    }
    let context = runtime::send(this, "managedObjectContext", &[]);
    if runtime::send(context, "save:", &[error as usize]) & 0xFF == 0 {
        return false;
    }
    let extra = runtime::send(this, "additionalContentForURL:error:", &[url, error as usize]);
    if extra == 0 {
        return true;
    }
    let component = runtime::send(this, "additionalContentPathComponent", &[]);
    let place = url_of(&format!("{folder}/{}", string::get(component)));
    let message = "writeAdditionalContent:toURL:originalContentsURL:error:";
    runtime::send(this, message, &[extra, place, original, error as usize]) & 0xFF != 0
}

extern "C" fn write_safely(
    this: Id,
    selector: Sel,
    contents: Id,
    _attributes: Id,
    url: Id,
    operation: isize,
    error: *mut Id,
) -> bool {
    write(this, selector, contents, url, operation, get_id(this, "fileURL"), error)
}
