//! `NSEntityMigrationPolicy`: default entity migration steps and value-expression evaluation.
//!
//! Used by `super::{migration, register}`. Uses `super::{errors, relations}`, `core_data::{
//! collections, string}`, `shared::{counted, described, object}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, expression variable dictionary builder, default instance and
//! relationship creation methods, and value-coercion/collection helpers.

use super::errors::{self, failure, give};
use super::relations;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const TABLE: &[Described] = &[Described {
    name: "NSEntityMigrationPolicy",
    ..BARE
}];

/// Registers `NSEntityMigrationPolicy` and its seven documented lifecycle methods.
pub(super) fn register() {
    describe(TABLE);
    let policy = runtime::class_named("NSEntityMigrationPolicy");
    methods(
        policy,
        &[
            ("beginEntityMapping:manager:error:", policy_yes as usize),
            (
                "createDestinationInstancesForSourceInstance:entityMapping:manager:error:",
                policy_create_destination as usize,
            ),
            (
                "endInstanceCreationForEntityMapping:manager:error:",
                policy_yes as usize,
            ),
            (
                "createRelationshipsForDestinationInstance:entityMapping:manager:error:",
                policy_create_relationships as usize,
            ),
            (
                "endRelationshipCreationForEntityMapping:manager:error:",
                policy_yes as usize,
            ),
            (
                "performCustomValidationForEntityMapping:manager:error:",
                policy_yes as usize,
            ),
            ("endEntityMapping:manager:error:", policy_yes as usize),
        ],
    );
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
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

/// Builds the documented expression variable dictionary (`$manager`, `$source`, `$destination`,
/// `$entityMapping`, `$propertyMapping`, `$entityPolicy`).
pub(super) fn expression_variables(
    manager: Id,
    source: Id,
    destination: Id,
    mapping: Id,
    property_mapping: Id,
    policy: Id,
) -> Id {
    let mutable = runtime::send(runtime::class_named("NSMutableDictionary"), "alloc", &[]);
    let mutable = counted::autorelease(runtime::send(mutable, "init", &[]));
    for (name, value) in [
        ("manager", manager),
        ("source", source),
        ("destination", destination),
        ("entityMapping", mapping),
        ("propertyMapping", property_mapping),
        ("entityPolicy", policy),
    ] {
        if value != 0 {
            runtime::send(mutable, "setObject:forKey:", &[value, text(name)]);
        }
    }
    mutable
}

/// Reports whether `object` is an `NSArray`, `NSSet`, or `NSOrderedSet`.
pub(super) fn is_collection(object: Id) -> bool {
    collections::is_array(object)
        || runtime::is_kind_of(object, runtime::class_named("NSSet"))
        || runtime::is_kind_of(object, runtime::class_named("NSOrderedSet"))
}

/// Collects non-nil, non-`NSNull` managed objects from a single object or collection.
pub(super) fn collect_instances(value: Id, null: Id) -> Vec<Id> {
    if value == 0 || value == null {
        return Vec::new();
    }
    if is_collection(value) {
        relations::members(value)
            .into_iter()
            .filter(|&item| item != 0 && item != null)
            .collect()
    } else {
        vec![value]
    }
}

extern "C" fn policy_yes(_: Id, _: Sel, _mapping: Id, _manager: Id, _error: *mut Id) -> bool {
    true
}

extern "C" fn policy_create_destination(
    this: Id,
    _: Sel,
    source_instance: Id,
    mapping: Id,
    manager: Id,
    error: *mut Id,
) -> bool {
    let destination_context = runtime::send(manager, "destinationContext", &[]);
    let destination_name = runtime::send(mapping, "destinationEntityName", &[]);
    if destination_context == 0 || destination_name == 0 {
        give(
            error,
            failure(
                errors::MIGRATION_POLICY_FAILED,
                "Destination context or destination entity name is missing.",
                &[],
            ),
        );
        return false;
    }
    let destination_instance = runtime::send(
        runtime::class_named("NSEntityDescription"),
        "insertNewObjectForEntityForName:inManagedObjectContext:",
        &[destination_name, destination_context],
    );
    if destination_instance == 0 {
        give(
            error,
            failure(
                errors::MIGRATION_POLICY_FAILED,
                "Could not insert destination managed object.",
                &[],
            ),
        );
        return false;
    }
    let destination_entity = runtime::send(destination_instance, "entity", &[]);
    let attributes_by_name = runtime::send(destination_entity, "attributesByName", &[]);
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    for property_mapping in items(runtime::send(mapping, "attributeMappings", &[])) {
        let property_name = runtime::send(property_mapping, "name", &[]);
        let expression = runtime::send(property_mapping, "valueExpression", &[]);
        if property_name == 0 || expression == 0 {
            continue;
        }
        let variables = expression_variables(
            manager,
            source_instance,
            destination_instance,
            mapping,
            property_mapping,
            this,
        );
        let mut evaluated = runtime::send(
            expression,
            "expressionValueWithObject:context:",
            &[source_instance, variables],
        );
        if evaluated == null {
            evaluated = 0;
        }
        let attribute = collections::dictionary_get(attributes_by_name, property_name);
        if evaluated == 0 && attribute != 0 {
            let default_value = runtime::send(attribute, "defaultValue", &[]);
            if default_value != 0 {
                evaluated = default_value;
            }
        }
        let converted = coerce_attribute_value(evaluated, attribute);
        runtime::send(destination_instance, "setValue:forKey:", &[converted, property_name]);
    }
    runtime::send(
        manager,
        "associateSourceInstance:withDestinationInstance:forEntityMapping:",
        &[source_instance, destination_instance, mapping],
    );
    true
}

fn coerce_attribute_value(value: Id, attribute: Id) -> Id {
    if value == 0 || attribute == 0 {
        return value;
    }
    let attribute_type = runtime::send(attribute, "attributeType", &[]);
    match attribute_type {
        400 if collections::is_number(value)
            && !runtime::is_kind_of(value, runtime::class_named("NSDecimalNumber")) =>
        {
            let words = runtime::send(value, "stringValue", &[]);
            runtime::send(
                runtime::class_named("NSDecimalNumber"),
                "decimalNumberWithString:",
                &[words],
            )
        }
        100 | 200 | 300 if collections::is_number(value) && collections::number_is_float(value) => {
            collections::number_int(collections::number_as_i64(value))
        }
        500 | 600 if collections::is_number(value) && !collections::number_is_float(value) => {
            collections::number_float(collections::number_as_f64(value))
        }
        800 if collections::is_number(value) => collections::number_bool(collections::number_as_i64(value) != 0),
        _ => value,
    }
}

extern "C" fn policy_create_relationships(
    this: Id,
    _: Sel,
    destination_instance: Id,
    mapping: Id,
    manager: Id,
    _error: *mut Id,
) -> bool {
    let mapping_name = runtime::send(mapping, "name", &[]);
    let source_instances = items(runtime::send(
        manager,
        "sourceInstancesForEntityMappingNamed:destinationInstances:",
        &[mapping_name, array(&[destination_instance])],
    ));
    let relationship_mappings = items(runtime::send(mapping, "relationshipMappings", &[]));
    if relationship_mappings.is_empty() {
        return true;
    }
    let destination_entity = runtime::send(destination_instance, "entity", &[]);
    let relationships_by_name = runtime::send(destination_entity, "relationshipsByName", &[]);
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    for source_instance in source_instances {
        for property_mapping in &relationship_mappings {
            let relationship_name = runtime::send(*property_mapping, "name", &[]);
            let expression = runtime::send(*property_mapping, "valueExpression", &[]);
            if relationship_name == 0 || expression == 0 {
                continue;
            }
            let variables = expression_variables(
                manager,
                source_instance,
                destination_instance,
                mapping,
                *property_mapping,
                this,
            );
            let evaluated = runtime::send(
                expression,
                "expressionValueWithObject:context:",
                &[source_instance, variables],
            );
            let relationship = collections::dictionary_get(relationships_by_name, relationship_name);
            let is_to_many = relationship != 0 && runtime::send(relationship, "isToMany", &[]) & 0xFF != 0;
            let is_ordered = relationship != 0 && runtime::send(relationship, "isOrdered", &[]) & 0xFF != 0;
            let shaped = if is_to_many {
                let members = collect_instances(evaluated, null);
                let members_array = array(&members);
                if is_ordered {
                    runtime::send(
                        runtime::class_named("NSOrderedSet"),
                        "orderedSetWithArray:",
                        &[members_array],
                    )
                } else {
                    runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[members_array])
                }
            } else if evaluated == 0 || evaluated == null {
                0
            } else if is_collection(evaluated) {
                collect_instances(evaluated, null).first().copied().unwrap_or(0)
            } else {
                evaluated
            };
            runtime::send(destination_instance, "setValue:forKey:", &[shaped, relationship_name]);
        }
    }
    true
}

/// Instantiates the policy class named on `mapping`, or base `NSEntityMigrationPolicy`.
pub(super) fn instantiate_policy(mapping: Id) -> Id {
    let class_name_object = runtime::send(mapping, "entityMigrationPolicyClassName", &[]);
    let base = runtime::class_named("NSEntityMigrationPolicy");
    let chosen = if class_name_object != 0 {
        let name = string::get(class_name_object);
        let direct = runtime::class_named(&name);
        if direct != 0 {
            direct
        } else {
            let swift = runtime::swift_class_named(&name);
            if swift != 0 {
                swift
            } else {
                base
            }
        }
    } else {
        base
    };
    let allocated = runtime::send(chosen, "alloc", &[]);
    counted::autorelease(runtime::send(allocated, "init", &[]))
}

/// Invokes one `NSEntityMigrationPolicy` step method and returns an error if it answered `NO`.
pub(super) fn call_policy_step(policy: Id, selector: &str, prefix_arguments: &[usize]) -> Result<(), Id> {
    let mut problem: Id = 0;
    let mut arguments = prefix_arguments.to_vec();
    arguments.push(std::ptr::addr_of_mut!(problem) as usize);
    let succeeded = runtime::send(policy, selector, &arguments) & 0xFF != 0;
    if succeeded {
        Ok(())
    } else {
        Err(if problem != 0 {
            problem
        } else {
            failure(
                errors::MIGRATION_POLICY_FAILED,
                &format!("Entity migration policy failed during {selector}."),
                &[],
            )
        })
    }
}

/// Fetches source instances for `mapping` via its `sourceExpression` or default entity fetch.
pub(super) fn fetch_source_instances(
    manager: Id,
    source_context: Id,
    mapping: Id,
    policy: Id,
    all_mappings: &[Id],
) -> Result<Vec<Id>, Id> {
    let source_expression = runtime::send(mapping, "sourceExpression", &[]);
    if source_expression != 0 {
        let variables = expression_variables(manager, 0, 0, mapping, 0, policy);
        let evaluated = runtime::send(source_expression, "expressionValueWithObject:context:", &[0, variables]);
        if evaluated != 0 {
            if runtime::is_kind_of(evaluated, runtime::class_named("NSFetchRequest")) {
                let mut problem: Id = 0;
                let fetched = runtime::send(
                    source_context,
                    "executeFetchRequest:error:",
                    &[evaluated, std::ptr::addr_of_mut!(problem) as usize],
                );
                if fetched == 0 {
                    return Err(if problem != 0 {
                        problem
                    } else {
                        failure(errors::MIGRATION_SOURCE_STORE, "Source fetch failed.", &[])
                    });
                }
                return Ok(items(fetched));
            }
            if is_collection(evaluated) {
                return Ok(relations::members(evaluated));
            }
        }
    }
    let source_name = runtime::send(mapping, "sourceEntityName", &[]);
    if source_name == 0 {
        return Ok(Vec::new());
    }
    let request = runtime::send(
        runtime::class_named("NSFetchRequest"),
        "fetchRequestWithEntityName:",
        &[source_name],
    );
    let source_entity = runtime::send(manager, "sourceEntityForEntityMapping:", &[mapping]);
    let subentity_mapped = source_entity != 0 && {
        items(runtime::send(source_entity, "subentities", &[]))
            .iter()
            .any(|&sub| {
                let sub_name = string::get(runtime::send(sub, "name", &[]));
                all_mappings.iter().any(|&other| {
                    let other_name = runtime::send(other, "sourceEntityName", &[]);
                    other_name != 0 && string::get(other_name) == sub_name
                })
            })
    };
    if subentity_mapped {
        runtime::send(request, "setIncludesSubentities:", &[0]);
    }
    let mut problem: Id = 0;
    let fetched = runtime::send(
        source_context,
        "executeFetchRequest:error:",
        &[request, std::ptr::addr_of_mut!(problem) as usize],
    );
    if fetched == 0 {
        return Err(if problem != 0 {
            problem
        } else {
            failure(errors::MIGRATION_SOURCE_STORE, "Could not fetch source instances.", &[])
        });
    }
    Ok(items(fetched))
}
