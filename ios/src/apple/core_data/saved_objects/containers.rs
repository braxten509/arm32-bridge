//! `NSPersistentContainer`: model, coordinator, store and a context for the screen, all in one.
//!
//! Used by `super::{coordinators, register}`. Uses `super::{coordinators, contexts, queues}`,
//! `core_data::{collections, string}`, `screens::controls` to call blocks later, `shared::{counted, described,
//! object, properties}` and `apple_objects::runtime`.
//!
//! The container that keeps in step over iCloud is an ordinary one here: there is no iCloud.
//!
//! Main parts, in order: `register`, `load` for one store, making a container, and its methods.

use super::coordinators;
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::call_block_later;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Itself, Nothing, Whole as Says};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

const CLASS: &str = "NSPersistentContainer";
/// `NSManagedObjectContextConcurrencyType`.
const OWN_QUEUE: usize = 1;
const MAIN_QUEUE: usize = 2;
/// `NSApplicationSupportDirectory`, `NSUserDomainMask`.
const SUPPORT_FOLDER: usize = 14;
const OWN_FILES: usize = 1;

const TABLE: &[Described] = &[
    Described {
        name: "NSPersistentStoreDescription",
        properties: &[
            ("type", Copied),
            ("configuration", Copied),
            ("URL", Strong),
            ("readOnly", Flag(false)),
            ("timeout", Real(240.0)),
            ("shouldAddStoreAsynchronously", Flag(false)),
            ("shouldMigrateStoreAutomatically", Flag(true)),
            ("shouldInferMappingModelAutomatically", Flag(true)),
            ("cloudKitContainerOptions", Strong),
        ],
        ..BARE
    },
    Described {
        name: CLASS,
        properties: &[
            ("name", Copied),
            ("managedObjectModel", Strong),
            ("persistentStoreCoordinator", Strong),
            ("persistentStoreDescriptions", Copied),
        ],
        ..BARE
    },
    Described {
        name: "NSPersistentCloudKitContainer",
        parent: CLASS,
        of_object: &[
            ("initializeCloudKitSchemaWithOptions:error:", Says(1)),
            ("recordForManagedObjectID:", Nothing),
            ("recordIDForManagedObjectID:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "NSPersistentCloudKitContainerOptions",
        properties: &[("containerIdentifier", Copied), ("databaseScope", Whole(2))],
        of_object: &[("initWithContainerIdentifier:", Itself)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(TABLE);
    let description = runtime::class_named("NSPersistentStoreDescription");
    class_methods(
        description,
        &[("persistentStoreDescriptionWithURL:", description_with as usize)],
    );
    methods(
        description,
        &[
            ("initWithURL:", init_description as usize),
            ("type", type_of as usize),
            ("options", options as usize),
            ("setOption:forKey:", set_option as usize),
            ("sqlitePragmas", pragmas as usize),
            ("setValue:forPragmaNamed:", set_pragma as usize),
        ],
    );
    let class = runtime::class_named(CLASS);
    class_methods(
        class,
        &[
            ("persistentContainerWithName:", with_name as usize),
            (
                "persistentContainerWithName:managedObjectModel:",
                with_name_and_model as usize,
            ),
            ("defaultDirectoryURL", folder as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithName:", init_with_name as usize),
            ("initWithName:managedObjectModel:", init as usize),
            ("viewContext", view_context as usize),
            ("newBackgroundContext", background_context as usize),
            ("performBackgroundTask:", background_task as usize),
            ("loadPersistentStoresWithCompletionHandler:", load_all as usize),
        ],
    );
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

fn new(class: Class) -> Id {
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

fn stored(this: Id, name: &'static str) -> Id {
    property_get(this, name).unwrap_or(0) as Id
}

// ----- What a store is to be like -----

extern "C" fn description_with(class: Class, _: Sel, url: Id) -> Id {
    let made = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithURL:", &[url]))
}

extern "C" fn init_description(this: Id, _: Sel, url: Id) -> Id {
    runtime::send(this, "setURL:", &[url]);
    this
}

extern "C" fn type_of(this: Id, _: Sel) -> Id {
    match stored(this, "type") {
        0 => text("SQLite"),
        given => given,
    }
}

/// A dictionary of the object, made when first asked for.
fn dictionary_in(this: Id, name: &'static str) -> Id {
    if let known @ 1.. = stored(this, name) {
        return known;
    }
    let made = new(runtime::class_named("NSMutableDictionary"));
    property_set_object(this, name, made);
    counted::release(made);
    made
}

extern "C" fn options(this: Id, _: Sel) -> Id {
    let all = runtime::send(dictionary_in(this, "storeOptions"), "mutableCopy", &[]);
    for (setting, name) in [
        ("isReadOnly", "NSReadOnlyPersistentStoreOption"),
        (
            "shouldMigrateStoreAutomatically",
            "NSMigratePersistentStoresAutomaticallyOption",
        ),
        (
            "shouldInferMappingModelAutomatically",
            "NSInferMappingModelAutomaticallyOption",
        ),
    ] {
        let value = runtime::send(this, setting, &[]) & 0xFF != 0;
        runtime::send(all, "setObject:forKey:", &[collections::number_bool(value), text(name)]);
    }
    let pragmas = stored(this, "storePragmas");
    if pragmas != 0 {
        runtime::send(all, "setObject:forKey:", &[pragmas, text("NSSQLitePragmasOption")]);
    }
    counted::autorelease(all)
}

extern "C" fn set_option(this: Id, _: Sel, value: Id, key: Id) {
    runtime::send(dictionary_in(this, "storeOptions"), "setValue:forKey:", &[value, key]);
}

extern "C" fn pragmas(this: Id, _: Sel) -> Id {
    dictionary_in(this, "storePragmas")
}

extern "C" fn set_pragma(this: Id, _: Sel, value: Id, name: Id) {
    runtime::send(dictionary_in(this, "storePragmas"), "setValue:forKey:", &[value, name]);
}

/// Calls a block with a store's description and what went wrong.
fn answer(block: usize, description: Id, problem: Id) {
    let header = block as *const mach::BlockHeader;
    // SAFETY: the game gave a block that takes these two.
    let run: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
    run(block, description, problem);
}

/// Opens the store a description is about, then calls the block.
pub(super) fn load(coordinator: Id, description: Id, block: usize) {
    let kind = string::get(runtime::send(description, "type", &[]));
    let configuration = runtime::send(description, "configuration", &[]);
    let url = runtime::send(description, "URL", &[]);
    let options = runtime::send(description, "options", &[]);
    let problem = coordinators::add(coordinator, &kind, configuration, url, options)
        .err()
        .unwrap_or(0);
    if block == 0 {
        return;
    }
    if runtime::send(description, "shouldAddStoreAsynchronously", &[]) & 0xFF != 0 {
        call_block_later(block, [description, problem, 0]);
    } else {
        answer(block, description, problem);
    }
}

// ----- Containers -----

extern "C" fn with_name(class: Class, _: Sel, name: Id) -> Id {
    let made = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithName:", &[name]))
}

extern "C" fn with_name_and_model(class: Class, _: Sel, name: Id, model: Id) -> Id {
    let made = runtime::send(class, "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithName:managedObjectModel:", &[name, model]))
}

/// Where stores go unless told otherwise; the folder is made, too.
extern "C" fn folder(_: Class, _: Sel) -> Id {
    let manager = runtime::send(runtime::class_named("NSFileManager"), "defaultManager", &[]);
    runtime::send(
        manager,
        "URLForDirectory:inDomain:appropriateForURL:create:error:",
        &[SUPPORT_FOLDER, OWN_FILES, 0, 1, 0],
    )
}

extern "C" fn init_with_name(this: Id, _: Sel, name: Id) -> Id {
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let mut url = 0;
    for ending in ["momd", "mom"] {
        if url == 0 {
            url = runtime::send(bundle, "URLForResource:withExtension:", &[name, text(ending)]);
        }
    }
    let class = runtime::class_named("NSManagedObjectModel");
    let model = if url == 0 {
        crate::log!("Core Data: the game has no model named {}", string::describe(name));
        match runtime::send(class, "mergedModelFromBundles:", &[0]) {
            0 => counted::autorelease(new(class)),
            merged => merged,
        }
    } else {
        let made = runtime::send(class, "alloc", &[]);
        counted::autorelease(runtime::send(made, "initWithContentsOfURL:", &[url]))
    };
    runtime::send(this, "initWithName:managedObjectModel:", &[name, model])
}

extern "C" fn init(this: Id, _: Sel, name: Id, model: Id) -> Id {
    runtime::send(this, "setName:", &[name]);
    runtime::send(this, "setManagedObjectModel:", &[model]);
    let coordinator = runtime::send(runtime::class_named("NSPersistentStoreCoordinator"), "alloc", &[]);
    let coordinator = runtime::send(coordinator, "initWithManagedObjectModel:", &[model]);
    runtime::send(this, "setPersistentStoreCoordinator:", &[coordinator]);
    counted::release(coordinator);
    let context = runtime::send(runtime::class_named("NSManagedObjectContext"), "alloc", &[]);
    let context = runtime::send(context, "initWithConcurrencyType:", &[MAIN_QUEUE]);
    runtime::send(context, "setPersistentStoreCoordinator:", &[coordinator]);
    property_set_object(this, "containerContext", context);
    counted::release(context);
    let class = runtime::lock().class_of(this);
    let folder = runtime::send(class, "defaultDirectoryURL", &[]);
    let file = text(&format!("{}.sqlite", string::get(name)));
    let url = runtime::send(folder, "URLByAppendingPathComponent:", &[file]);
    let description = runtime::send(
        runtime::class_named("NSPersistentStoreDescription"),
        "persistentStoreDescriptionWithURL:",
        &[url],
    );
    let list = counted::autorelease(collections::array_from(&[description]));
    runtime::send(this, "setPersistentStoreDescriptions:", &[list]);
    this
}

extern "C" fn view_context(this: Id, _: Sel) -> Id {
    stored(this, "containerContext")
}

extern "C" fn background_context(this: Id, _: Sel) -> Id {
    let context = runtime::send(runtime::class_named("NSManagedObjectContext"), "alloc", &[]);
    let context = runtime::send(context, "initWithConcurrencyType:", &[OWN_QUEUE]);
    let coordinator = runtime::send(this, "persistentStoreCoordinator", &[]);
    runtime::send(context, "setPersistentStoreCoordinator:", &[coordinator]);
    context
}

extern "C" fn background_task(this: Id, selector: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let context = background_context(this, selector);
    let copy = mach::block_copy(block as *mut mach::BlockHeader) as usize;
    super::queues::later(
        context,
        Box::new(move || {
            let mark = counted::pool_mark();
            let header = copy as *const mach::BlockHeader;
            // SAFETY: the game gave a block that takes a context.
            let run: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
            run(copy, context);
            super::telling::tell(context);
            super::contexts::shed(context);
            counted::pool_drain(mark);
            mach::block_release(copy as *mut mach::BlockHeader);
        }),
    );
}

extern "C" fn load_all(this: Id, _: Sel, block: usize) {
    let coordinator = runtime::send(this, "persistentStoreCoordinator", &[]);
    let list = runtime::send(this, "persistentStoreDescriptions", &[]);
    for description in collections::array_items(list) {
        load(coordinator, description, block);
    }
}
