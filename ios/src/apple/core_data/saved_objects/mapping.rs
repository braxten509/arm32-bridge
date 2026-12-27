//! Mapping models (`NSMappingModel`, `NSEntityMapping`, `NSPropertyMapping`) and `.cdm` archive reading.
//!
//! Used by `super::{mapping_inference, migration, register, store_migration}`. Uses `super::{errors,
//! mapping_inference, model_files}`, `core_data::{collections, data, plist, string}`, `shared::{
//! counted, described, object}` and `apple_objects::runtime`.
//!
//! Main parts, in order: mapping type constants and tables, `register`, `NSCoding` methods, `.cdm`
//! keyed archive reading, and bundle discovery (`+mappingModelFromBundles:...`).

use super::errors::give;
use super::{mapping_inference, model_files};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INFERRED_FLAG: &str = "mappingModelIsInferred";

/// `NSEntityMappingType` constants.
pub(super) const MAPPING_ADD: usize = 2;
pub(super) const MAPPING_REMOVE: usize = 3;
pub(super) const MAPPING_COPY: usize = 4;
pub(super) const MAPPING_TRANSFORM: usize = 5;

const TABLE: &[Described] = &[
    Described {
        name: "NSPropertyMapping",
        properties: &[("name", Copied), ("valueExpression", Strong), ("userInfo", Strong)],
        ..BARE
    },
    Described {
        name: "NSEntityMapping",
        properties: &[
            ("name", Copied),
            ("mappingType", Whole(0)),
            ("sourceEntityName", Copied),
            ("sourceEntityVersionHash", Copied),
            ("destinationEntityName", Copied),
            ("destinationEntityVersionHash", Copied),
            ("attributeMappings", Copied),
            ("relationshipMappings", Copied),
            ("sourceExpression", Strong),
            ("userInfo", Strong),
            ("entityMigrationPolicyClassName", Copied),
        ],
        ..BARE
    },
    Described {
        name: "NSMappingModel",
        properties: &[("entityMappings", Copied)],
        ..BARE
    },
];

/// Registers `NSPropertyMapping`, `NSEntityMapping`, and `NSMappingModel`.
pub(super) fn register() {
    describe(TABLE);
    let mapping_model = runtime::class_named("NSMappingModel");
    class_methods(
        mapping_model,
        &[
            (
                "mappingModelFromBundles:forSourceModel:destinationModel:",
                mapping_from_bundles as usize,
            ),
            (
                "inferredMappingModelForSourceModel:destinationModel:error:",
                inferred_mapping as usize,
            ),
        ],
    );
    methods(
        mapping_model,
        &[
            ("initWithContentsOfURL:", init_with_url as usize),
            ("entityMappingsByName", entity_mappings_by_name as usize),
            ("encodeWithCoder:", mapping_encode as usize),
            ("initWithCoder:", mapping_decode as usize),
        ],
    );
    methods(
        runtime::class_named("NSEntityMapping"),
        &[
            ("encodeWithCoder:", entity_mapping_encode as usize),
            ("initWithCoder:", entity_mapping_decode as usize),
        ],
    );
    methods(
        runtime::class_named("NSPropertyMapping"),
        &[
            ("encodeWithCoder:", property_mapping_encode as usize),
            ("initWithCoder:", property_mapping_decode as usize),
        ],
    );
}

pub(super) fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

pub(super) fn new_object(class_name: &str) -> Id {
    let made = runtime::send(runtime::class_named(class_name), "alloc", &[]);
    counted::autorelease(runtime::send(made, "init", &[]))
}

fn items(array: Id) -> Vec<Id> {
    if array == 0 {
        Vec::new()
    } else {
        collections::array_items(array)
    }
}

pub(super) fn array(list: &[Id]) -> Id {
    counted::autorelease(collections::array_from(list))
}

/// Marks a mapping model as having been created by `+inferredMappingModelForSourceModel:...`.
pub(super) fn mark_inferred_mapping_model(model: Id) {
    if model != 0 {
        property_set(model, INFERRED_FLAG, 1);
    }
}

/// Returns whether a mapping model was inferred automatically.
pub(super) fn is_inferred_mapping_model(model: Id) -> bool {
    model != 0 && property_get(model, INFERRED_FLAG).unwrap_or(0) != 0
}

extern "C" fn inferred_mapping(_: Class, _: Sel, source_model: Id, destination_model: Id, error: *mut Id) -> Id {
    match mapping_inference::infer_mapping_model(source_model, destination_model) {
        Ok(model) => model,
        Err(problem) => {
            give(error, problem);
            0
        }
    }
}

// ----- Coding -----

extern "C" fn mapping_encode(this: Id, _: Sel, coder: Id) {
    let mappings = runtime::send(this, "entityMappings", &[]);
    runtime::send(coder, "encodeObject:forKey:", &[mappings, text("NSEntityMappings")]);
}

extern "C" fn mapping_decode(this: Id, _: Sel, coder: Id) -> Id {
    let mappings = runtime::send(coder, "decodeObjectForKey:", &[text("NSEntityMappings")]);
    if mappings != 0 {
        runtime::send(this, "setEntityMappings:", &[mappings]);
    }
    this
}

extern "C" fn entity_mapping_encode(this: Id, _: Sel, coder: Id) {
    for (getter, key) in [
        ("name", "NSMappingName"),
        ("sourceEntityName", "NSSourceEntityName"),
        ("sourceEntityVersionHash", "NSSourceEntityVersionHash"),
        ("destinationEntityName", "NSDestinationEntityName"),
        ("destinationEntityVersionHash", "NSDestinationEntityVersionHash"),
        ("attributeMappings", "NSAttributeMappings"),
        ("relationshipMappings", "NSRelationshipMappings"),
        ("sourceExpression", "NSSourceExpression"),
        ("userInfo", "NSUserInfo"),
        ("entityMigrationPolicyClassName", "NSEntityMigrationPolicyClassName"),
    ] {
        let value = runtime::send(this, getter, &[]);
        if value != 0 {
            runtime::send(coder, "encodeObject:forKey:", &[value, text(key)]);
        }
    }
    let mapping_type = runtime::send(this, "mappingType", &[]);
    runtime::send(coder, "encodeInteger:forKey:", &[mapping_type, text("NSMappingType")]);
}

extern "C" fn entity_mapping_decode(this: Id, _: Sel, coder: Id) -> Id {
    for (setter, key) in [
        ("setName:", "NSMappingName"),
        ("setSourceEntityName:", "NSSourceEntityName"),
        ("setSourceEntityVersionHash:", "NSSourceEntityVersionHash"),
        ("setDestinationEntityName:", "NSDestinationEntityName"),
        ("setDestinationEntityVersionHash:", "NSDestinationEntityVersionHash"),
        ("setAttributeMappings:", "NSAttributeMappings"),
        ("setRelationshipMappings:", "NSRelationshipMappings"),
        ("setSourceExpression:", "NSSourceExpression"),
        ("setUserInfo:", "NSUserInfo"),
        ("setEntityMigrationPolicyClassName:", "NSEntityMigrationPolicyClassName"),
    ] {
        let value = runtime::send(coder, "decodeObjectForKey:", &[text(key)]);
        if value != 0 {
            runtime::send(this, setter, &[value]);
        }
    }
    let mapping_type = runtime::send(coder, "decodeIntegerForKey:", &[text("NSMappingType")]);
    runtime::send(this, "setMappingType:", &[mapping_type]);
    this
}

extern "C" fn property_mapping_encode(this: Id, _: Sel, coder: Id) {
    for (getter, key) in [
        ("name", "NSPropertyMappingName"),
        ("valueExpression", "NSValueExpression"),
        ("userInfo", "NSUserInfo"),
    ] {
        let value = runtime::send(this, getter, &[]);
        if value != 0 {
            runtime::send(coder, "encodeObject:forKey:", &[value, text(key)]);
        }
    }
}

extern "C" fn property_mapping_decode(this: Id, _: Sel, coder: Id) -> Id {
    for (setter, key) in [
        ("setName:", "NSPropertyMappingName"),
        ("setValueExpression:", "NSValueExpression"),
        ("setUserInfo:", "NSUserInfo"),
    ] {
        let value = runtime::send(coder, "decodeObjectForKey:", &[text(key)]);
        if value != 0 {
            runtime::send(this, setter, &[value]);
        }
    }
    this
}

// ----- Reading .cdm files -----

extern "C" fn init_with_url(this: Id, _: Sel, url: Id) -> Id {
    let path = match runtime::send(url, "path", &[]) {
        0 => String::new(),
        path => string::get(path),
    };
    if read_cdm_file(this, &path) {
        return this;
    }
    if let Ok(bytes) = std::fs::read(&path) {
        let raw = counted::autorelease(data::make(&bytes));
        let decoded = runtime::send(
            runtime::class_named("NSKeyedUnarchiver"),
            "unarchiveObjectWithData:",
            &[raw],
        );
        if decoded != 0 && runtime::is_kind_of(decoded, runtime::class_named("NSMappingModel")) {
            let mappings = runtime::send(decoded, "entityMappings", &[]);
            runtime::send(this, "setEntityMappings:", &[mappings]);
            return this;
        }
    }
    counted::release(this);
    0
}

fn follow<'a>(objects: &'a [Value], value: &'a Value) -> &'a Value {
    match value.as_uid() {
        Some(number) => objects.get(number as usize).unwrap_or(value),
        None => value,
    }
}

fn archive_text(objects: &[Value], entry: &Value, key: &str) -> Option<String> {
    match follow(objects, entry.get(key)?) {
        Value::String(words) if words != "$null" => Some(words.clone()),
        _ => None,
    }
}

fn archive_whole(objects: &[Value], entry: &Value, key: &str) -> i64 {
    match entry.get(key).map(|value| follow(objects, value)) {
        Some(Value::Integer(number)) => *number,
        Some(Value::Real(number)) => *number as i64,
        Some(Value::Bool(flag)) => i64::from(*flag),
        _ => 0,
    }
}

fn archive_members<'a>(objects: &'a [Value], entry: &'a Value, key: &str) -> Vec<&'a Value> {
    let Some(container) = entry.get(key).map(|value| follow(objects, value)) else {
        return Vec::new();
    };
    match container.get("NS.objects") {
        Some(Value::Array(list)) => list.iter().map(|item| follow(objects, item)).collect(),
        _ => match container {
            Value::Array(list) => list.iter().map(|item| follow(objects, item)).collect(),
            _ => Vec::new(),
        },
    }
}

fn read_cdm_file(mapping_model: Id, path: &str) -> bool {
    let Some(archive) = std::fs::read(path).ok().and_then(|bytes| plist::parse(&bytes)) else {
        return false;
    };
    let Some(Value::Array(objects)) = archive.get("$objects") else {
        return false;
    };
    let Some(root_ref) = archive.get("$top").and_then(|top| top.get("root")) else {
        return false;
    };
    let root = follow(objects, root_ref);
    let raw_mappings = archive_members(objects, root, "NSEntityMappings");
    if raw_mappings.is_empty() && root.get("NSEntityMappings").is_none() {
        return false;
    }
    let mut built_mappings = Vec::with_capacity(raw_mappings.len());
    for entry in raw_mappings {
        let entity_mapping = new_object("NSEntityMapping");
        for (key, setter) in [
            ("NSMappingName", "setName:"),
            ("NSSourceEntityName", "setSourceEntityName:"),
            ("NSDestinationEntityName", "setDestinationEntityName:"),
            ("NSEntityMigrationPolicyClassName", "setEntityMigrationPolicyClassName:"),
        ] {
            if let Some(words) = archive_text(objects, entry, key) {
                runtime::send(entity_mapping, setter, &[text(&words)]);
            }
        }
        let mapping_type = archive_whole(objects, entry, "NSMappingType") as usize;
        runtime::send(entity_mapping, "setMappingType:", &[mapping_type]);
        for (key, setter) in [
            ("NSSourceEntityVersionHash", "setSourceEntityVersionHash:"),
            ("NSDestinationEntityVersionHash", "setDestinationEntityVersionHash:"),
            ("NSSourceExpression", "setSourceExpression:"),
            ("NSUserInfo", "setUserInfo:"),
        ] {
            let decoded = model_files::decode_archive_value(objects, entry.get(key));
            if decoded != 0 {
                runtime::send(entity_mapping, setter, &[decoded]);
            }
        }
        let attributes = decode_property_mappings(objects, entry, "NSAttributeMappings");
        runtime::send(entity_mapping, "setAttributeMappings:", &[array(&attributes)]);
        let relationships = decode_property_mappings(objects, entry, "NSRelationshipMappings");
        runtime::send(entity_mapping, "setRelationshipMappings:", &[array(&relationships)]);
        built_mappings.push(entity_mapping);
    }
    runtime::send(mapping_model, "setEntityMappings:", &[array(&built_mappings)]);
    true
}

fn decode_property_mappings(objects: &[Value], entry: &Value, key: &str) -> Vec<Id> {
    let mut results = Vec::new();
    for item in archive_members(objects, entry, key) {
        let property_mapping = new_object("NSPropertyMapping");
        let name =
            archive_text(objects, item, "NSPropertyMappingName").or_else(|| archive_text(objects, item, "NSName"));
        if let Some(name) = name {
            runtime::send(property_mapping, "setName:", &[text(&name)]);
        }
        let expression = model_files::decode_archive_value(objects, item.get("NSValueExpression"));
        if expression != 0 {
            runtime::send(property_mapping, "setValueExpression:", &[expression]);
        }
        let user_info = model_files::decode_archive_value(objects, item.get("NSUserInfo"));
        if user_info != 0 {
            runtime::send(property_mapping, "setUserInfo:", &[user_info]);
        }
        results.push(property_mapping);
    }
    results
}

extern "C" fn entity_mappings_by_name(this: Id, _: Sel) -> Id {
    let mappings = items(runtime::send(this, "entityMappings", &[]));
    let pairs: Vec<(Id, Id)> = mappings
        .into_iter()
        .filter_map(|mapping| {
            let name = runtime::send(mapping, "name", &[]);
            (name != 0).then_some((name, mapping))
        })
        .collect();
    counted::autorelease(collections::dictionary_from(&pairs))
}

// ----- Bundle lookup -----

extern "C" fn mapping_from_bundles(_: Class, _: Sel, bundles: Id, source_model: Id, destination_model: Id) -> Id {
    if source_model == 0 || destination_model == 0 {
        return 0;
    }
    let mut search_bundles = items(bundles);
    if search_bundles.is_empty() {
        let main = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
        if main != 0 {
            search_bundles.push(main);
        }
    }
    let source_hashes = runtime::send(source_model, "entityVersionHashesByName", &[]);
    let destination_hashes = runtime::send(destination_model, "entityVersionHashesByName", &[]);
    let extension = text("cdm");
    for bundle in search_bundles {
        let urls = items(runtime::send(
            bundle,
            "URLsForResourcesWithExtension:subdirectory:",
            &[extension, 0],
        ));
        for url in urls {
            let allocated = runtime::send(runtime::class_named("NSMappingModel"), "alloc", &[]);
            let loaded = runtime::send(allocated, "initWithContentsOfURL:", &[url]);
            if loaded == 0 {
                continue;
            }
            let loaded = counted::autorelease(loaded);
            if mapping_matches_models(loaded, source_hashes, destination_hashes) {
                return loaded;
            }
        }
    }
    0
}

fn mapping_matches_models(mapping_model: Id, source_hashes: Id, destination_hashes: Id) -> bool {
    let mappings = items(runtime::send(mapping_model, "entityMappings", &[]));
    if mappings.is_empty() {
        return false;
    }
    let mut checked_any = false;
    for entity_mapping in mappings {
        let mapping_type = runtime::send(entity_mapping, "mappingType", &[]);
        if mapping_type != MAPPING_ADD {
            let source_name = runtime::send(entity_mapping, "sourceEntityName", &[]);
            let expected = runtime::send(entity_mapping, "sourceEntityVersionHash", &[]);
            if source_name != 0 && expected != 0 {
                let actual = collections::dictionary_get(source_hashes, source_name);
                if actual == 0 || runtime::send(actual, "isEqual:", &[expected]) & 0xFF == 0 {
                    return false;
                }
                checked_any = true;
            }
        }
        if mapping_type != MAPPING_REMOVE {
            let destination_name = runtime::send(entity_mapping, "destinationEntityName", &[]);
            let expected = runtime::send(entity_mapping, "destinationEntityVersionHash", &[]);
            if destination_name != 0 && expected != 0 {
                let actual = collections::dictionary_get(destination_hashes, destination_name);
                if actual == 0 || runtime::send(actual, "isEqual:", &[expected]) & 0xFF == 0 {
                    return false;
                }
                checked_any = true;
            }
        }
    }
    checked_any
}
