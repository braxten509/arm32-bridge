//! What an object's values are now, and what they were when last saved, as dictionaries.
//!
//! Used by `super::objects`. Uses `super::{cells, objects, shapes, state}`, `core_data::{collections, string}` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `changed_values` and `committed_values`.

use super::cells::to_object;
use super::objects::{ask, fill, object_for, read};
use super::shapes::Sort;
use super::state::Cell;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};

fn dictionary(pairs: Vec<(String, Id)>) -> Id {
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let pairs: Vec<(Id, Id)> = pairs
        .into_iter()
        .map(|(name, value)| {
            (
                counted::autorelease(string::make(&name)),
                if value == 0 { null } else { value },
            )
        })
        .collect();
    counted::autorelease(collections::dictionary_from(&pairs))
}

pub(super) extern "C" fn changed_values(this: Id, _: Sel) -> Id {
    let changed = ask(this, |held| {
        let name = |place: usize| held.shape().fields[place].name.clone();
        held.changed
            .iter()
            .map(|&place| (place, name(place)))
            .collect::<Vec<_>>()
    });
    let pairs = changed.unwrap_or_default().into_iter();
    dictionary(pairs.map(|(place, name)| (name, read(this, place))).collect())
}

/// The values as they were last read or saved.
pub(super) extern "C" fn committed_values(this: Id, _: Sel, keys: Id) -> Id {
    if !fill(this) {
        return dictionary(Vec::new());
    }
    let wanted: Option<Vec<String>> =
        (keys != 0).then(|| collections::array_items(keys).into_iter().map(string::get).collect());
    let Some((context, saved, model, shape)) = ask(this, |held| {
        (held.context, held.saved.clone(), held.model.clone(), held.shape)
    }) else {
        return dictionary(Vec::new());
    };
    let Some(saved) = saved else {
        return dictionary(Vec::new());
    };
    let fields = model.shapes[shape].fields.iter().zip(&saved.cells);
    let fields = fields.filter(|(field, _)| wanted.as_ref().is_none_or(|wanted| wanted.contains(&field.name)));
    dictionary(
        fields
            .map(|(field, cell)| {
                let value = match (&field.sort, cell) {
                    (Sort::Attribute { kind, transformer, .. }, cell) => to_object(cell, *kind, transformer),
                    (_, Cell::One(key)) => object_for(context, *key),
                    (Sort::Link(link), cell) if link.many => {
                        let keys = match cell {
                            Cell::Many(list) => list.as_slice(),
                            _ => &[],
                        };
                        let list: Vec<Id> = keys.iter().map(|&key| object_for(context, key)).collect();
                        let list = counted::autorelease(collections::array_from(&list));
                        if link.ordered {
                            runtime::send(runtime::class_named("NSOrderedSet"), "orderedSetWithArray:", &[list])
                        } else {
                            runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[list])
                        }
                    }
                    _ => 0,
                };
                (field.name.clone(), value)
            })
            .collect(),
    )
}

/// Human-readable description of a managed object (`-description`).
pub(super) extern "C" fn description(this: Id, _: Sel) -> Id {
    let class = string::describe_class_of(this);
    let Some((name, key, full)) = ask(this, |held| (held.shape().name.clone(), held.key, held.full)) else {
        return counted::autorelease(string::make(&format!("<{class}: {this:#x}>")));
    };
    let id = string::describe(super::names::name_of(key));
    let values = if full {
        let values = ask(this, |held| {
            let fields = held.shape().fields.iter().enumerate();
            fields
                .filter(|(_, field)| matches!(field.sort, Sort::Attribute { .. }))
                .map(|(place, field)| (field.name.clone(), place))
                .collect::<Vec<_>>()
        });
        let lines = values.unwrap_or_default().into_iter().map(|(name, place)| {
            let value = match read(this, place) {
                0 => "nil".to_string(),
                value => string::describe(value),
            };
            format!("    {name} = {value};\n")
        });
        format!("{{\n{}}}", lines.collect::<String>())
    } else {
        "<fault>".to_string()
    };
    counted::autorelease(string::make(&format!(
        "<{class}: {this:#x}> (entity: {name}; id: {id}; data: {values})"
    )))
}

/// Object IDs for a named relationship (`-objectIDsForRelationshipNamed:`).
pub(super) extern "C" fn object_ids_for(this: Id, _: Sel, key: Id) -> Id {
    let place = super::objects::place_of(this, key).filter(|_| fill(this));
    if let Some(place) = place {
        super::objects::fill_relationship(this, place);
    }
    let keys = place.and_then(|place| {
        ask(this, |held| match &held.values[place] {
            Cell::One(key) => vec![*key],
            Cell::Many(list) => list.to_vec(),
            _ => Vec::new(),
        })
    });
    let ids: Vec<Id> = keys
        .unwrap_or_default()
        .into_iter()
        .map(super::names::name_of)
        .collect();
    counted::autorelease(collections::array_from(&ids))
}
