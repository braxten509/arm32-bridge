//! `NSManagedObject`: one saved or new object with its values.
//!
//! Used by `super::register` and every part that works with objects. Uses `super::{accessors, cells, contexts,
//! descriptions, errors, fetching, names, relations, shapes, snapshots, state, validation}`, `core_data::{collections, string}`,
//! `shared::{counted, object}` and `apple_objects::runtime`.
//!
//! An object read from a store starts out empty (a "fault"): its values are filled in when one is first asked
//! for. Whatever is set is remembered as changed until the next save.
//!
//! Main parts, in order: `register`, finding and making objects (`object_for`, `adopt`), filling, reading and
//! writing fields, `mark`, and the methods.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::cells::{taken, to_object, wanted_class};
use super::errors::complain;
use super::shapes::{shape_of, Kind, Sort};
use super::state::{state, Cell, Held, Identity, Kept, Key, Row};
use super::{accessors, contexts, descriptions, fetching, names, relations, snapshots, telling, validation};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{capitalized, class_methods, define_class, did_change, methods, will_change};
use crate::apple::shared::stubs::return_nothing;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASS: &str = "NSManagedObject";
const SIZE: usize = 8;

/// Registers `NSManagedObject`.
pub(super) fn register() {
    let object = define_class(CLASS, "NSObject", SIZE);
    class_methods(
        object,
        &[
            ("contextShouldIgnoreUnmodeledPropertyChanges", yes as usize),
            ("automaticallyNotifiesObserversForKey:", tells_by_itself as usize),
            ("entity", class_entity as usize),
            ("fetchRequest", class_request as usize),
        ],
    );
    methods(
        object,
        &[
            ("initWithEntity:insertIntoManagedObjectContext:", init_object as usize),
            ("initWithContext:", init_with_context as usize),
            ("entity", entity_of as usize),
            ("objectID", object_id as usize),
            ("managedObjectContext", context_of as usize),
            ("valueForKey:", value_for_key as usize),
            ("setValue:forKey:", set_value_for_key as usize),
            ("primitiveValueForKey:", primitive_value as usize),
            ("setPrimitiveValue:forKey:", set_primitive_value as usize),
            ("changedValues", snapshots::changed_values as usize),
            ("changedValuesForCurrentEvent", snapshots::changed_values as usize),
            ("committedValuesForKeys:", snapshots::committed_values as usize),
            ("hasFaultForRelationshipNamed:", has_fault_for as usize),
            ("objectIDsForRelationshipNamed:", object_ids_for as usize),
            ("isFault", is_fault as usize),
            ("isInserted", is_inserted as usize),
            ("isUpdated", is_updated as usize),
            ("isDeleted", is_deleted as usize),
            ("hasChanges", has_changes as usize),
            ("hasPersistentChangedValues", has_saved_changes as usize),
            ("faultingState", faulting_state as usize),
            ("willAccessValueForKey:", will_access as usize),
            ("didAccessValueForKey:", return_nothing as usize),
            ("awakeFromInsert", return_nothing as usize),
            ("awakeFromFetch", return_nothing as usize),
            ("awakeFromSnapshotEvents:", return_nothing as usize),
            ("willSave", return_nothing as usize),
            ("didSave", return_nothing as usize),
            ("prepareForDeletion", return_nothing as usize),
            ("willTurnIntoFault", return_nothing as usize),
            ("didTurnIntoFault", return_nothing as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
        ],
    );
    runtime::on_object_finished(finished);
}

/// The entity's fields tell their observers themselves, whoever writes the setter.
extern "C" fn tells_by_itself(class: Class, _: Sel, key: Id) -> bool {
    key == 0 || !accessors::has_field(class, &string::get(key))
}

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

/// A 32-bit game's object that no context holds is gone.
fn finished(object: Id) {
    let gone = {
        let mut state = state();
        let gone = state.objects.remove(&object);
        if let Some(held) = &gone {
            state.context(held.context).registered.remove(&held.key);
        }
        gone
    };
    drop(gone);
}

// ----- Finding and making objects -----

pub(super) fn key_of_either(object: Id) -> Key {
    if let Some(held) = state().objects.get(&object) {
        return held.key;
    }
    names::key_of(object)
}

/// The object for a key in a context: the one it has, or an empty one to be filled later.
pub(super) fn object_for(context: Id, key: Key) -> Id {
    let (known, entity) = {
        let state = state();
        let known = state
            .contexts
            .get(&context)
            .and_then(|context| context.registered.get(&key));
        (known.copied(), state.identity(key).entity)
    };
    if let Some(known) = known {
        return known;
    }
    if context == 0 {
        return 0;
    }
    let class = descriptions::object_class(entity);
    let object = runtime::send(class, "alloc", &[]);
    if object == 0 {
        return 0;
    }
    let (model, shape) = shape_of(entity);
    accessors::complete(class, &model.shapes[shape]);
    let held = Held {
        key,
        shape,
        context,
        full: false,
        values: vec![Cell::Nothing; model.shapes[shape].fields.len()],
        saved: None,
        inserted: false,
        deleted: false,
        changed: BTreeSet::new(),
        model,
    };
    let mut state = state();
    // The game's own `alloc` may have asked for the same one.
    if let Some(&known) = state.context(context).registered.get(&key) {
        drop(state);
        counted::release(object);
        return known;
    }
    state.objects.insert(object, held);
    // The context holds what `alloc` gave.
    state.context(context).registered.insert(key, object);
    object
}

/// Makes `this` a new object of an entity, in no context.
fn begin(this: Id, entity: Id) {
    let (model, shape) = shape_of(entity);
    let class = runtime::lock().class_of(this);
    accessors::complete(class, &model.shapes[shape]);
    let values = model.shapes[shape].fields.iter().map(|field| match &field.sort {
        Sort::Attribute { default, .. } => Kept::cell(*default),
        Sort::Link(link) if link.many => Cell::Many(Arc::default()),
        _ => Cell::Nothing,
    });
    let values = values.collect();
    let mut state = state();
    let key = state.new_key(Identity {
        object: 0,
        entity,
        store: 0,
        root: model.shapes[shape].root,
        number: 0,
    });
    let held = Held {
        key,
        shape,
        context: 0,
        full: true,
        values,
        saved: None,
        inserted: false,
        deleted: false,
        changed: BTreeSet::new(),
        model,
    };
    state.objects.insert(this, held);
    state.context(0).registered.insert(key, this);
}

// ----- Values -----

/// Fills in an object's values if they aren't there yet; false if it is no longer in its store.
pub(super) fn fill(object: Id) -> bool {
    let (context, key) = match state().objects.get(&object) {
        None => return false,
        // One that was deleted and saved has nothing any more.
        Some(held) if held.full || held.context == 0 => return true,
        Some(held) => (held.context, held.key),
    };
    let Some(row) = contexts::row_for(context, key) else {
        // Somebody else deleted it. A game may choose to be stopped then.
        if runtime::send(context, "shouldDeleteInaccessibleFaults", &[]) & 0xFF != 0 {
            let mut state = state();
            if let Some(held) = state.objects.get_mut(&object) {
                (held.full, held.deleted) = (true, true);
            }
            return true;
        }
        let name = string::describe(names::name_of(key));
        complain(
            "NSObjectInaccessibleException",
            format!("CoreData could not fulfill a fault for '{name}'"),
        );
        return false;
    };
    take_row(object, row);
    runtime::send(object, "awakeFromFetch", &[]);
    // What a game sets there doesn't count as a change.
    let mut state = state();
    if let Some(held) = state.objects.get_mut(&object) {
        held.changed.clear();
    }
    state.context(context).news.updated.remove(object);
    true
}

pub(super) fn take_row(object: Id, row: Arc<Row>) {
    let mut state = state();
    if let Some(held) = state.objects.get_mut(&object) {
        let cells = row.cells.iter().enumerate();
        held.values = cells.map(|(place, cell)| held.shape().filled(place, cell)).collect();
        held.saved = Some(row);
        held.full = true;
    }
}

/// The objects at the other end of a relationship to many.
pub(super) fn linked(object: Id, place: usize) -> Vec<Id> {
    let (context, list) = {
        let state = state();
        match state
            .objects
            .get(&object)
            .map(|held| (held.context, &held.values[place]))
        {
            Some((context, Cell::Many(list))) => (context, list.clone()),
            _ => return Vec::new(),
        }
    };
    list.iter()
        .map(|&key| object_for(context, key))
        .filter(|&object| object != 0)
        .collect()
}

/// The value of a field as the game gets it.
pub(super) fn read(object: Id, place: usize) -> Id {
    if !fill(object) {
        return 0;
    }
    enum How {
        Attribute(Kind, String),
        One,
        Many(bool),
        Search(Id),
    }
    let (cell, how, context) = {
        let state = state();
        let Some(held) = state.objects.get(&object) else {
            return 0;
        };
        let field = &held.shape().fields[place];
        let how = match &field.sort {
            Sort::Attribute { kind, transformer, .. } => How::Attribute(*kind, transformer.clone()),
            Sort::Link(link) if link.many => How::Many(link.ordered),
            Sort::Link(_) => How::One,
            Sort::Search => How::Search(field.property),
        };
        (held.values[place].clone(), how, held.context)
    };
    match how {
        How::Attribute(kind, transformer) => {
            if let Cell::Object(kept) = &cell {
                counted::keep(kept.0);
                return counted::autorelease(kept.0);
            }
            let made = to_object(&cell, kind, &transformer);
            // The same object the next time, too.
            let ready = Kept::cell(made);
            let old = {
                let mut state = state();
                let held = state.objects.get_mut(&object);
                held.filter(|held| held.values[place] == cell)
                    .map(|held| std::mem::replace(&mut held.values[place], ready))
            };
            drop(old);
            made
        }
        How::One => match cell {
            Cell::One(key) => object_for(context, key),
            _ => 0,
        },
        How::Many(ordered) => {
            let list = counted::autorelease(collections::array_from(&linked(object, place)));
            if ordered {
                runtime::send(runtime::class_named("NSOrderedSet"), "orderedSetWithArray:", &[list])
            } else {
                runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[list])
            }
        }
        How::Search(property) => fetching::stored_search(object, context, property),
    }
}

/// Sets a field to what the game gives.
pub(super) fn write(object: Id, place: usize, value: Id) {
    if !fill(object) {
        return;
    }
    let found = {
        let state = state();
        let held = state.objects.get(&object);
        held.map(|held| {
            let field = &held.shape().fields[place];
            (field.sort.clone(), field.name.clone())
        })
    };
    let Some((sort, name)) = found else {
        return;
    };
    match sort {
        Sort::Attribute { kind, .. } => {
            let cell = taken(value, kind);
            if cell != Cell::Nothing && !is_right_class(value, kind, &name) {
                return;
            }
            let old = {
                let mut state = state();
                let held = state.objects.get_mut(&object);
                held.map(|held| std::mem::replace(&mut held.values[place], cell))
            };
            drop(old);
            mark(object, place);
        }
        Sort::Link(link) if link.many => relations::link_many(object, place, &relations::members(value)),
        Sort::Link(_) => relations::link_one(object, place, value),
        Sort::Search => {}
    }
}

/// The same without telling the other end of a relationship, which `setPrimitiveValue:forKey:` leaves to the game.
pub(super) fn write_quietly(object: Id, place: usize, value: Id) {
    if !fill(object) {
        return;
    }
    if is_link(object, place) {
        relations::link_quietly(object, place, value);
    } else {
        write(object, place, value);
    }
}

fn is_link(object: Id, place: usize) -> bool {
    ask(object, |held| held.shape().fields[place].link().is_some()).unwrap_or(false)
}

fn is_right_class(value: Id, kind: Kind, name: &str) -> bool {
    let Some(wanted) = wanted_class(kind) else {
        return true;
    };
    if runtime::is_kind_of(value, runtime::class_named(wanted))
        // A plain number may stand for a decimal one.
        || (kind == Kind::Decimal && collections::is_number(value))
    {
        return true;
    }
    complain(
        "NSInvalidArgumentException",
        format!(
            "Unacceptable type of value for attribute: property = \"{name}\"; desired type = {wanted}; given type = {}; value = {}.",
            string::describe_class_of(value),
            string::describe(value)
        ),
    );
    false
}

/// Notes that a field was changed.
pub(super) fn mark(object: Id, place: usize) {
    let context = {
        let mut state = state();
        let Some(held) = state.objects.get_mut(&object) else {
            return;
        };
        held.changed.insert(place);
        let context = held.context;
        if context == 0 {
            return;
        }
        let known = state.context(context);
        known.touched.add(object);
        known.news.updated.add(object);
        context
    };
    telling::tell_later(context);
}

// ----- Methods: making -----

extern "C" fn init_object(this: Id, _: Sel, entity: Id, context: Id) -> Id {
    if entity == 0 {
        complain(
            "NSInvalidArgumentException",
            "An NSManagedObject of class 'NSManagedObject' must have a valid NSEntityDescription.".into(),
        );
        return 0;
    }
    begin(this, entity);
    if context != 0 {
        contexts::take_in(context, this);
    }
    this
}

extern "C" fn init_with_context(this: Id, _: Sel, context: Id) -> Id {
    let class = runtime::lock().class_of(this);
    let entity = contexts::entity_of_class(class, context);
    runtime::send(
        this,
        "initWithEntity:insertIntoManagedObjectContext:",
        &[entity, context],
    )
}

extern "C" fn class_entity(class: Class, _: Sel) -> Id {
    contexts::entity_of_class(class, 0)
}

extern "C" fn class_request(class: Class, _: Sel) -> Id {
    let request = runtime::send(runtime::class_named("NSFetchRequest"), "alloc", &[]);
    let request = counted::autorelease(runtime::send(request, "init", &[]));
    let entity = runtime::send(class, "entity", &[]);
    if entity != 0 {
        runtime::send(request, "setEntity:", &[entity]);
        runtime::send(request, "setEntityName:", &[runtime::send(entity, "name", &[])]);
    }
    request
}

// ----- Methods: questions -----

pub(super) fn ask<Answer>(this: Id, question: impl FnOnce(&Held) -> Answer) -> Option<Answer> {
    state().objects.get(&this).map(question)
}

extern "C" fn entity_of(this: Id, _: Sel) -> Id {
    ask(this, |held| held.shape().entity).unwrap_or(0)
}

extern "C" fn object_id(this: Id, _: Sel) -> Id {
    names::name_of(ask(this, |held| held.key).unwrap_or(0))
}

extern "C" fn context_of(this: Id, _: Sel) -> Id {
    ask(this, |held| held.context).unwrap_or(0)
}

extern "C" fn is_fault(this: Id, _: Sel) -> bool {
    ask(this, |held| !held.full).unwrap_or(false)
}

extern "C" fn is_inserted(this: Id, _: Sel) -> bool {
    ask(this, |held| held.inserted && !held.deleted).unwrap_or(false)
}

extern "C" fn is_updated(this: Id, _: Sel) -> bool {
    ask(this, |held| !held.inserted && !held.deleted && !held.changed.is_empty()).unwrap_or(false)
}

extern "C" fn is_deleted(this: Id, _: Sel) -> bool {
    ask(this, |held| held.deleted).unwrap_or(false)
}

extern "C" fn has_changes(this: Id, _: Sel) -> bool {
    ask(this, Held::touched).unwrap_or(false)
}

/// Whether a field that is saved has another value than the saved one.
extern "C" fn has_saved_changes(this: Id, _: Sel) -> bool {
    !really_changed(this).is_empty()
}

extern "C" fn faulting_state(this: Id, _: Sel) -> usize {
    usize::from(is_fault(this, 0 as Sel))
}

/// The changed fields whose value really is another one.
pub(super) fn really_changed(this: Id) -> Vec<usize> {
    let Some((changed, saved, model, shape)) = ask(this, |held| {
        (held.changed.clone(), held.saved.clone(), held.model.clone(), held.shape)
    }) else {
        return Vec::new();
    };
    let fields = &model.shapes[shape].fields;
    changed
        .into_iter()
        .filter(|&place| fields[place].saved())
        .filter(|&place| match &saved {
            Some(row) => validation::plain_value(this, place) != row.cells[place],
            None => true,
        })
        .collect()
}

fn place_of(this: Id, key: Id) -> Option<usize> {
    if key == 0 {
        return None;
    }
    let name = string::get(key);
    ask(this, |held| held.shape().place(&name)).flatten()
}

fn unknown_key(this: Id, method: &str, key: Id) {
    complain(
        "NSUnknownKeyException",
        format!(
            "[<{} {this:#x}> {method}]: the entity {} is not key value coding-compliant for the key \"{}\".",
            string::describe_class_of(this),
            ask(this, |held| held.shape().name.clone()).unwrap_or_default(),
            string::describe(key)
        ),
    );
}

/// `NSObject`'s own way to do it.
fn usual(selector: Sel) -> usize {
    let object = runtime::class_named("NSObject");
    runtime::lock().lookup(object, selector).unwrap_or(0)
}

/// A value of an object that is still empty, straight from its row: a search doesn't fill what it only looks at.
/// `None` when the object has to be asked itself.
fn glimpse(this: Id, key: Id) -> Option<Id> {
    let place = place_of(this, key)?;
    let (context, name, model, shape) = ask(this, |held| {
        (!held.full).then(|| (held.context, held.key, held.model.clone(), held.shape))
    })
    .flatten()?;
    let shape = &model.shapes[shape];
    let row = contexts::row_for(context, name).filter(|_| context != 0)?;
    match (&shape.fields[place].sort, shape.filled(place, &row.cells[place])) {
        (Sort::Attribute { kind, transformer, .. }, cell) if shape.fields[place].saved() => {
            let made = to_object(&cell, *kind, transformer);
            if made != 0 && matches!(cell, Cell::Object(_)) {
                counted::keep(made);
                counted::autorelease(made);
            }
            Some(made)
        }
        (Sort::Link(link), Cell::One(key)) if !link.many => Some(object_for(context, key)),
        (Sort::Link(link), Cell::Nothing) if !link.many => Some(0),
        _ => None,
    }
}

extern "C" fn value_for_key(this: Id, selector: Sel, key: Id) -> Id {
    if fetching::is_searching() {
        if let Some(value) = glimpse(this, key) {
            return value;
        }
    }
    let place = place_of(this, key).filter(|_| {
        let name = string::get(key);
        let class = runtime::lock().class_of(this);
        let big = capitalized(&name);
        let own = [name, format!("get{big}"), format!("is{big}")];
        !own.iter()
            .any(|name| accessors::is_written_by_game(class, runtime::sel(name)))
    });
    if let Some(place) = place {
        return read(this, place);
    }
    // SAFETY: the method has just this shape.
    let usual: extern "C" fn(Id, Sel, Id) -> Id = unsafe { std::mem::transmute(usual(selector)) };
    usual(this, selector, key)
}

extern "C" fn set_value_for_key(this: Id, selector: Sel, value: Id, key: Id) {
    let null = runtime::send(runtime::class_named("NSNull"), "null", &[]);
    let value = if value == null { 0 } else { value };
    let place = place_of(this, key).filter(|_| {
        let class = runtime::lock().class_of(this);
        let setter = format!("set{}:", capitalized(&string::get(key)));
        !accessors::is_written_by_game(class, runtime::sel(&setter))
    });
    if let Some(place) = place {
        let name = string::get(key);
        will_change(this, &name);
        write(this, place, value);
        did_change(this, &name);
        return;
    }
    // SAFETY: the method has just this shape.
    let usual: extern "C" fn(Id, Sel, Id, Id) = unsafe { std::mem::transmute(usual(selector)) };
    usual(this, selector, value, key);
}

extern "C" fn primitive_value(this: Id, _: Sel, key: Id) -> Id {
    match place_of(this, key) {
        Some(place) => read(this, place),
        None => {
            unknown_key(this, "primitiveValueForKey:", key);
            0
        }
    }
}

extern "C" fn set_primitive_value(this: Id, _: Sel, value: Id, key: Id) {
    match place_of(this, key) {
        Some(place) => write_quietly(this, place, value),
        None => unknown_key(this, "setPrimitiveValue:forKey:", key),
    }
}

extern "C" fn will_access(this: Id, _: Sel, _key: Id) {
    fill(this);
}

extern "C" fn has_fault_for(this: Id, _: Sel, _key: Id) -> bool {
    is_fault(this, 0 as Sel)
}

extern "C" fn object_ids_for(this: Id, _: Sel, key: Id) -> Id {
    let place = place_of(this, key).filter(|_| fill(this));
    let keys = place.and_then(|place| {
        ask(this, |held| match &held.values[place] {
            Cell::One(key) => vec![*key],
            Cell::Many(list) => list.to_vec(),
            _ => Vec::new(),
        })
    });
    let ids: Vec<Id> = keys.unwrap_or_default().into_iter().map(names::name_of).collect();
    counted::autorelease(collections::array_from(&ids))
}

/// The same object, or (while searching) one that stands for the same saved object.
extern "C" fn hash(this: Id, _: Sel) -> usize {
    ask(this, |held| held.key as usize).unwrap_or(this)
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    // A search may name an object by its `NSManagedObjectID`, or by its twin of another context.
    this == other || (fetching::is_searching() && other != 0 && key_of_either(this) == key_of_either(other))
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let class = string::describe_class_of(this);
    let Some((name, key, full)) = ask(this, |held| (held.shape().name.clone(), held.key, held.full)) else {
        return counted::autorelease(string::make(&format!("<{class}: {this:#x}>")));
    };
    let id = string::describe(names::name_of(key));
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
