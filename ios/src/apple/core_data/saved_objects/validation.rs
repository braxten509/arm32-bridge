//! Whether an object's values may be saved: the rules of its entity and the game's own (`validateName:error:`).
//!
//! Used by `super::{objects, register, saving}`. Uses `super::{cells, errors, objects, relations, shapes, state}`,
//! `core_data::{collections, predicate, string}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `plain_value`, `check` (all of an object), the rules for one value, and the
//! methods.

use super::cells::to_plain;
use super::errors::{self, failure, give};
use super::objects::{fill, linked, read};
use super::shapes::{Field, Rule, Sort};
use super::state::{state, Cell};
use crate::apple::core_data::{collections, predicate, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{capitalized, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    methods(
        runtime::class_named("NSManagedObject"),
        &[
            ("validateValue:forKey:error:", validate_value as usize),
            ("validateForInsert:", validate_all as usize),
            ("validateForUpdate:", validate_all as usize),
            ("validateForDelete:", validate_delete as usize),
        ],
    );
}

/// The value of a field as it is saved.
pub(super) fn plain_value(object: Id, place: usize) -> Cell {
    let found = {
        let state = state();
        let held = state.objects.get(&object);
        held.map(|held| (held.values[place].clone(), held.shape().fields[place].sort.clone()))
    };
    match found {
        Some((cell, Sort::Attribute { kind, transformer, .. })) => to_plain(&cell, kind, &transformer),
        Some((Cell::Many(list), _)) if list.is_empty() => Cell::Nothing,
        Some((cell, _)) => cell,
        None => Cell::Nothing,
    }
}

fn problem(object: Id, field: &str, value: Id, code: isize, sentence: &str) -> Id {
    let name = counted::autorelease(string::make(field));
    failure(
        code,
        sentence,
        &[
            ("NSValidationErrorObject", object),
            ("NSValidationErrorKey", name),
            ("NSValidationErrorValue", value),
        ],
    )
}

/// What a model says against a value; 0 if it is fine.
fn against_rules(object: Id, field: &Field, value: Id) -> Id {
    let name = &field.name;
    if let Some(link) = field.link().filter(|link| link.many) {
        let count = match value {
            0 => 0,
            list => runtime::send(list, "count", &[]),
        };
        if count == 0 && field.optional {
            return 0;
        }
        // A required list may be empty too, unless the model says how many it needs (asked Apple's).
        if count < link.least {
            return problem(
                object,
                name,
                value,
                errors::TOO_FEW,
                &format!("Too few items in “{name}”."),
            );
        }
        if link.most > 0 && count > link.most {
            return problem(
                object,
                name,
                value,
                errors::TOO_MANY,
                &format!("Too many items in “{name}”."),
            );
        }
        return 0;
    }
    if value == 0 {
        if field.optional || !field.saved() {
            return 0;
        }
        return problem(
            object,
            name,
            0,
            errors::VALUE_MISSING,
            &format!("{name} is a required value."),
        );
    }
    let list = |message: &str| match runtime::send(field.property, message, &[]) {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    let warnings = list("validationWarnings");
    for (place, rule) in list("validationPredicates").into_iter().enumerate() {
        if predicate::matches(rule, value) {
            continue;
        }
        // A warning is the number of an error, or words of the game's own.
        let warning = warnings.get(place).copied().unwrap_or(0);
        let (code, sentence) = if collections::is_number(warning) {
            (
                collections::number_as_i64(warning) as isize,
                format!("{name} is not valid."),
            )
        } else if warning != 0 && string::is_string(warning) {
            (errors::INVALID_VALUE, string::get(warning))
        } else {
            (errors::INVALID_VALUE, format!("{name} is not valid."))
        };
        return problem(object, name, value, code, &sentence);
    }
    0
}

fn fields_of(object: Id) -> Vec<(usize, Field)> {
    match state().objects.get(&object) {
        Some(held) => held.shape().fields.iter().cloned().enumerate().collect(),
        None => Vec::new(),
    }
}

/// One error for several.
pub(super) fn together(mut problems: Vec<Id>) -> Id {
    if problems.len() < 2 {
        return problems.pop().unwrap_or(0);
    }
    let list = counted::autorelease(collections::array_from(&problems));
    failure(
        errors::SEVERAL_INVALID,
        "Multiple validation errors occurred.",
        &[("NSDetailedErrors", list)],
    )
}

extern "C" fn validate_value(this: Id, _: Sel, value: *mut Id, key: Id, error: *mut Id) -> bool {
    let name = string::get(key);
    let own = format!("validate{}:error:", capitalized(&name));
    if runtime::responds(this, &own) {
        let fine = runtime::send(this, &own, &[value as usize, error as usize]) & 0xFF != 0;
        if !fine {
            return false;
        }
    }
    let Some((_, field)) = fields_of(this).into_iter().find(|(_, field)| field.name == name) else {
        return true;
    };
    let given = if value.is_null() {
        0
    } else {
        // SAFETY: a caller gives the place of a value.
        unsafe { *value }
    };
    match against_rules(this, &field, given) {
        0 => true,
        problem => {
            give(error, problem);
            false
        }
    }
}

extern "C" fn validate_all(this: Id, _: Sel, error: *mut Id) -> bool {
    let mut problems = Vec::new();
    for (place, field) in fields_of(this) {
        if matches!(field.sort, Sort::Search) {
            continue;
        }
        let before = read(this, place);
        let mut value = before;
        let mut problem: Id = 0;
        let key = counted::autorelease(string::make(&field.name));
        let fine = runtime::send(
            this,
            "validateValue:forKey:error:",
            &[
                std::ptr::addr_of_mut!(value) as usize,
                key,
                std::ptr::addr_of_mut!(problem) as usize,
            ],
        ) & 0xFF
            != 0;
        if !fine {
            problems.push(if problem == 0 {
                failure(errors::INVALID_VALUE, &format!("{} is not valid.", field.name), &[])
            } else {
                problem
            });
        } else if value != before {
            // A game's own check may put a better value in place.
            runtime::send(this, "setValue:forKey:", &[value, key]);
        }
    }
    if problems.is_empty() {
        return true;
    }
    give(error, together(problems));
    false
}

extern "C" fn validate_delete(this: Id, _: Sel, error: *mut Id) -> bool {
    if !fill(this) {
        return true;
    }
    for (place, field) in fields_of(this) {
        let Some(link) = field.link().filter(|link| link.rule == Rule::Deny) else {
            continue;
        };
        let others = if link.many {
            linked(this, place)
        } else {
            vec![read(this, place)]
        };
        let state = state();
        let remain = others
            .iter()
            .any(|other| state.objects.get(other).is_some_and(|held| !held.deleted));
        drop(state);
        if remain {
            let sentence = format!("Items cannot be deleted from {}.", field.name);
            give(error, problem(this, &field.name, 0, errors::DELETE_DENIED, &sentence));
            return false;
        }
    }
    true
}
