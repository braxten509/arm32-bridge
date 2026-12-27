//! Extended Foundation collection-difference, invocation, predicate, progress, stream, undo, and XML methods.
//!
//! Used by `super::foundation_extras::register` so `NSOrderedCollectionDifference`, `NSInvocation`,
//! `NSPredicate`, `NSProgress`, `NSStream`, `NSUndoManager`, `NSUnitConcentrationMass`, and
//! `NSXMLParser` expose their full public selector surface.
//!
//! Uses `crate::apple::core_data::{collections, data, invocation, string}`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: constants and undo user-info table, `register`, and the method handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, data, invocation, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{call_block, BlockHeader};

const NOT_FOUND: isize = isize::MAX;
const INSERT_CHANGE: isize = 0;
const REMOVE_CHANGE: isize = 1;

fn undo_user_info() -> &'static Mutex<HashMap<(Id, String), Id>> {
    static TABLE: OnceLock<Mutex<HashMap<(Id, String), Id>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers extended collection, invocation, predicate, progress, stream, undo, unit, and XML methods.
pub(super) fn register() {
    let change = runtime::class_named("NSOrderedCollectionChange");
    if change != 0 {
        methods(
            change,
            &[
                ("initWithObject:type:index:", change_init as usize),
                (
                    "initWithObject:type:index:associatedIndex:",
                    change_init_associated as usize,
                ),
            ],
        );
    }

    let difference = runtime::class_named("NSOrderedCollectionDifference");
    if difference != 0 {
        methods(
            difference,
            &[
                (
                    "initWithInsertIndexes:insertedObjects:removeIndexes:removedObjects:",
                    diff_init_indexes as usize,
                ),
                (
                    "initWithInsertIndexes:insertedObjects:removeIndexes:removedObjects:additionalChanges:",
                    diff_init_indexes_additional as usize,
                ),
                ("differenceByTransformingChangesWithBlock:", diff_transform as usize),
            ],
        );
    }

    let ordered_set = runtime::class_named("NSOrderedSet");
    if ordered_set != 0 {
        methods(
            ordered_set,
            &[("orderedSetByApplyingDifference:", ordered_set_apply_diff as usize)],
        );
    }

    let invocation_class = runtime::class_named("NSInvocation");
    if invocation_class != 0 {
        methods(invocation_class, &[("invokeUsingIMP:", invocation_invoke_imp as usize)]);
    }

    let predicate = runtime::class_named("NSPredicate");
    if predicate != 0 {
        methods(
            predicate,
            &[("allowEvaluationWithValidator:error:", predicate_validate as usize)],
        );
    }

    let process = runtime::class_named("NSProcessInfo");
    if process != 0 {
        methods(process, &[("isiOSAppOnVision", return_false as usize)]);
    }

    let progress = runtime::class_named("NSProgress");
    if progress != 0 {
        methods(
            progress,
            &[(
                "performAsCurrentWithPendingUnitCount:usingBlock:",
                progress_perform_current as usize,
            )],
        );
    }

    let stream = runtime::class_named("NSStream");
    if stream != 0 {
        class_methods(
            stream,
            &[(
                "getBoundStreamsWithBufferSize:inputStream:outputStream:",
                stream_get_bound as usize,
            )],
        );
    }

    let undo = runtime::class_named("NSUndoManager");
    if undo != 0 {
        methods(
            undo,
            &[
                ("undoCount", undo_count as usize),
                ("redoCount", redo_count as usize),
                ("setActionUserInfoValue:forKey:", undo_set_user_info as usize),
                ("undoActionUserInfoValueForKey:", undo_get_user_info as usize),
                ("redoActionUserInfoValueForKey:", undo_get_user_info as usize),
            ],
        );
    }

    let concentration = runtime::class_named("NSUnitConcentrationMass");
    if concentration != 0 {
        class_methods(
            concentration,
            &[("millimolesPerLiterWithGramsPerMole:", concentration_millimoles as usize)],
        );
    }

    let xml = runtime::class_named("NSXMLParser");
    if xml != 0 {
        methods(
            xml,
            &[
                ("allowedExternalEntityURLs", xml_allowed_urls as usize),
                ("setAllowedExternalEntityURLs:", xml_set_allowed_urls as usize),
            ],
        );
    }
}

extern "C" fn return_false(_this: Id, _: Sel) -> bool {
    false
}

// ----- Collections, Invocation, Predicate, Progress, Stream, Undo, Unit, XML -----

extern "C" fn change_init(this: Id, _: Sel, object: Id, kind: isize, index: usize) -> Id {
    change_init_associated(this, 0, object, kind, index, NOT_FOUND as usize)
}

extern "C" fn change_init_associated(this: Id, _: Sel, object: Id, kind: isize, index: usize, associated: usize) -> Id {
    property_set_object(this, "object", object);
    property_set(this, "changeType", kind as u64);
    property_set(this, "index", index as u64);
    property_set(this, "associatedIndex", associated as u64);
    this
}

fn index_set_positions(set: Id) -> Vec<usize> {
    let mut positions = Vec::new();
    if set == 0 {
        return positions;
    }
    let mut current = runtime::send(set, "firstIndex", &[]);
    while current != usize::MAX {
        positions.push(current);
        current = runtime::send(set, "indexGreaterThanIndex:", &[current]);
    }
    positions
}

extern "C" fn diff_init_indexes(
    this: Id,
    _: Sel,
    inserts: Id,
    inserted_objects: Id,
    removes: Id,
    removed_objects: Id,
) -> Id {
    diff_init_indexes_additional(this, 0, inserts, inserted_objects, removes, removed_objects, 0)
}

extern "C" fn diff_init_indexes_additional(
    this: Id,
    _: Sel,
    inserts: Id,
    inserted_objects: Id,
    removes: Id,
    removed_objects: Id,
    additional: Id,
) -> Id {
    let change_class = runtime::class_named("NSOrderedCollectionChange");
    let mut changes = Vec::new();
    let inserted_items = if inserted_objects == 0 {
        Vec::new()
    } else {
        collections::array_items(inserted_objects)
    };
    for (position, index) in index_set_positions(inserts).into_iter().enumerate() {
        let object = inserted_items.get(position).copied().unwrap_or(0);
        let item = runtime::send(
            change_class,
            "changeWithObject:type:index:",
            &[object, INSERT_CHANGE as usize, index],
        );
        changes.push(item);
    }
    let removed_items = if removed_objects == 0 {
        Vec::new()
    } else {
        collections::array_items(removed_objects)
    };
    for (position, index) in index_set_positions(removes).into_iter().enumerate() {
        let object = removed_items.get(position).copied().unwrap_or(0);
        let item = runtime::send(
            change_class,
            "changeWithObject:type:index:",
            &[object, REMOVE_CHANGE as usize, index],
        );
        changes.push(item);
    }
    if additional != 0 {
        changes.extend(collections::array_items(additional));
    }
    runtime::send(this, "initWithChanges:", &[collections::array_from(&changes)])
}

extern "C" fn diff_transform(this: Id, _: Sel, block: usize) -> Id {
    if block == 0 {
        return this;
    }
    let invoke: extern "C" fn(usize, Id) -> Id =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let removals = collections::array_items(runtime::send(this, "removals", &[]));
    let insertions = collections::array_items(runtime::send(this, "insertions", &[]));
    let mut transformed = Vec::with_capacity(removals.len() + insertions.len());
    for change in removals.into_iter().chain(insertions) {
        let next = invoke(block, change);
        if next != 0 {
            transformed.push(next);
        }
    }
    let instance = runtime::alloc_instance(runtime::class_named("NSOrderedCollectionDifference"));
    counted::autorelease(runtime::send(
        instance,
        "initWithChanges:",
        &[collections::array_from(&transformed)],
    ))
}

extern "C" fn ordered_set_apply_diff(this: Id, _: Sel, difference: Id) -> Id {
    let array = runtime::send(this, "array", &[]);
    let applied = runtime::send(array, "arrayByApplyingDifference:", &[difference]);
    if applied == 0 {
        return 0;
    }
    runtime::send(runtime::class_named("NSOrderedSet"), "orderedSetWithArray:", &[applied])
}

extern "C" fn invocation_invoke_imp(this: Id, _: Sel, implementation: usize) {
    if implementation == 0 {
        return;
    }
    let Some(arguments) = invocation::invocation_arguments(this) else {
        return;
    };
    let signature = runtime::send(this, "methodSignature", &[]);
    let count = runtime::send(signature, "numberOfArguments", &[]);
    if count < 2 {
        return;
    }
    let word = |index: usize| -> usize {
        arguments
            .get(index)
            .and_then(|bytes| bytes.get(..8))
            .map(|slice| usize::from_le_bytes(slice.try_into().unwrap()))
            .unwrap_or(0)
    };
    let result = match count {
        2 => {
            let call_two: extern "C" fn(usize, usize) -> usize = unsafe { std::mem::transmute(implementation) };
            call_two(word(0), word(1))
        }
        3 => {
            let call_three: extern "C" fn(usize, usize, usize) -> usize =
                unsafe { std::mem::transmute(implementation) };
            call_three(word(0), word(1), word(2))
        }
        4 => {
            let call_four: extern "C" fn(usize, usize, usize, usize) -> usize =
                unsafe { std::mem::transmute(implementation) };
            call_four(word(0), word(1), word(2), word(3))
        }
        5 => {
            let call_five: extern "C" fn(usize, usize, usize, usize, usize) -> usize =
                unsafe { std::mem::transmute(implementation) };
            call_five(word(0), word(1), word(2), word(3), word(4))
        }
        _ => {
            let call_six: extern "C" fn(usize, usize, usize, usize, usize, usize) -> usize =
                unsafe { std::mem::transmute(implementation) };
            call_six(word(0), word(1), word(2), word(3), word(4), word(5))
        }
    };
    let mut result_word = result;
    runtime::send(this, "setReturnValue:", &[(&mut result_word as *mut usize) as usize]);
}

extern "C" fn predicate_validate(this: Id, _: Sel, validator: Id, error_out: *mut Id) -> bool {
    if validator != 0 && runtime::responds(validator, "visitPredicate:error:") {
        let accepted = runtime::send(validator, "visitPredicate:error:", &[this, error_out as usize]) & 0xFF != 0;
        if !accepted {
            return false;
        }
    }
    runtime::send(this, "allowEvaluation", &[]);
    true
}

extern "C" fn progress_perform_current(this: Id, _: Sel, pending: i64, block: usize) {
    runtime::send(this, "becomeCurrentWithPendingUnitCount:", &[pending as usize]);
    if block != 0 {
        unsafe { call_block(block) };
    }
    runtime::send(this, "resignCurrent", &[]);
}

extern "C" fn stream_get_bound(_class: Class, _: Sel, _buffer_size: usize, input_out: *mut Id, output_out: *mut Id) {
    let empty_data = counted::autorelease(data::make(&[]));
    let input = runtime::send(
        runtime::class_named("NSInputStream"),
        "inputStreamWithData:",
        &[empty_data],
    );
    let output = runtime::send(runtime::class_named("NSOutputStream"), "outputStreamToMemory", &[]);
    if !input_out.is_null() {
        unsafe { *input_out = input };
    }
    if !output_out.is_null() {
        unsafe { *output_out = output };
    }
}

extern "C" fn undo_count(this: Id, _: Sel) -> usize {
    usize::from(runtime::send(this, "canUndo", &[]) & 0xFF != 0)
}

extern "C" fn redo_count(this: Id, _: Sel) -> usize {
    usize::from(runtime::send(this, "canRedo", &[]) & 0xFF != 0)
}

extern "C" fn undo_set_user_info(this: Id, _: Sel, value: Id, key: Id) {
    if key == 0 {
        return;
    }
    let name = string::get(key);
    let mut table = undo_user_info().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if value == 0 {
        if let Some(old) = table.remove(&(this, name)) {
            counted::release(old);
        }
    } else {
        counted::keep(value);
        if let Some(old) = table.insert((this, name), value) {
            counted::release(old);
        }
    }
}

extern "C" fn undo_get_user_info(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    undo_user_info()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(this, string::get(key)))
        .copied()
        .unwrap_or(0)
}

extern "C" fn concentration_millimoles(class: Class, _: Sel, grams_per_mole: f64) -> Id {
    let converter = runtime::alloc_instance(runtime::class_named("NSUnitConverterLinear"));
    let factor = 0.001 * grams_per_mole;
    let init_selector = runtime::sel("initWithCoefficient:constant:");
    let initialized_converter = match runtime::imp_for(converter, init_selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel, f64, f64) -> Id = unsafe { std::mem::transmute(implementation) };
            method(converter, init_selector, factor, 0.0)
        }
        None => converter,
    };
    let unit = runtime::alloc_instance(class);
    let initialized = runtime::send(
        unit,
        "initWithSymbol:converter:",
        &[string::hand_out("mmol/L"), initialized_converter],
    );
    counted::release(initialized_converter);
    counted::autorelease(initialized)
}

extern "C" fn xml_allowed_urls(this: Id, _: Sel) -> Id {
    property_get(this, "xmlAllowedExternalURLs").unwrap_or(0) as Id
}

extern "C" fn xml_set_allowed_urls(this: Id, _: Sel, urls: Id) {
    let copied = if urls == 0 { 0 } else { runtime::send(urls, "copy", &[]) };
    property_set_object(this, "xmlAllowedExternalURLs", copied);
    if copied != 0 {
        counted::release(copied);
    }
}
