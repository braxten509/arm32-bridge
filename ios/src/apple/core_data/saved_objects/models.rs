//! `NSManagedObjectModel`: the entities of a game, read from its files or built by it.
//!
//! Used by `super::register`, `super::{contexts, coordinators}` and through messages. Uses
//! `super::{errors, model_files, shapes}`, `core_data::{collections, crypto, data, plist, string}`,
//! `shared::{counted, described, object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `shapes_of`, version hashes, finding model files, entities, stored
//! searches, and questions about versions.

use std::collections::HashSet;
use std::sync::Arc;

use super::errors::complain;
use super::model_files;
use super::shapes::{self, Model};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, crypto, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASS: &str = "NSManagedObjectModel";
const ENTITIES: &str = "modelEntities";
/// Entities by the name of their configuration.
const CONFIGURATIONS: &str = "modelConfigurations";
const TEMPLATES: &str = "modelTemplates";
/// Hashes by entity name, as the maker of the file worked them out.
pub(super) const GIVEN_HASHES: &str = "givenHashes";

const TABLE: &[Described] = &[Described {
    name: CLASS,
    properties: &[
        ("versionIdentifiers", Copied),
        ("localizationDictionary", Copied),
        (GIVEN_HASHES, Strong),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(TABLE);
    let class = runtime::class_named(CLASS);
    class_methods(
        class,
        &[
            ("mergedModelFromBundles:", merged_from_bundles as usize),
            ("mergedModelFromBundles:forStoreMetadata:", merged_for_metadata as usize),
            ("modelByMergingModels:", by_merging as usize),
            (
                "modelByMergingModels:forStoreMetadata:",
                by_merging_for_metadata as usize,
            ),
            ("versionHashesForManagedObjectModelAtURL:error:", hashes_at as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithContentsOfURL:", init_with_url as usize),
            ("copyWithZone:", itself as usize),
            ("entities", entities as usize),
            ("setEntities:", set_entities as usize),
            ("entitiesByName", entities_by_name as usize),
            ("configurations", configurations as usize),
            ("entitiesForConfiguration:", entities_for as usize),
            ("setEntities:forConfiguration:", set_entities_for as usize),
            ("setFetchRequestTemplate:forName:", set_template as usize),
            ("fetchRequestTemplateForName:", template as usize),
            (
                "fetchRequestFromTemplateWithName:substitutionVariables:",
                filled_template as usize,
            ),
            ("fetchRequestTemplatesByName", templates as usize),
            ("entityVersionHashesByName", version_hashes as usize),
            ("versionChecksum", version_checksum as usize),
            ("isConfiguration:compatibleWithStoreMetadata:", is_compatible as usize),
        ],
    );
}

fn stored(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn items(list: Id) -> Vec<Id> {
    if list == 0 {
        Vec::new()
    } else {
        collections::array_items(list)
    }
}

fn array(list: &[Id]) -> Id {
    counted::autorelease(collections::array_from(list))
}

fn dictionary(pairs: &[(Id, Id)]) -> Id {
    counted::autorelease(collections::dictionary_from(pairs))
}

fn new_model() -> Id {
    let made = runtime::send(runtime::class_named(CLASS), "alloc", &[]);
    counted::autorelease(runtime::send(made, "init", &[]))
}

extern "C" fn itself(this: Id, _: Sel, _zone: usize) -> Id {
    counted::keep(this);
    this
}

/// The model as Rust sees it.
pub(super) fn shapes_of(model: Id) -> Arc<Model> {
    let entities = items(stored(model, ENTITIES));
    match entities.first() {
        // All its entities are read together, so whichever is asked for has them all.
        Some(&first) => {
            let has_all = |known: &Arc<Model>| {
                let there: HashSet<Id> = known.shapes.iter().map(|shape| shape.entity).collect();
                entities.iter().all(|entity| there.contains(entity))
            };
            let known = shapes::known(first).filter(has_all);
            known.unwrap_or_else(|| {
                let made = Model::of(&entities);
                shapes::remember(&made);
                made
            })
        }
        None => Model::of(&[]),
    }
}

// ----- Version hashes -----

/// Everything about an entity or property that decides how it is saved, as text.
fn written_out(object: Id) -> String {
    let text = |message: &str| match runtime::send(object, message, &[]) {
        0 => String::new(),
        text => string::describe(text),
    };
    let number = |message: &str| runtime::send(object, message, &[]);
    let flag = |message: &str| runtime::send(object, message, &[]) & 0xFF;
    let common = format!("{}|{}", text("name"), text("versionHashModifier"));
    if runtime::responds(object, "attributeType") {
        return format!(
            "{common}|{}|{}|{}",
            number("attributeType"),
            flag("isOptional"),
            flag("isTransient")
        );
    }
    if runtime::responds(object, "destinationEntity") {
        let name = |object: Id| match runtime::send(object, "name", &[]) {
            0 => String::new(),
            name => string::get(name),
        };
        let target = name(number("destinationEntity"));
        let inverse = name(number("inverseRelationship"));
        return format!(
            "{common}|{target}|{inverse}|{}|{}|{}|{}|{}",
            number("minCount"),
            number("maxCount"),
            flag("isOrdered"),
            flag("isOptional"),
            flag("isTransient")
        );
    }
    if runtime::responds(object, "subentities") {
        let mut parts: Vec<String> = items(number("properties")).into_iter().map(written_out).collect();
        parts.sort();
        return format!("{common}|{}|{}", flag("isAbstract"), parts.join("\n"));
    }
    common
}

/// How Apple works its hashes out isn't documented; ours only have to differ where the saved form does.
pub(super) fn hash_object(object: Id) -> Id {
    counted::autorelease(data::make(&crypto::sha256(written_out(object).as_bytes())))
}

extern "C" fn version_hashes(this: Id, _: Sel) -> Id {
    if let given @ 1.. = stored(this, GIVEN_HASHES) {
        return given;
    }
    let pairs: Vec<(Id, Id)> = items(stored(this, ENTITIES))
        .into_iter()
        .map(|entity| (runtime::send(entity, "name", &[]), hash_object(entity)))
        .filter(|&(name, _)| name != 0)
        .collect();
    dictionary(&pairs)
}

/// The hashes as a store's metadata has them.
pub(super) fn hashes(model: Id) -> Vec<(String, Value)> {
    match plist::from_object(runtime::send(model, "entityVersionHashesByName", &[])) {
        Some(Value::Dict(entries)) => entries,
        _ => Vec::new(),
    }
}

/// Computes a deterministic base64 SHA-256 version checksum from entity version hashes.
pub(super) fn checksum_of_hashes(entries: &[(String, Value)]) -> String {
    let mut sorted: Vec<(&str, &[u8])> = entries
        .iter()
        .filter_map(|(name, value)| match value {
            Value::Data(bytes) => Some((name.as_str(), bytes.as_slice())),
            _ => None,
        })
        .collect();
    sorted.sort_unstable_by(|left, right| left.0.cmp(right.0));
    let mut material = Vec::new();
    for (name, bytes) in sorted {
        material.extend_from_slice(name.as_bytes());
        material.push(0);
        material.extend_from_slice(bytes);
    }
    let digest = crypto::sha256(&material);
    let raw = counted::autorelease(data::make(&digest));
    let encoded = runtime::send(raw, "base64EncodedStringWithOptions:", &[0]);
    if encoded == 0 {
        String::new()
    } else {
        string::get(encoded)
    }
}

extern "C" fn version_checksum(this: Id, _: Sel) -> Id {
    let checksum = checksum_of_hashes(&hashes(this));
    counted::autorelease(string::make(&checksum))
}

/// Whether a store says it was made for this version (scoped to `configuration` when named).
extern "C" fn is_compatible(this: Id, _: Sel, configuration: Id, metadata: Id) -> bool {
    if metadata == 0 {
        return false;
    }
    let key = counted::autorelease(string::make("NSStoreModelVersionHashes"));
    let theirs = collections::dictionary_get(metadata, key);
    if theirs == 0 || !collections::is_dictionary(theirs) {
        return false;
    }
    let ours = runtime::send(this, "entityVersionHashesByName", &[]);
    if configuration == 0 || string::get(configuration) == "PF_DEFAULT_CONFIGURATION_NAME" {
        return runtime::send(ours, "isEqual:", &[theirs]) & 0xFF != 0;
    }
    let configured = entities_for(this, 0 as Sel, configuration);
    if configured == 0 {
        return false;
    }
    for entity in items(configured) {
        let name = runtime::send(entity, "name", &[]);
        if name == 0 {
            continue;
        }
        let expected = collections::dictionary_get(ours, name);
        let found = collections::dictionary_get(theirs, name);
        if expected == 0 || found == 0 || runtime::send(expected, "isEqual:", &[found]) & 0xFF == 0 {
            return false;
        }
    }
    true
}

// ----- Finding files -----

extern "C" fn init_with_url(this: Id, _: Sel, url: Id) -> Id {
    let path = match runtime::send(url, "path", &[]) {
        0 => String::new(),
        path => string::get(path),
    };
    if model_files::read(this, &path) {
        this
    } else {
        crate::log!("Core Data: no model could be read from {path}");
        counted::release(this);
        0
    }
}

extern "C" fn hashes_at(_: Class, _: Sel, url: Id, error: *mut Id) -> Id {
    let model = runtime::send(runtime::class_named(CLASS), "alloc", &[]);
    match runtime::send(model, "initWithContentsOfURL:", &[url]) {
        0 => {
            let sentence = "The model could not be read.";
            super::errors::give(
                error,
                super::errors::failure(super::errors::NO_SUCH_FILE, sentence, &[]),
            );
            0
        }
        model => runtime::send(counted::autorelease(model), "entityVersionHashesByName", &[]),
    }
}

/// Every model in these bundles; the main one when there are none named.
fn models_in(bundles: Id) -> Vec<Id> {
    let mut bundles = items(bundles);
    if bundles.is_empty() {
        bundles.push(runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]));
    }
    let mut models = Vec::new();
    for bundle in bundles {
        for kind in ["momd", "mom"] {
            let kind = counted::autorelease(string::make(kind));
            for url in items(runtime::send(
                bundle,
                "URLsForResourcesWithExtension:subdirectory:",
                &[kind, 0],
            )) {
                let model = runtime::send(runtime::class_named(CLASS), "alloc", &[]);
                let model = runtime::send(model, "initWithContentsOfURL:", &[url]);
                if model != 0 {
                    models.push(counted::autorelease(model));
                }
            }
        }
    }
    models
}

fn merged(models: &[Id]) -> Id {
    if let [only] = models {
        return *only;
    }
    let made = new_model();
    let mut all: Vec<Id> = Vec::new();
    let mut hashes: Vec<(Id, Id)> = Vec::new();
    for &model in models {
        for entity in items(stored(model, ENTITIES)) {
            let name = runtime::send(entity, "name", &[]);
            let same = |&other: &Id| runtime::send(runtime::send(other, "name", &[]), "isEqual:", &[name]) & 0xFF != 0;
            if !all.iter().any(same) {
                all.push(entity);
            }
        }
        hashes.extend(collections::dictionary_pairs(version_hashes(model, 0 as Sel)));
        for (name, request) in collections::dictionary_pairs(templates(model, 0 as Sel)) {
            set_template(made, 0 as Sel, request, name);
        }
    }
    runtime::send(made, "setEntities:", &[array(&all)]);
    let hashes = counted::autorelease(collections::dictionary_of_first(&hashes));
    property_set_object(made, GIVEN_HASHES, hashes);
    made
}

/// The ones among these a store was made for.
fn fitting(models: Vec<Id>, metadata: Id) -> Vec<Id> {
    models
        .into_iter()
        .filter(|&model| is_compatible(model, 0 as Sel, 0, metadata))
        .collect()
}

extern "C" fn merged_from_bundles(_: Class, _: Sel, bundles: Id) -> Id {
    match models_in(bundles) {
        models if models.is_empty() => 0,
        models => merged(&models),
    }
}

extern "C" fn merged_for_metadata(_: Class, _: Sel, bundles: Id, metadata: Id) -> Id {
    match fitting(models_in(bundles), metadata) {
        models if models.is_empty() => 0,
        models => merged(&models),
    }
}

extern "C" fn by_merging(_: Class, _: Sel, models: Id) -> Id {
    merged(&items(models))
}

extern "C" fn by_merging_for_metadata(_: Class, _: Sel, models: Id, metadata: Id) -> Id {
    match fitting(items(models), metadata) {
        models if models.is_empty() => 0,
        models => merged(&models),
    }
}

// ----- Entities -----

extern "C" fn entities(this: Id, _: Sel) -> Id {
    array(&items(stored(this, ENTITIES)))
}

extern "C" fn set_entities(this: Id, _: Sel, list: Id) {
    let list = items(list);
    for &entity in &list {
        shapes::forget(entity);
        runtime::send(entity, "setManagedObjectModel:", &[this]);
    }
    property_set_object(this, GIVEN_HASHES, 0);
    property_set_object(this, ENTITIES, array(&list));
}

extern "C" fn entities_by_name(this: Id, _: Sel) -> Id {
    let pairs: Vec<(Id, Id)> = items(stored(this, ENTITIES))
        .into_iter()
        .map(|entity| (runtime::send(entity, "name", &[]), entity))
        .filter(|&(name, _)| name != 0)
        .collect();
    dictionary(&pairs)
}

extern "C" fn configurations(this: Id, _: Sel) -> Id {
    match stored(this, CONFIGURATIONS) {
        0 => array(&[]),
        known => runtime::send(known, "allKeys", &[]),
    }
}

extern "C" fn entities_for(this: Id, selector: Sel, name: Id) -> Id {
    if name == 0 {
        return entities(this, selector);
    }
    match stored(this, CONFIGURATIONS) {
        0 => 0,
        known => collections::dictionary_get(known, name),
    }
}

/// A copy of a stored dictionary with one more entry.
fn put(this: Id, place: &'static str, value: Id, name: Id) {
    let mut pairs = match stored(this, place) {
        0 => Vec::new(),
        known => collections::dictionary_pairs(known),
    };
    pairs.retain(|&(known, _)| runtime::send(known, "isEqual:", &[name]) & 0xFF == 0);
    if value != 0 {
        pairs.push((name, value));
    }
    property_set_object(this, place, dictionary(&pairs));
}

extern "C" fn set_entities_for(this: Id, _: Sel, entities: Id, name: Id) {
    put(this, CONFIGURATIONS, entities, name);
}

// ----- Stored searches -----

extern "C" fn set_template(this: Id, _: Sel, request: Id, name: Id) {
    put(this, TEMPLATES, request, name);
}

extern "C" fn template(this: Id, _: Sel, name: Id) -> Id {
    match stored(this, TEMPLATES) {
        0 => 0,
        known => collections::dictionary_get(known, name),
    }
}

extern "C" fn filled_template(this: Id, selector: Sel, name: Id, variables: Id) -> Id {
    let known = template(this, selector, name);
    if known == 0 {
        complain(
            "NSInternalInconsistencyException",
            format!("No fetch request template named '{}'", string::describe(name)),
        );
        return 0;
    }
    let copy = counted::autorelease(runtime::send(known, "copy", &[]));
    let predicate = runtime::send(copy, "predicate", &[]);
    if predicate != 0 {
        let filled = runtime::send(predicate, "predicateWithSubstitutionVariables:", &[variables]);
        runtime::send(copy, "setPredicate:", &[filled]);
    }
    copy
}

extern "C" fn templates(this: Id, _: Sel) -> Id {
    match stored(this, TEMPLATES) {
        0 => dictionary(&[]),
        known => known,
    }
}
