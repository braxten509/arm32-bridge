//! Turns reads and writes of one part of a variable into reads and writes of the whole.
//!
//! Used by `assemble`. Uses `body`, `module` and `operands`. A variable reached only at places
//! known beforehand can then live in values, as Apple's compiler has it; `promote` does that.
//!
//! Main parts, in order: `split`, finding the places, and rewriting a load or a store.

use std::collections::{HashMap, HashSet};

use super::super::bitcode_model::{AirConstant, AirInstruction, AirType};
use super::body::Body;
use super::module::ModuleBuilder;
use super::operands::operands;

/// The longest array that is worth holding as one value.
const MOST_PARTS: u64 = 32;

/// A place inside a variable: the variable's address and the numbers that lead to the part.
type Place = (usize, Vec<u64>);

/// The type of the value a number stands for.
pub(super) fn type_of(body: &Body, builder: &ModuleBuilder, value: usize) -> Option<usize> {
    body.value_types
        .get(&value)
        .copied()
        .or_else(|| builder.module.constant(value).map(AirConstant::type_index))
}

fn known_number(builder: &ModuleBuilder, value: usize) -> Option<u64> {
    match builder.module.constant(value)? {
        AirConstant::Integer { value, .. } => u64::try_from(*value).ok(),
        AirConstant::Zero { .. } => Some(0),
        _ => None,
    }
}

/// The type of one part of an aggregate or vector.
fn part_type(builder: &ModuleBuilder, whole: usize, index: u64) -> Option<usize> {
    match builder.module.type_at(whole) {
        AirType::Struct { fields, .. } => fields.get(index as usize).copied(),
        AirType::Array { element, count } => (index < *count).then_some(*element),
        AirType::Vector { element, count } => (index < u64::from(*count)).then_some(*element),
        _ => None,
    }
}

fn path_type(builder: &ModuleBuilder, whole: usize, path: &[u64]) -> Option<usize> {
    path.iter()
        .try_fold(whole, |kind, &index| part_type(builder, kind, index))
}

/// Whether a part's memory can be read as a type: itself, or a vector over an array of numbers.
fn readable(builder: &ModuleBuilder, part: usize, wanted: usize) -> bool {
    if part == wanted {
        return true;
    }
    matches!(
        (builder.module.type_at(part), builder.module.type_at(wanted)),
        (AirType::Array { element, count }, AirType::Vector { element: other, count: lanes })
            if element == other && *count == u64::from(*lanes)
    )
}

fn worth_splitting(builder: &ModuleBuilder, kind: usize) -> bool {
    match builder.module.type_at(kind) {
        AirType::Vector { .. } => true,
        AirType::Array { element, count } => *count <= MOST_PARTS && small(builder, *element, 3),
        AirType::Struct { fields, .. } => {
            fields.len() as u64 <= MOST_PARTS && fields.iter().all(|&field| small(builder, field, 3))
        }
        _ => true,
    }
}

fn small(builder: &ModuleBuilder, kind: usize, depth: u32) -> bool {
    match builder.module.type_at(kind) {
        AirType::Array { element, count } => depth > 0 && *count <= MOST_PARTS && small(builder, *element, depth - 1),
        AirType::Struct { fields, .. } => depth > 0 && fields.iter().all(|&field| small(builder, field, depth - 1)),
        _ => true,
    }
}

/// The places each address leads to, and the variables whose address goes anywhere else.
fn places(body: &mut Body, builder: &ModuleBuilder) -> HashMap<usize, Place> {
    let mut places: HashMap<usize, Place> = body
        .variables
        .iter()
        .filter(|(_, &kind)| worth_splitting(builder, kind))
        .map(|(&address, _)| (address, (address, Vec::new())))
        .collect();
    let mut escaped = HashSet::new();
    // A part's address may be made before its whole's in block order, so this runs until it settles.
    loop {
        let before = places.len();
        for block in &body.blocks {
            for instruction in block {
                let AirInstruction::GetElementPtr {
                    result_id,
                    base,
                    indices,
                    source_type,
                } = instruction
                else {
                    continue;
                };
                let Some((root, path)) = places.get(base).cloned() else {
                    continue;
                };
                let numbers: Option<Vec<u64>> = indices.iter().map(|&index| known_number(builder, index)).collect();
                let Some(numbers) = numbers.filter(|numbers| numbers.first() == Some(&0)) else {
                    escaped.insert(root);
                    continue;
                };
                let whole = body.variables[&root];
                let base_type = path_type(builder, whole, &path);
                let mut path = path;
                path.extend(&numbers[1..]);
                let fits = base_type == *source_type && path_type(builder, whole, &path).is_some();
                if !fits {
                    escaped.insert(root);
                    continue;
                }
                places.insert(*result_id, (root, path));
            }
        }
        if places.len() == before {
            break;
        }
    }
    for block in 0..body.blocks.len() {
        for place in 0..body.blocks[block].len() {
            let mut instruction = body.blocks[block][place].clone();
            let allowed = match &instruction {
                AirInstruction::Load { result_id, pointer, .. } => places.get(pointer).is_none_or(|(root, path)| {
                    let part = path_type(builder, body.variables[root], path);
                    part.zip(type_of(body, builder, *result_id))
                        .is_some_and(|(part, wanted)| readable(builder, part, wanted))
                }),
                AirInstruction::Store { value, pointer, .. } => {
                    if let Some((root, _)) = places.get(value) {
                        escaped.insert(*root);
                    }
                    let fits = places.get(pointer).is_none_or(|(root, path)| {
                        let part = path_type(builder, body.variables[root], path);
                        part.zip(type_of(body, builder, *value))
                            .is_some_and(|(part, given)| readable(builder, part, given))
                    });
                    if !fits {
                        escaped.insert(places[pointer].0);
                    }
                    continue;
                }
                AirInstruction::GetElementPtr { result_id, .. } if places.contains_key(result_id) => continue,
                _ => false,
            };
            if allowed {
                continue;
            }
            for operand in operands(&mut instruction) {
                if let Some((root, _)) = places.get(operand) {
                    escaped.insert(*root);
                }
            }
        }
    }
    places.retain(|_, (root, _)| !escaped.contains(root));
    places
}

pub(super) fn split(body: &mut Body, builder: &mut ModuleBuilder) {
    let places = places(body, builder);
    if places.is_empty() {
        return;
    }
    for block in 0..body.blocks.len() {
        let old = std::mem::take(&mut body.blocks[block]);
        let mut new = Vec::with_capacity(old.len());
        for instruction in old {
            match instruction {
                AirInstruction::GetElementPtr { result_id, .. } if places.contains_key(&result_id) => {}
                AirInstruction::Load {
                    result_id,
                    pointer,
                    alignment,
                } => match places.get(&pointer) {
                    Some((root, path)) => read(body, builder, &mut new, result_id, *root, path),
                    None => new.push(AirInstruction::Load {
                        result_id,
                        pointer,
                        alignment,
                    }),
                },
                AirInstruction::Store {
                    value,
                    pointer,
                    alignment,
                } => match places.get(&pointer) {
                    Some((root, path)) => write(body, builder, &mut new, value, *root, path),
                    None => new.push(AirInstruction::Store {
                        value,
                        pointer,
                        alignment,
                    }),
                },
                other => new.push(other),
            }
        }
        body.blocks[block] = new;
    }
}

/// Reads the whole variable and takes the part out as `result`.
fn read(
    body: &mut Body,
    builder: &mut ModuleBuilder,
    out: &mut Vec<AirInstruction>,
    result: usize,
    root: usize,
    path: &[u64],
) {
    let whole = body.variables[&root];
    let wanted = body.value_types[&result];
    if path.is_empty() && whole == wanted {
        out.push(AirInstruction::Load {
            result_id: result,
            pointer: root,
            alignment: 0,
        });
        return;
    }
    let mut value = body.id(whole);
    out.push(AirInstruction::Load {
        result_id: value,
        pointer: root,
        alignment: 0,
    });
    let part = path_type(builder, whole, path).unwrap_or(wanted);
    let in_vector = !path.is_empty()
        && path_type(builder, whole, &path[..path.len() - 1])
            .is_some_and(|parent| matches!(builder.module.type_at(parent), AirType::Vector { .. }));
    let aggregate_steps = path.len() - usize::from(in_vector);
    let convert = part != wanted;
    if aggregate_steps > 0 {
        let inner = path_type(builder, whole, &path[..aggregate_steps]).unwrap_or(part);
        let next = match !in_vector && !convert {
            true => result,
            false => body.id(inner),
        };
        out.push(AirInstruction::ExtractValue {
            result_id: next,
            aggregate: value,
            indices: path[..aggregate_steps].to_vec(),
        });
        value = next;
    }
    if in_vector {
        let index = builder.int(path[path.len() - 1] as i64);
        out.push(AirInstruction::ExtractElement {
            result_id: result,
            vector: value,
            index,
        });
        return;
    }
    if convert {
        // An array of numbers read as a vector.
        let AirType::Vector { element, count } = builder.module.type_at(wanted).clone() else {
            return;
        };
        let mut vector = builder.zero(wanted);
        for lane in 0..count {
            let one = body.id(element);
            out.push(AirInstruction::ExtractValue {
                result_id: one,
                aggregate: value,
                indices: vec![u64::from(lane)],
            });
            let index = builder.int(i64::from(lane));
            let next = match lane + 1 == count {
                true => result,
                false => body.id(wanted),
            };
            out.push(AirInstruction::InsertElement {
                result_id: next,
                vector,
                element: one,
                index,
            });
            vector = next;
        }
    }
}

/// Reads the whole variable, puts the part into it and writes it back.
fn write(
    body: &mut Body,
    builder: &mut ModuleBuilder,
    out: &mut Vec<AirInstruction>,
    value: usize,
    root: usize,
    path: &[u64],
) {
    let whole = body.variables[&root];
    let given = type_of(body, builder, value).unwrap_or(whole);
    let part = path_type(builder, whole, path).unwrap_or(given);
    let mut value = value;
    if part != given {
        // A vector written into an array of numbers.
        if let AirType::Array { element, count } = builder.module.type_at(part).clone() {
            let mut array = builder.zero(part);
            for lane in 0..count {
                let one = body.id(element);
                let index = builder.int(lane as i64);
                out.push(AirInstruction::ExtractElement {
                    result_id: one,
                    vector: value,
                    index,
                });
                let next = body.id(part);
                out.push(AirInstruction::InsertValue {
                    result_id: next,
                    aggregate: array,
                    element: one,
                    indices: vec![lane],
                });
                array = next;
            }
            value = array;
        }
    }
    if path.is_empty() {
        out.push(AirInstruction::Store {
            value,
            pointer: root,
            alignment: 0,
        });
        return;
    }
    let old = body.id(whole);
    out.push(AirInstruction::Load {
        result_id: old,
        pointer: root,
        alignment: 0,
    });
    let parent = path_type(builder, whole, &path[..path.len() - 1]).unwrap_or(whole);
    if matches!(builder.module.type_at(parent), AirType::Vector { .. }) {
        let steps = &path[..path.len() - 1];
        let vector = match steps.is_empty() {
            true => old,
            false => {
                let vector = body.id(parent);
                out.push(AirInstruction::ExtractValue {
                    result_id: vector,
                    aggregate: old,
                    indices: steps.to_vec(),
                });
                vector
            }
        };
        let index = builder.int(path[path.len() - 1] as i64);
        let changed = body.id(parent);
        out.push(AirInstruction::InsertElement {
            result_id: changed,
            vector,
            element: value,
            index,
        });
        let new = match steps.is_empty() {
            true => changed,
            false => {
                let new = body.id(whole);
                out.push(AirInstruction::InsertValue {
                    result_id: new,
                    aggregate: old,
                    element: changed,
                    indices: steps.to_vec(),
                });
                new
            }
        };
        out.push(AirInstruction::Store {
            value: new,
            pointer: root,
            alignment: 0,
        });
        return;
    }
    let new = body.id(whole);
    out.push(AirInstruction::InsertValue {
        result_id: new,
        aggregate: old,
        element: value,
        indices: path.to_vec(),
    });
    out.push(AirInstruction::Store {
        value: new,
        pointer: root,
        alignment: 0,
    });
}
