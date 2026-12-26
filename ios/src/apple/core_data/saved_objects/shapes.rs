//! A data model as Rust sees it: each entity with all its fields, its parent's too, ready to use.
//!
//! Used by every other part of `super`. Uses the description objects (`super::descriptions`) through
//! messages, `core_data::{collections, string}`, `super::state` and `apple_objects::runtime`.
//!
//! The description objects are read once, when a model is first used; a model can't be changed after that
//! on Apple's phones either.
//!
//! Main parts, in order: the types (`Kind`, `Link`, `Field`, `Shape`, `Model`), reading a whole model
//! (`Model::of`), and finding the shape of one entity (`shape_of`).

use std::collections::HashMap;
use std::sync::Arc;

use super::descriptions::own_properties;
use super::state::{state, Cell};
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::{self, Id};

/// `NSAttributeType`, sorted by how a value is stored.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Whole,
    Flag,
    Decimal,
    Real,
    Text,
    Date,
    Bytes,
    Uuid,
    Address,
    /// Turned into bytes by a value transformer.
    Transformed,
    /// Nothing that can be saved.
    Unknown,
}

impl Kind {
    fn of(number: usize) -> Kind {
        match number {
            100 | 200 | 300 => Kind::Whole,
            400 => Kind::Decimal,
            500 | 600 => Kind::Real,
            700 => Kind::Text,
            800 => Kind::Flag,
            900 => Kind::Date,
            1000 => Kind::Bytes,
            1100 => Kind::Uuid,
            1200 => Kind::Address,
            1800 => Kind::Transformed,
            _ => Kind::Unknown,
        }
    }
}

/// `NSDeleteRule`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Rule {
    NoAction,
    Nullify,
    Cascade,
    Deny,
}

/// A relationship to objects of another entity.
#[derive(Clone, Debug)]
pub(super) struct Link {
    /// The other entity's place in the model.
    pub(super) to: usize,
    pub(super) inverse: Option<String>,
    pub(super) many: bool,
    pub(super) ordered: bool,
    pub(super) least: usize,
    /// 0: no limit.
    pub(super) most: usize,
    pub(super) rule: Rule,
}

#[derive(Clone, Debug)]
pub(super) enum Sort {
    Attribute {
        kind: Kind,
        transformer: String,
        default: Id,
        /// Big data that may lie in a file of its own.
        apart: bool,
    },
    Link(Link),
    /// `NSFetchedPropertyDescription`: a stored search.
    Search,
}

#[derive(Clone, Debug)]
pub(super) struct Field {
    pub(super) name: String,
    /// The name it had in an earlier version of the model.
    pub(super) before: String,
    pub(super) property: Id,
    pub(super) optional: bool,
    pub(super) transient: bool,
    /// The entity that declares it (its place in the model).
    pub(super) owner: usize,
    pub(super) sort: Sort,
}

impl Field {
    pub(super) fn link(&self) -> Option<&Link> {
        match &self.sort {
            Sort::Link(link) => Some(link),
            _ => None,
        }
    }

    /// Whether its values are saved.
    pub(super) fn saved(&self) -> bool {
        !self.transient && !matches!(self.sort, Sort::Search)
    }
}

/// One entity.
pub(super) struct Shape {
    pub(super) entity: Id,
    pub(super) name: String,
    pub(super) before: String,
    pub(super) class_name: String,
    /// The topmost entity it descends from, whose table holds its rows.
    pub(super) root: usize,
    pub(super) parent: Option<usize>,
    /// Itself and every entity below it.
    pub(super) kin: Vec<usize>,
    pub(super) fields: Vec<Field>,
    places: HashMap<String, usize>,
    /// Its number in a store's file, from 1.
    pub(super) number: i64,
    /// Names of attributes no two objects may share.
    pub(super) unique: Vec<Vec<String>>,
}

impl Shape {
    pub(super) fn place(&self, name: &str) -> Option<usize> {
        self.places.get(name).copied()
    }

    /// A saved value as an object has it: a relationship to many is a list there, even without anything in it.
    pub(super) fn filled(&self, place: usize, cell: &Cell) -> Cell {
        match cell {
            Cell::Nothing if self.fields[place].link().is_some_and(|link| link.many) => Cell::Many(Arc::default()),
            _ => cell.clone(),
        }
    }
}

/// A set of entities that know each other.
pub(super) struct Model {
    pub(super) shapes: Vec<Shape>,
    by_name: HashMap<String, usize>,
    by_entity: HashMap<Id, usize>,
}

fn text(object: Id, message: &str) -> String {
    match runtime::send(object, message, &[]) {
        0 => String::new(),
        text => string::get(text),
    }
}

fn flag(object: Id, message: &str) -> bool {
    runtime::send(object, message, &[]) & 0xFF != 0
}

fn list(object: Id, message: &str) -> Vec<Id> {
    match runtime::send(object, message, &[]) {
        0 => Vec::new(),
        array => collections::array_items(array),
    }
}

/// The name an earlier version had, which is the name itself unless told otherwise.
fn earlier_name(object: Id, name: &str) -> String {
    let before = text(object, "renamingIdentifier");
    if before.is_empty() {
        name.to_string()
    } else {
        before
    }
}

/// Every entity that can be reached from these, parents before their children, by name.
fn all_reachable(start: &[Id]) -> Vec<Id> {
    let mut found: Vec<Id> = Vec::new();
    let mut waiting: Vec<Id> = start.to_vec();
    while let Some(entity) = waiting.pop() {
        if entity == 0 || found.contains(&entity) {
            continue;
        }
        found.push(entity);
        waiting.push(runtime::send(entity, "superentity", &[]));
        waiting.extend(list(entity, "subentities"));
        for property in own_properties(entity) {
            if runtime::responds(property, "destinationEntity") {
                waiting.push(runtime::send(property, "destinationEntity", &[]));
            }
        }
    }
    let mut named: Vec<(String, Id)> = found.iter().map(|&entity| (text(entity, "name"), entity)).collect();
    named.sort();
    let mut ordered = Vec::new();
    fn add_with_children(entity: Id, named: &[(String, Id)], ordered: &mut Vec<Id>) {
        if ordered.contains(&entity) {
            return;
        }
        ordered.push(entity);
        for &(_, child) in named {
            if runtime::send(child, "superentity", &[]) == entity {
                add_with_children(child, named, ordered);
            }
        }
    }
    for &(_, entity) in &named {
        if runtime::send(entity, "superentity", &[]) == 0 {
            add_with_children(entity, &named, &mut ordered);
        }
    }
    // Those that are left are each other's ancestors, which a model can't really have.
    for &(_, entity) in &named {
        add_with_children(entity, &named, &mut ordered);
    }
    ordered
}

fn read_field(property: Id, owner: usize, entities: &[Id]) -> Field {
    let name = text(property, "name");
    let sort = if runtime::responds(property, "attributeType") {
        Sort::Attribute {
            kind: Kind::of(runtime::send(property, "attributeType", &[])),
            transformer: text(property, "valueTransformerName"),
            default: runtime::send(property, "defaultValue", &[]),
            apart: flag(property, "allowsExternalBinaryDataStorage"),
        }
    } else if runtime::responds(property, "destinationEntity") {
        let target = runtime::send(property, "destinationEntity", &[]);
        let inverse = match runtime::send(property, "inverseRelationship", &[]) {
            0 => None,
            inverse => Some(text(inverse, "name")),
        };
        Sort::Link(Link {
            to: entities.iter().position(|&entity| entity == target).unwrap_or(owner),
            inverse,
            many: flag(property, "isToMany"),
            ordered: flag(property, "isOrdered"),
            least: runtime::send(property, "minCount", &[]),
            most: runtime::send(property, "maxCount", &[]),
            rule: match runtime::send(property, "deleteRule", &[]) {
                0 => Rule::NoAction,
                2 => Rule::Cascade,
                3 => Rule::Deny,
                _ => Rule::Nullify,
            },
        })
    } else {
        Sort::Search
    };
    Field {
        before: earlier_name(property, &name),
        name,
        property,
        optional: flag(property, "isOptional"),
        transient: flag(property, "isTransient"),
        owner,
        sort,
    }
}

/// The names in each of an entity's `uniquenessConstraints`.
fn read_unique(entity: Id) -> Vec<Vec<String>> {
    list(entity, "uniquenessConstraints")
        .into_iter()
        .map(|group| {
            let parts = collections::array_items(group).into_iter();
            parts
                .map(|part| {
                    if string::is_string(part) {
                        string::get(part)
                    } else {
                        text(part, "name")
                    }
                })
                .collect()
        })
        .collect()
}

impl Model {
    /// The model these entities and all they lead to make up.
    pub(super) fn of(start: &[Id]) -> Arc<Model> {
        let entities = all_reachable(start);
        let mut shapes: Vec<Shape> = Vec::new();
        for (place, &entity) in entities.iter().enumerate() {
            let parent = match runtime::send(entity, "superentity", &[]) {
                0 => None,
                // One that comes later would be its own ancestor.
                parent => entities[..place].iter().position(|&other| other == parent),
            };
            // Parents come first, so theirs is ready.
            let mut fields = parent.map_or_else(Vec::new, |parent| shapes[parent].fields.clone());
            let mut own: Vec<Field> = own_properties(entity)
                .into_iter()
                .map(|property| read_field(property, place, &entities))
                .collect();
            own.sort_by(|first, second| first.name.cmp(&second.name));
            for field in own {
                match fields.iter_mut().find(|known| known.name == field.name) {
                    Some(known) => *known = field,
                    None => fields.push(field),
                }
            }
            let name = text(entity, "name");
            shapes.push(Shape {
                entity,
                before: earlier_name(entity, &name),
                name,
                class_name: text(entity, "managedObjectClassName"),
                root: parent.map_or(place, |parent| shapes[parent].root),
                parent,
                kin: Vec::new(),
                places: fields
                    .iter()
                    .enumerate()
                    .map(|(place, field)| (field.name.clone(), place))
                    .collect(),
                fields,
                number: place as i64 + 1,
                unique: read_unique(entity),
            });
        }
        for place in 0..shapes.len() {
            let mut current = Some(place);
            while let Some(above) = current {
                shapes[above].kin.push(place);
                current = shapes[above].parent;
            }
        }
        let by_name = shapes
            .iter()
            .enumerate()
            .map(|(place, shape)| (shape.name.clone(), place))
            .collect();
        let by_entity = shapes
            .iter()
            .enumerate()
            .map(|(place, shape)| (shape.entity, place))
            .collect();
        Arc::new(Model {
            shapes,
            by_name,
            by_entity,
        })
    }

    pub(super) fn place_of(&self, entity: Id) -> Option<usize> {
        self.by_entity.get(&entity).copied()
    }

    pub(super) fn named(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }
}

/// Remembers a model for all its entities.
pub(super) fn remember(model: &Arc<Model>) {
    let mut state = state();
    for (place, shape) in model.shapes.iter().enumerate() {
        state.models.insert(shape.entity, (model.clone(), place));
    }
}

/// The model an entity belongs to and its place there.
pub(super) fn shape_of(entity: Id) -> (Arc<Model>, usize) {
    if let Some((model, place)) = state().models.get(&entity) {
        return (model.clone(), *place);
    }
    remember(&Model::of(&[entity]));
    let state = state();
    let (model, place) = &state.models[&entity];
    (model.clone(), *place)
}

/// What is known about an entity already.
pub(super) fn known(entity: Id) -> Option<Arc<Model>> {
    state().models.get(&entity).map(|(model, _)| model.clone())
}

/// Lets go of what is known about an entity that is being changed, and of all that know it.
pub(super) fn forget(entity: Id) {
    let mut state = state();
    if let Some((model, _)) = state.models.get(&entity).cloned() {
        state.models.retain(|_, (known, _)| !Arc::ptr_eq(known, &model));
    }
}
