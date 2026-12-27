//! Stores that are one small file, read and written whole (`NSBinaryStoreType`).
//!
//! Used by `super::stores`. Uses `super::{database, shapes, state}` and `core_data::plist`.
//!
//! The file is a property list of our own. How Apple fills its binary stores isn't documented, so one that came
//! with a game can't be read; games ship and make database files.
//!
//! Main parts, in order: `write`, `read`, and one value each way.

use std::collections::HashMap;
use std::sync::Arc;

use super::database::Loaded;
use super::shapes::Model;
use super::state::{Cell, Key, Row, Store};
use crate::apple::core_data::plist::{self, Value};

/// Marks the file as ours.
const FORMAT: &str = "gamebridge-objects-1";

fn entry(name: &str, value: Value) -> (String, Value) {
    (name.to_string(), value)
}

/// The whole store as the bytes of a file.
pub(super) fn write(store: &Store) -> Vec<u8> {
    let place: HashMap<Key, i64> = store.rows.values().map(|(key, _)| *key).zip(1..).collect();
    let rows = store.rows.iter().map(|((_, number), (_, row))| {
        let shape = &store.model.shapes[row.shape];
        let fields = shape.fields.iter().zip(&row.cells);
        let cells = fields
            .filter_map(|(field, cell)| Some((field.name.clone(), to_value(cell, &place)?)))
            .collect();
        Value::Dict(vec![
            entry("entity", Value::String(shape.name.clone())),
            entry("number", Value::Integer(*number)),
            entry("version", Value::Integer(row.version)),
            entry("values", Value::Dict(cells)),
        ])
    });
    plist::to_binary(&Value::Dict(vec![
        entry("format", Value::String(FORMAT.into())),
        entry("uuid", Value::String(store.uuid.clone())),
        entry("metadata", Value::Dict(store.metadata.clone())),
        entry("rows", Value::Array(rows.collect())),
    ]))
}

/// Serializes a loaded snapshot (with 1-based row indices in links) into a whole-file store image.
pub(super) fn write_loaded(model: &Model, loaded: &Loaded) -> Vec<u8> {
    let place: HashMap<Key, i64> = (1..=loaded.rows.len())
        .map(|index| (index as Key, index as i64))
        .collect();
    let rows = loaded.rows.iter().map(|((_, number), row)| {
        let shape = &model.shapes[row.shape];
        let fields = shape.fields.iter().zip(&row.cells);
        let cells = fields
            .filter_map(|(field, cell)| Some((field.name.clone(), to_value(cell, &place)?)))
            .collect();
        Value::Dict(vec![
            entry("entity", Value::String(shape.name.clone())),
            entry("number", Value::Integer(*number)),
            entry("version", Value::Integer(row.version)),
            entry("values", Value::Dict(cells)),
        ])
    });
    plist::to_binary(&Value::Dict(vec![
        entry("format", Value::String(FORMAT.into())),
        entry("uuid", Value::String(loaded.uuid.clone())),
        entry("metadata", Value::Dict(loaded.metadata.clone())),
        entry("rows", Value::Array(rows.collect())),
    ]))
}

/// The rows of such a file; `None` if it isn't one.
pub(super) fn read(bytes: &[u8], model: &Model) -> Option<Loaded> {
    let file = plist::parse(bytes)?;
    if !matches!(file.get("format"), Some(Value::String(format)) if format == FORMAT) {
        return None;
    }
    let mut loaded = Loaded::default();
    if let Some(Value::String(uuid)) = file.get("uuid") {
        loaded.uuid = uuid.clone();
    }
    if let Some(Value::Dict(metadata)) = file.get("metadata") {
        loaded.metadata = metadata.clone();
    }
    let Some(Value::Array(rows)) = file.get("rows") else {
        return Some(loaded);
    };
    // Links count every row of the file, so one of an entity that is gone still takes its place.
    let mut kept: Vec<Key> = Vec::new();
    for value in rows {
        let shape = match value.get("entity") {
            Some(Value::String(name)) => model
                .named(name)
                .or_else(|| model.shapes.iter().position(|shape| shape.before == *name)),
            _ => None,
        };
        let Some(shape) = shape else {
            kept.push(0);
            continue;
        };
        let whole = |name: &str| match value.get(name) {
            Some(Value::Integer(number)) => *number,
            _ => 0,
        };
        let values = value.get("values");
        let named = |name: &str| values.and_then(|values| values.get(name));
        let fields = model.shapes[shape].fields.iter();
        let cells = fields.map(|field| {
            let value = named(&field.name).or_else(|| named(&field.before));
            value.map_or(Cell::Nothing, |value| {
                from_value(value, field.link().map(|link| link.many))
            })
        });
        let row = Row {
            shape,
            version: whole("version"),
            cells: cells.collect(),
        };
        let place = (model.shapes[shape].root, whole("number"));
        loaded.rows.push((place, row));
        kept.push(loaded.rows.len() as Key);
        let most = loaded.highest.entry(place.0).or_insert(0);
        *most = (*most).max(place.1);
    }
    let there = |key: Key| kept.get(key as usize - 1).copied().unwrap_or(0);
    for (_, row) in &mut loaded.rows {
        for cell in &mut row.cells {
            match cell {
                Cell::One(key) => match there(*key) {
                    0 => *cell = Cell::Nothing,
                    now => *key = now,
                },
                Cell::Many(list) => {
                    let list = list.iter().map(|&key| there(key)).filter(|&key| key != 0);
                    *cell = Cell::Many(Arc::new(list.collect()));
                }
                _ => {}
            }
        }
    }
    Some(loaded)
}

fn to_value(cell: &Cell, place: &HashMap<Key, i64>) -> Option<Value> {
    Some(match cell {
        Cell::Whole(number) => Value::Integer(*number),
        Cell::Real(number) => Value::Real(*number),
        Cell::Text(text) => Value::String(text.to_string()),
        Cell::Bytes(bytes) => Value::Data(bytes.to_vec()),
        Cell::One(key) => Value::Integer(*place.get(key)?),
        Cell::Many(list) => Value::Array(
            list.iter()
                .filter_map(|key| place.get(key).copied().map(Value::Integer))
                .collect(),
        ),
        Cell::Nothing | Cell::Object(_) => return None,
    })
}

/// `many` is none for an attribute.
fn from_value(value: &Value, many: Option<bool>) -> Cell {
    match (value, many) {
        (Value::Integer(key), Some(false)) if *key > 0 => Cell::One(*key as Key),
        (Value::Array(list), Some(true)) => {
            let keys = list.iter().filter_map(|value| match value {
                Value::Integer(key) if *key > 0 => Some(*key as Key),
                _ => None,
            });
            Cell::Many(Arc::new(keys.collect()))
        }
        (_, Some(_)) => Cell::Nothing,
        (Value::Integer(number), _) => Cell::Whole(*number),
        (Value::Real(number), _) => Cell::Real(*number),
        (Value::String(text), _) => Cell::Text(text.as_str().into()),
        (Value::Data(bytes), _) => Cell::Bytes(bytes.as_slice().into()),
        _ => Cell::Nothing,
    }
}
