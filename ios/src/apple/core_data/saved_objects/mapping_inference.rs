//! Inferred lightweight `NSMappingModel` generation between two `NSManagedObjectModel` versions.
//!
//! Used by `super::{mapping, store_migration}`. Uses `super::{errors, mapping, models, shapes}`,
//! `core_data::collections`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `infer_mapping_model`, entity matching, attribute and relationship
//! property-mapping builders, and attribute type compatibility checks.

use std::collections::{HashMap, HashSet};

use super::errors::{self, failure};
use super::mapping::{array, new_object, text, MAPPING_ADD, MAPPING_COPY, MAPPING_REMOVE, MAPPING_TRANSFORM};
use super::models;
use super::shapes::{Field, Kind, Sort};
use crate::apple::core_data::collections;
use crate::apple_objects::runtime::{self, Id};

/// Builds an inferred lightweight `NSMappingModel` between two models, or returns
/// `NSInferredMappingModelError` (134190) if automatic inference is not possible.
pub(super) fn infer_mapping_model(source_model: Id, destination_model: Id) -> Result<Id, Id> {
    if source_model == 0 || destination_model == 0 {
        return Err(failure(
            errors::INFERRED_MAPPING_FAILED,
            "Source and destination models are required to infer a mapping model.",
            &[],
        ));
    }
    let source_shapes = models::shapes_of(source_model);
    let destination_shapes = models::shapes_of(destination_model);
    let source_hashes = runtime::send(source_model, "entityVersionHashesByName", &[]);
    let destination_hashes = runtime::send(destination_model, "entityVersionHashesByName", &[]);

    let mut matched_source: HashMap<usize, usize> = HashMap::new();
    let mut used_source: HashSet<usize> = HashSet::new();
    for (destination_place, destination_shape) in destination_shapes.shapes.iter().enumerate() {
        let exact = source_shapes
            .named(&destination_shape.name)
            .filter(|source_place| !used_source.contains(source_place));
        let renamed = source_shapes.shapes.iter().position(|source_shape| {
            let place = source_shapes.named(&source_shape.name).unwrap_or(usize::MAX);
            !used_source.contains(&place)
                && (destination_shape.before == source_shape.name || destination_shape.before == source_shape.before)
        });
        if let Some(source_place) = exact.or(renamed) {
            matched_source.insert(destination_place, source_place);
            used_source.insert(source_place);
        }
    }

    let mut mapping_names_by_destination: HashMap<usize, String> = HashMap::new();
    for (destination_place, destination_shape) in destination_shapes.shapes.iter().enumerate() {
        let name = match matched_source.get(&destination_place) {
            Some(&source_place) => format!(
                "{}To{}",
                source_shapes.shapes[source_place].name, destination_shape.name
            ),
            None => format!("Add{}", destination_shape.name),
        };
        mapping_names_by_destination.insert(destination_place, name);
    }

    let mut entity_mappings = Vec::new();
    for (destination_place, destination_shape) in destination_shapes.shapes.iter().enumerate() {
        let entity_mapping = new_object("NSEntityMapping");
        runtime::send(
            entity_mapping,
            "setName:",
            &[text(&mapping_names_by_destination[&destination_place])],
        );
        runtime::send(
            entity_mapping,
            "setDestinationEntityName:",
            &[text(&destination_shape.name)],
        );
        let destination_hash = collections::dictionary_get(destination_hashes, text(&destination_shape.name));
        runtime::send(entity_mapping, "setDestinationEntityVersionHash:", &[destination_hash]);

        let Some(&source_place) = matched_source.get(&destination_place) else {
            runtime::send(entity_mapping, "setMappingType:", &[MAPPING_ADD]);
            entity_mappings.push(entity_mapping);
            continue;
        };

        let source_shape = &source_shapes.shapes[source_place];
        runtime::send(entity_mapping, "setSourceEntityName:", &[text(&source_shape.name)]);
        let source_hash = collections::dictionary_get(source_hashes, text(&source_shape.name));
        runtime::send(entity_mapping, "setSourceEntityVersionHash:", &[source_hash]);
        let identical = source_shape.name == destination_shape.name
            && source_hash != 0
            && destination_hash != 0
            && runtime::send(source_hash, "isEqual:", &[destination_hash]) & 0xFF != 0;
        runtime::send(
            entity_mapping,
            "setMappingType:",
            &[if identical { MAPPING_COPY } else { MAPPING_TRANSFORM }],
        );

        let mut attribute_mappings = Vec::new();
        let mut relationship_mappings = Vec::new();
        for destination_field in &destination_shape.fields {
            if !destination_field.saved() {
                continue;
            }
            let source_field = find_source_field(&source_shape.fields, destination_field);
            match &destination_field.sort {
                Sort::Attribute { kind, default, .. } => {
                    let property_mapping = build_attribute_mapping(
                        destination_field,
                        *kind,
                        *default,
                        source_field,
                        &destination_shape.name,
                    )?;
                    if property_mapping != 0 {
                        attribute_mappings.push(property_mapping);
                    }
                }
                Sort::Link(destination_link) => {
                    let property_mapping = build_relationship_mapping(
                        destination_field,
                        destination_link.to,
                        source_field,
                        &matched_source,
                        &mapping_names_by_destination,
                        &destination_shape.name,
                    )?;
                    if property_mapping != 0 {
                        relationship_mappings.push(property_mapping);
                    }
                }
                Sort::Search => {}
            }
        }
        runtime::send(entity_mapping, "setAttributeMappings:", &[array(&attribute_mappings)]);
        runtime::send(
            entity_mapping,
            "setRelationshipMappings:",
            &[array(&relationship_mappings)],
        );
        entity_mappings.push(entity_mapping);
    }

    for (source_place, source_shape) in source_shapes.shapes.iter().enumerate() {
        if used_source.contains(&source_place) {
            continue;
        }
        let entity_mapping = new_object("NSEntityMapping");
        runtime::send(
            entity_mapping,
            "setName:",
            &[text(&format!("Remove{}", source_shape.name))],
        );
        runtime::send(entity_mapping, "setMappingType:", &[MAPPING_REMOVE]);
        runtime::send(entity_mapping, "setSourceEntityName:", &[text(&source_shape.name)]);
        let source_hash = collections::dictionary_get(source_hashes, text(&source_shape.name));
        runtime::send(entity_mapping, "setSourceEntityVersionHash:", &[source_hash]);
        entity_mappings.push(entity_mapping);
    }

    let model = new_object("NSMappingModel");
    runtime::send(model, "setEntityMappings:", &[array(&entity_mappings)]);
    super::mapping::mark_inferred_mapping_model(model);
    Ok(model)
}

fn find_source_field<'a>(source_fields: &'a [Field], destination_field: &Field) -> Option<&'a Field> {
    source_fields
        .iter()
        .find(|field| field.name == destination_field.name)
        .or_else(|| {
            source_fields
                .iter()
                .find(|field| field.name == destination_field.before || field.before == destination_field.before)
        })
}

fn build_attribute_mapping(
    destination_field: &Field,
    destination_kind: Kind,
    default_value: Id,
    source_field: Option<&Field>,
    entity_name: &str,
) -> Result<Id, Id> {
    let property_mapping = new_object("NSPropertyMapping");
    runtime::send(property_mapping, "setName:", &[text(&destination_field.name)]);
    let expression = match source_field {
        Some(source_field) => {
            let Sort::Attribute { kind: source_kind, .. } = &source_field.sort else {
                return Err(failure(
                    errors::INFERRED_MAPPING_FAILED,
                    &format!(
                        "Cannot infer mapping for {entity_name}.{}: property changed between attribute and relationship.",
                        destination_field.name
                    ),
                    &[],
                ));
            };
            if !attribute_kinds_compatible(*source_kind, destination_kind) {
                return Err(failure(
                    errors::INFERRED_MAPPING_FAILED,
                    &format!(
                        "Cannot infer mapping for {entity_name}.{}: incompatible attribute types.",
                        destination_field.name
                    ),
                    &[],
                ));
            }
            if !destination_field.optional && source_field.optional && default_value == 0 {
                return Err(failure(
                    errors::INFERRED_MAPPING_FAILED,
                    &format!(
                        "Cannot infer mapping for {entity_name}.{}: optional attribute became required without a default value.",
                        destination_field.name
                    ),
                    &[],
                ));
            }
            source_key_path_expression(&source_field.name)
        }
        None => {
            if !destination_field.optional && default_value == 0 {
                return Err(failure(
                    errors::INFERRED_MAPPING_FAILED,
                    &format!(
                        "Cannot infer mapping for {entity_name}.{}: new non-optional attribute has no default value.",
                        destination_field.name
                    ),
                    &[],
                ));
            }
            if default_value == 0 {
                return Ok(0);
            }
            runtime::send(
                runtime::class_named("NSExpression"),
                "expressionForConstantValue:",
                &[default_value],
            )
        }
    };
    runtime::send(property_mapping, "setValueExpression:", &[expression]);
    Ok(property_mapping)
}

fn build_relationship_mapping(
    destination_field: &Field,
    destination_target: usize,
    source_field: Option<&Field>,
    matched_source: &HashMap<usize, usize>,
    mapping_names: &HashMap<usize, String>,
    entity_name: &str,
) -> Result<Id, Id> {
    let Some(source_field) = source_field else {
        if !destination_field.optional {
            return Err(failure(
                errors::INFERRED_MAPPING_FAILED,
                &format!(
                    "Cannot infer mapping for {entity_name}.{}: new non-optional relationship.",
                    destination_field.name
                ),
                &[],
            ));
        }
        return Ok(0);
    };
    let Some(source_link) = source_field.link() else {
        return Err(failure(
            errors::INFERRED_MAPPING_FAILED,
            &format!(
                "Cannot infer mapping for {entity_name}.{}: property changed between attribute and relationship.",
                destination_field.name
            ),
            &[],
        ));
    };
    if matched_source.get(&destination_target) != Some(&source_link.to) {
        return Err(failure(
            errors::INFERRED_MAPPING_FAILED,
            &format!(
                "Cannot infer mapping for {entity_name}.{}: relationship target entity changed incompatibly.",
                destination_field.name
            ),
            &[],
        ));
    }
    let Some(target_mapping_name) = mapping_names.get(&destination_target) else {
        return Ok(0);
    };
    let property_mapping = new_object("NSPropertyMapping");
    runtime::send(property_mapping, "setName:", &[text(&destination_field.name)]);
    let expression_class = runtime::class_named("NSExpression");
    let manager_variable = runtime::send(expression_class, "expressionForVariable:", &[text("manager")]);
    let target_name_expression = runtime::send(
        expression_class,
        "expressionForConstantValue:",
        &[text(target_mapping_name)],
    );
    let source_value = source_key_path_expression(&source_field.name);
    let arguments = array(&[target_name_expression, source_value]);
    let expression = runtime::send(
        expression_class,
        "expressionForFunction:selectorName:arguments:",
        &[
            manager_variable,
            text("destinationInstancesForEntityMappingNamed:sourceInstances:"),
            arguments,
        ],
    );
    runtime::send(property_mapping, "setValueExpression:", &[expression]);
    Ok(property_mapping)
}

fn source_key_path_expression(field_name: &str) -> Id {
    let expression_class = runtime::class_named("NSExpression");
    let source_variable = runtime::send(expression_class, "expressionForVariable:", &[text("source")]);
    let path_constant = runtime::send(expression_class, "expressionForConstantValue:", &[text(field_name)]);
    let arguments = array(&[path_constant]);
    runtime::send(
        expression_class,
        "expressionForFunction:selectorName:arguments:",
        &[source_variable, text("valueForKeyPath:"), arguments],
    )
}

fn attribute_kinds_compatible(source_kind: Kind, destination_kind: Kind) -> bool {
    if source_kind == destination_kind {
        return true;
    }
    let is_numeric = |kind: Kind| matches!(kind, Kind::Whole | Kind::Real | Kind::Decimal | Kind::Flag);
    is_numeric(source_kind) && is_numeric(destination_kind)
}
