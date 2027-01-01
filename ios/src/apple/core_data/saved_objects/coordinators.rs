//! `NSPersistentStoreCoordinator` and `NSPersistentStore`: which stores are open and with what model.
//!
//! Used by `super::{containers, register}`. Uses `super::{errors, fetching, models, names, sqlite_file, database,
//! state, stores, whole_file}`, `core_data::{collections, foundation, plist, string}`, `shared::{counted, described,
//! object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `add` (opening a store), the coordinator's methods, its class methods, and
//! the store's.

use super::database::folder_beside;
use super::errors::{self, complain, failure, give};
use super::sqlite_file::Database;
use super::state::{state, StoreKind};
use super::stores::{self, Wish};
use super::{custom_store_work, custom_stores, database, models, names, queues, sharing, store_migration, whole_file};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASS: &str = "NSPersistentStoreCoordinator";
const STORES_CHANGED: &str = "NSPersistentStoreCoordinatorStoresDidChangeNotification";
/// Files beside a database that belong to it.
const BESIDE: [&str; 3] = ["", "-wal", "-shm"];
/// The configuration every entity is in.
const EVERYTHING: &str = "PF_DEFAULT_CONFIGURATION_NAME";

const TABLE: &[Described] = &[
    Described {
        name: CLASS,
        properties: &[("name", Copied)],
        ..BARE
    },
    Described {
        name: "NSPersistentStore",
        properties: &[
            ("URL", Strong),
            ("options", Copied),
            ("configurationName", Copied),
            ("persistentStoreCoordinator", Weak),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(TABLE);
    let class = runtime::class_named(CLASS);
    class_methods(
        class,
        &[
            ("metadataForPersistentStoreOfType:URL:error:", metadata_at as usize),
            (
                "metadataForPersistentStoreOfType:URL:options:error:",
                metadata_at_with as usize,
            ),
            ("metadataForPersistentStoreWithURL:error:", metadata_at_place as usize),
        ],
    );
    super::store_registry::register();
    methods(
        class,
        &[
            ("initWithManagedObjectModel:", init as usize),
            ("managedObjectModel", model as usize),
            ("persistentStores", persistent_stores as usize),
            (
                "addPersistentStoreWithType:configuration:URL:options:error:",
                add_store as usize,
            ),
            (
                "addPersistentStoreWithDescription:completionHandler:",
                add_described as usize,
            ),
            ("removePersistentStore:error:", remove_store as usize),
            (
                "migratePersistentStore:toURL:options:withType:error:",
                move_store as usize,
            ),
            (
                "destroyPersistentStoreAtURL:withType:options:error:",
                destroy_store as usize,
            ),
            (
                "replacePersistentStoreAtURL:destinationOptions:withPersistentStoreFromURL:sourceOptions:storeType:error:",
                replace_store as usize,
            ),
            ("persistentStoreForURL:", store_for_url as usize),
            ("URLForPersistentStore:", url_of_store as usize),
            ("setURL:forPersistentStore:", set_url_of_store as usize),
            ("metadataForPersistentStore:", metadata_of as usize),
            ("setMetadata:forPersistentStore:", set_metadata_of as usize),
            ("managedObjectIDForURIRepresentation:", name_for_address as usize),
            ("performBlock:", perform as usize),
            ("performBlockAndWait:", perform_and_wait as usize),
            ("lock", nothing as usize),
            ("unlock", nothing as usize),
            ("tryLock", always as usize),
            ("currentPersistentHistoryTokenFromStores:", current_history_token as usize),
        ],
    );
    methods(
        runtime::class_named("NSPersistentStore"),
        &[
            ("type", store_type as usize),
            ("identifier", store_uuid as usize),
            ("metadata", store_metadata as usize),
            ("setMetadata:", set_store_metadata as usize),
            ("isReadOnly", store_is_read_only as usize),
        ],
    );
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

pub(super) fn path_of(url: Id) -> String {
    match url {
        0 => String::new(),
        url => match runtime::send(url, "path", &[]) {
            0 => String::new(),
            path => string::get(path),
        },
    }
}

/// What the options say under a name.
fn option(options: Id, name: &str) -> Id {
    if options == 0 {
        0
    } else {
        collections::dictionary_get(options, text(name))
    }
}

pub(super) fn is_on(options: Id, name: &str) -> bool {
    let value = option(options, name);
    value != 0 && collections::is_number(value) && collections::number_as_i64(value) != 0
}

pub(super) fn kind_of(type_name: &str) -> Option<StoreKind> {
    match type_name {
        "SQLite" => Some(StoreKind::Database),
        "Binary" | "XML" => Some(StoreKind::Whole),
        "InMemory" => Some(StoreKind::Memory),
        _ => None,
    }
}

/// The settings a database starts with: those of Apple's, then the game's.
pub(super) fn settings(options: Id) -> Vec<(String, String)> {
    let mut list = vec![
        ("journal_mode".to_string(), "WAL".to_string()),
        ("synchronous".to_string(), "NORMAL".to_string()),
    ];
    let given = option(options, "NSSQLitePragmasOption");
    if given != 0 && collections::is_dictionary(given) {
        for (name, value) in collections::dictionary_pairs(given) {
            let name = string::get(name);
            list.retain(|(known, _)| *known != name);
            list.push((name, string::describe(value)));
        }
    }
    list
}

/// Opens a store for a coordinator; what went wrong is the error.
pub(super) fn add(this: Id, type_name: &str, configuration: Id, url: Id, options: Id) -> Result<Id, Id> {
    let model = state().coordinators.get(&this).map_or(0, |known| known.model);
    let shapes = models::shapes_of(model);
    let path = path_of(url);
    let part = (configuration != 0 && string::get(configuration) != EVERYTHING).then(|| {
        let entities = runtime::send(model, "entitiesForConfiguration:", &[configuration]);
        let entities = if entities == 0 {
            Vec::new()
        } else {
            collections::array_items(entities)
        };
        let places = shapes.shapes.iter().enumerate();
        places
            .filter(|(_, shape)| entities.contains(&shape.entity))
            .map(|(place, _)| place)
            .collect()
    });
    if let Some(store_class) = custom_store_work::custom_class_for(type_name) {
        let store = custom_store_work::open_custom_store(
            this,
            store_class,
            type_name,
            configuration,
            url,
            options,
            path,
            is_on(options, "NSReadOnlyPersistentStoreOption"),
            part,
            shapes,
        )?;
        announce(this, "added", store);
        return Ok(store);
    }
    let Some(kind) = kind_of(type_name) else {
        return Err(failure(
            errors::UNKNOWN_STORE_TYPE,
            &format!("There is no store of the type “{type_name}”."),
            &[],
        ));
    };
    if path.is_empty() && kind != StoreKind::Memory {
        return Err(failure(errors::NO_SUCH_FILE, "The store has no address.", &[]));
    }
    store_migration::migrate_before_open(model, type_name, configuration, url, options, &path)?;
    let store = runtime::send(runtime::class_named("NSPersistentStore"), "alloc", &[]);
    let store = runtime::send(store, "init", &[]);
    let uuid = string::get(runtime::send(
        runtime::send(runtime::class_named("NSUUID"), "UUID", &[]),
        "UUIDString",
        &[],
    ));
    let may_renew = is_on(options, "NSMigratePersistentStoresAutomaticallyOption")
        && is_on(options, "NSInferMappingModelAutomaticallyOption");
    let checksum = string::get(runtime::send(model, "versionChecksum", &[]));
    stores::open(
        store,
        Wish {
            kind,
            type_name: type_name.to_string(),
            path,
            read_only: is_on(options, "NSReadOnlyPersistentStoreOption"),
            may_renew,
            settings: settings(options),
            only: part,
            model: shapes,
            hashes: models::hashes(model),
            checksum,
            uuid,
            history_tracking: is_on(options, "NSPersistentHistoryTrackingKey"),
            remote_notifications: is_on(options, "NSPersistentStoreRemoteChangeNotificationOptionKey"),
        },
    )?;
    attach_store(this, store, configuration, url, options);
    Ok(store)
}

pub(super) fn attach_store(this: Id, store: Id, configuration: Id, url: Id, options: Id) {
    runtime::send(store, "setURL:", &[url]);
    runtime::send(store, "setOptions:", &[options]);
    runtime::send(store, "setConfigurationName:", &[configuration]);
    runtime::send(store, "setPersistentStoreCoordinator:", &[this]);
    if let Some(known) = state().coordinators.get_mut(&this) {
        known.stores.push(store);
    }
    runtime::send(store, "didAddToPersistentStoreCoordinator:", &[this]);
    announce(this, "added", store);
}

fn announce(this: Id, what: &str, store: Id) {
    let list = counted::autorelease(collections::array_from(&[store]));
    let info = counted::autorelease(collections::dictionary_from(&[(text(what), list)]));
    foundation::post(STORES_CHANGED, this, info);
}

// ----- The coordinator -----

extern "C" fn nothing(_: Id, _: Sel) {}

extern "C" fn always(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn current_history_token(this: Id, _: Sel, stores: Id) -> Id {
    super::history::current_token_for_stores(this, stores)
}

extern "C" fn init(this: Id, _: Sel, model: Id) -> Id {
    if model == 0 {
        complain(
            "NSInvalidArgumentException",
            "Cannot create an NSPersistentStoreCoordinator with a nil model".into(),
        );
        return 0;
    }
    property_set_object(this, "coordinatorModel", model);
    models::shapes_of(model);
    state().coordinators.entry(this).or_default().model = model;
    this
}

extern "C" fn model(this: Id, _: Sel) -> Id {
    property_get(this, "coordinatorModel").unwrap_or(0) as Id
}

fn stores_of(this: Id) -> Vec<Id> {
    state()
        .coordinators
        .get(&this)
        .map_or_else(Vec::new, |known| known.stores.clone())
}

extern "C" fn persistent_stores(this: Id, _: Sel) -> Id {
    counted::autorelease(collections::array_from(&stores_of(this)))
}

extern "C" fn add_store(
    this: Id,
    _: Sel,
    type_name: Id,
    configuration: Id,
    url: Id,
    options: Id,
    error: *mut Id,
) -> Id {
    let type_name = if type_name == 0 {
        String::new()
    } else {
        string::get(type_name)
    };
    match add(this, &type_name, configuration, url, options) {
        Ok(store) => store,
        Err(problem) => {
            give(error, problem);
            0
        }
    }
}

extern "C" fn add_described(this: Id, _: Sel, description: Id, block: usize) {
    let _ = super::containers::load(this, description, block);
}

pub(super) extern "C" fn remove_store(this: Id, _: Sel, store: Id, _error: *mut Id) -> bool {
    if custom_store_work::remove_custom_store(this, store) {
        announce(this, "removed", store);
        counted::autorelease(store);
        return true;
    }
    if state().stores.contains_key(&store) {
        runtime::send(store, "willRemoveFromPersistentStoreCoordinator:", &[this]);
    }
    let known = {
        let mut state = state();
        if let Some(known) = state.coordinators.get_mut(&this) {
            known.stores.retain(|&other| other != store);
        }
        state.stores.remove(&store)
    };
    let was_there = known.is_some();
    drop(known);
    if was_there {
        announce(this, "removed", store);
        counted::autorelease(store);
    }
    was_there
}

/// Copies everything a store holds into a new one elsewhere, which takes its place.
extern "C" fn move_store(this: Id, _: Sel, store: Id, url: Id, options: Id, type_name: Id, error: *mut Id) -> Id {
    match store_migration::migrate_persistent_store(this, store, url, options, type_name) {
        Ok(new_store) => new_store,
        Err(problem) => {
            give(error, problem);
            0
        }
    }
}

/// Removes a folder with all that is in it; that it isn't there is fine.
fn remove_folder(path: &str) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(problem) if problem.kind() != std::io::ErrorKind::NotFound => Err(problem),
        _ => Ok(()),
    }
}

/// Removes a store's files, as the game asks.
extern "C" fn destroy_store(_: Id, _: Sel, url: Id, _type: Id, _options: Id, error: *mut Id) -> bool {
    let path = path_of(url);
    super::store_files::with_store_lock(&path, || {
        if let Err(problem) = super::store_journal::recover_interrupted_replace_locked(&path) {
            give(error, problem);
            return false;
        }
        for ending in BESIDE {
            match std::fs::remove_file(format!("{path}{ending}")) {
                Err(problem) if problem.kind() != std::io::ErrorKind::NotFound => {
                    let sentence = format!("The store could not be removed: {problem}");
                    give(error, failure(errors::CANNOT_SAVE, &sentence, &[]));
                    return false;
                }
                _ => {}
            }
        }
        if let Err(problem) = remove_folder(&folder_beside(&path)) {
            crate::log!("Core Data: the data beside {path} could not be removed: {problem}");
        }
        true
    })
}

#[allow(clippy::too_many_arguments, reason = "the message has this many parts")]
extern "C" fn replace_store(
    _: Id,
    _: Sel,
    to: Id,
    _to_options: Id,
    from: Id,
    _from_options: Id,
    _type: Id,
    error: *mut Id,
) -> bool {
    let (to, from) = (path_of(to), path_of(from));
    if to == from {
        return true;
    }
    match super::store_files::atomic_replace_store(&from, &to) {
        Ok(()) => true,
        Err(problem) => {
            give(error, problem);
            false
        }
    }
}

extern "C" fn store_for_url(this: Id, _: Sel, url: Id) -> Id {
    let path = path_of(url);
    let stores = stores_of(this);
    let state = state();
    let found = stores.into_iter().find(|store| {
        state.stores.get(store).is_some_and(|known| known.path == path)
            || state.custom_stores.get(store).is_some_and(|known| known.path == path)
    });
    found.unwrap_or(0)
}

extern "C" fn url_of_store(_: Id, _: Sel, store: Id) -> Id {
    runtime::send(store, "URL", &[])
}

extern "C" fn set_url_of_store(this: Id, _: Sel, store: Id, url: Id) -> bool {
    if store == 0 || url == 0 {
        return false;
    }
    let (attached, is_builtin, is_custom) = {
        let table = state();
        let attached = table
            .coordinators
            .get(&this)
            .is_some_and(|known| known.stores.contains(&store));
        (
            attached,
            table.stores.contains_key(&store),
            table.custom_stores.contains_key(&store),
        )
    };
    if !attached {
        return false;
    }
    let path = path_of(url);
    if is_builtin {
        if !super::store_files::switch_store_url(store, &path) {
            return false;
        }
        runtime::send(store, "setURL:", &[url]);
        return true;
    }
    if is_custom {
        if let Some(custom) = state().custom_stores.get_mut(&store) {
            custom.path = path;
        }
        runtime::send(store, "setURL:", &[url]);
        return true;
    }
    false
}

extern "C" fn metadata_of(_: Id, selector: Sel, store: Id) -> Id {
    store_metadata(store, selector)
}

extern "C" fn set_metadata_of(_: Id, selector: Sel, metadata: Id, store: Id) {
    set_store_metadata(store, selector, metadata);
}

extern "C" fn name_for_address(this: Id, _: Sel, url: Id) -> Id {
    let address = match runtime::send(url, "absoluteString", &[]) {
        0 => return 0,
        address => string::get(address),
    };
    stores_of(this).into_iter().for_each(sharing::catch_up);
    names::key_at(this, &address).map_or(0, names::name_of)
}

extern "C" fn perform(_: Id, _: Sel, block: usize) {
    if block != 0 {
        crate::apple::core_data::run_loop::later::call_block_later(block, [0; 3]);
    }
}

extern "C" fn perform_and_wait(_: Id, _: Sel, block: usize) {
    if block != 0 {
        queues::run_block(block);
    }
}

// ----- Asking about a file -----

fn metadata_in(path: &str, type_name: &str) -> Result<Id, Id> {
    super::store_files::with_store_lock(path, || {
        super::store_journal::recover_interrupted_replace_locked(path)?;
        if !std::path::Path::new(path).exists() {
            return Err(failure(
                errors::NO_SUCH_FILE,
                "The file couldn’t be opened because there is no such file.",
                &[("NSFilePath", text(path))],
            ));
        }
        let unreadable = || failure(errors::FILE_CANNOT_BE_READ, "The file isn’t a Core Data store.", &[]);
        let loaded = if kind_of(type_name) == Some(StoreKind::Whole) {
            let nothing = super::shapes::Model::of(&[]);
            let bytes = std::fs::read(path).map_err(|_| unreadable())?;
            whole_file::read(&bytes, &nothing).ok_or_else(unreadable)?
        } else {
            // Where nothing can be written beside it, it has to be opened as one that never changes.
            let tables = |database: &Database| database.columns("Z_METADATA");
            let opened = Database::open(path, false).and_then(|database| tables(&database).map(|_| database));
            let database = opened
                .or_else(|_| Database::open(path, true))
                .map_err(|trouble| errors::database_failure(&trouble, path))?;
            database::metadata(&database).map_err(|_| unreadable())?
        };
        let mut entries = loaded.metadata;
        entries.retain(|(name, _)| name != "NSStoreType" && name != "NSStoreUUID");
        entries.push(("NSStoreType".into(), Value::String(type_name.into())));
        entries.push(("NSStoreUUID".into(), Value::String(loaded.uuid)));
        Ok(counted::autorelease(plist::to_immutable_object(&Value::Dict(entries))))
    })
}

extern "C" fn metadata_at(_: Class, _: Sel, type_name: Id, url: Id, error: *mut Id) -> Id {
    let type_name = if type_name == 0 {
        "SQLite".into()
    } else {
        string::get(type_name)
    };
    if let Some(store_class) = custom_store_work::custom_class_for(&type_name) {
        return runtime::send(
            store_class,
            "metadataForPersistentStoreWithURL:error:",
            &[url, error as usize],
        );
    }
    match metadata_in(&path_of(url), &type_name) {
        Ok(metadata) => metadata,
        Err(problem) => {
            give(error, problem);
            0
        }
    }
}

extern "C" fn metadata_at_with(
    class: Class,
    selector: Sel,
    type_name: Id,
    url: Id,
    _options: Id,
    error: *mut Id,
) -> Id {
    metadata_at(class, selector, type_name, url, error)
}

extern "C" fn metadata_at_place(class: Class, selector: Sel, url: Id, error: *mut Id) -> Id {
    metadata_at(class, selector, 0, url, error)
}

// ----- A store -----

extern "C" fn store_type(this: Id, _: Sel) -> Id {
    let name = {
        let table = state();
        table
            .stores
            .get(&this)
            .map(|store| store.type_name.clone())
            .or_else(|| table.custom_stores.get(&this).map(|store| store.type_name.clone()))
    };
    if let Some(name) = name {
        return text(&name);
    }
    property_get(this, "storeType").unwrap_or(0) as Id
}

extern "C" fn store_uuid(this: Id, _: Sel) -> Id {
    if let Some(stored) = property_get(this, "storeIdentifier").filter(|&stored| stored != 0) {
        return stored as Id;
    }
    let uuid = {
        let table = state();
        table
            .stores
            .get(&this)
            .map(|store| store.uuid.clone())
            .or_else(|| table.custom_stores.get(&this).map(|store| store.uuid.clone()))
    };
    uuid.map_or(0, |uuid| text(&uuid))
}

extern "C" fn store_metadata(this: Id, _: Sel) -> Id {
    let entries = state().stores.get(&this).map(|store| store.metadata.clone());
    match entries {
        Some(entries) => counted::autorelease(plist::to_immutable_object(&Value::Dict(entries))),
        None => custom_stores::custom_metadata(this),
    }
}

extern "C" fn set_store_metadata(this: Id, _: Sel, metadata: Id) {
    if state().stores.contains_key(&this) {
        if let Some(Value::Dict(entries)) = plist::from_object(metadata) {
            stores::note_metadata(this, entries);
        }
    } else {
        custom_stores::set_custom_metadata(this, metadata);
    }
}

extern "C" fn store_is_read_only(this: Id, _: Sel) -> bool {
    let table = state();
    if let Some(store) = table.stores.get(&this) {
        return store.read_only;
    }
    if let Some(custom) = table.custom_stores.get(&this) {
        return custom.read_only;
    }
    drop(table);
    property_get(this, "storeReadOnly").unwrap_or(0) != 0
}
