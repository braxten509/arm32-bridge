//! Binary `NIBArchive` format parser and query helpers for compiled Apple `.nib` files.
//!
//! Used by `super::decoder` and `super::loader` to inspect classes, keys, values, and inlined
//! collections, and re-exported from `super` for external archive callers and tests. Uses only
//! the Rust standard library.
//!
//! The `NIBArchive` format stores a 50-byte header (`"NIBArchive"` plus ten little-endian `u32`
//! counts and offsets) followed by varint-encoded object, key, value, and class tables where the
//! final byte of each 7-bit varint sets its high bit.
//!
//! Main parts, in order: format constants, public archive types (`Value`, `ArchiveClass`,
//! `ArchiveObject`, `Archive`), public `parse` and `struct_fields`, and the private byte `Reader`.

use std::ops::Range;

const ARCHIVE_MAGIC: &[u8; 10] = b"NIBArchive";
const HEADER_BYTES: usize = 50;
const HEADER_MAGIC_BYTES: usize = 10;
const HEADER_WORD_BYTES: usize = 4;

const VARINT_DATA_MASK: u8 = 0x7f;
const VARINT_FINAL_BIT: u8 = 0x80;
const VARINT_SHIFT_STEP: usize = 7;
const VARINT_MAX_BITS: usize = 64;

const VALUE_INT8: u8 = 0;
const VALUE_INT16: u8 = 1;
const VALUE_INT32: u8 = 2;
const VALUE_INT64: u8 = 3;
const VALUE_FALSE: u8 = 4;
const VALUE_TRUE: u8 = 5;
const VALUE_FLOAT32: u8 = 6;
const VALUE_FLOAT64: u8 = 7;
const VALUE_DATA: u8 = 8;
const VALUE_NIL: u8 = 9;
const VALUE_OBJECT: u8 = 10;

const STRUCT_FLOAT32_TAG: u8 = 6;
const STRUCT_FLOAT64_TAG: u8 = 7;
const FLOAT32_BYTES: usize = 4;
const FLOAT64_BYTES: usize = 8;

/// One decoded value stored in a `NIBArchive` value table.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Integer(i64),
    Bool(bool),
    Float(f32),
    Double(f64),
    Data(Vec<u8>),
    Nil,
    Object(usize),
}

/// One class entry in a `NIBArchive` class table, with optional fallback class indexes.
pub struct ArchiveClass {
    pub name: String,
    /// Indexes of the classes to use when this one does not exist.
    pub fallbacks: Vec<usize>,
}

/// One object record in a `NIBArchive` object table.
pub struct ArchiveObject {
    pub class: usize,
    pub values: Range<usize>,
}

/// Parsed tables of a compiled `NIBArchive` file.
pub struct Archive {
    pub objects: Vec<ArchiveObject>,
    pub keys: Vec<String>,
    /// Key index and decoded value pairs referenced by each object's value range.
    pub values: Vec<(usize, Value)>,
    pub classes: Vec<ArchiveClass>,
}

impl Archive {
    /// Returns the class name of `object`, or an empty string if out of bounds.
    pub fn class_name(&self, object: usize) -> &str {
        self.objects
            .get(object)
            .map(|entry| self.classes[entry.class].name.as_str())
            .unwrap_or("")
    }

    /// Returns the object's `(key, value)` pairs in stored order.
    pub fn entries(&self, object: usize) -> impl Iterator<Item = (&str, &Value)> {
        let range = self
            .objects
            .get(object)
            .map(|entry| entry.values.clone())
            .unwrap_or(0..0);
        self.values[range]
            .iter()
            .map(|(key, value)| (self.keys[*key].as_str(), value))
    }

    /// Returns the value stored under `key` on `object`, if present.
    pub fn value(&self, object: usize, key: &str) -> Option<&Value> {
        self.entries(object)
            .find(|(entry_key, _)| *entry_key == key)
            .map(|(_, value)| value)
    }

    /// Returns the UTF-8 text of a string object (`NSString`, `NSMutableString`, ...).
    pub(super) fn text(&self, object: usize) -> Option<String> {
        match self.value(object, "NS.bytes") {
            Some(Value::Data(bytes)) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        }
    }

    /// Returns the text of the string object referenced by `key` on `object`.
    pub(super) fn text_at(&self, object: usize, key: &str) -> Option<String> {
        match self.value(object, key) {
            Some(&Value::Object(index)) => self.text(index),
            _ => None,
        }
    }

    /// Returns the referenced object indexes of an inlined collection (leaving out nil entries).
    pub(super) fn items(&self, object: usize) -> Vec<usize> {
        let inline: Vec<_> = self
            .entries(object)
            .filter(|(key, _)| *key == "UINibEncoderEmptyKey")
            .filter_map(|(_, value)| {
                if let Value::Object(index) = value {
                    Some(*index)
                } else {
                    None
                }
            })
            .collect();
        if !inline.is_empty() {
            return inline;
        }
        let mut numbered: Vec<_> = self
            .entries(object)
            .filter_map(|(key, value)| {
                let position = key.strip_prefix("NS.object.")?.parse::<usize>().ok()?;
                match value {
                    Value::Object(index) => Some((position, *index)),
                    _ => None,
                }
            })
            .collect();
        numbered.sort_unstable_by_key(|&(position, _)| position);
        numbered.into_iter().map(|(_, index)| index).collect()
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(count)
            .filter(|&end| end <= self.bytes.len())
            .ok_or("the file ends too early")?;
        let part = &self.bytes[self.at..end];
        self.at = end;
        Ok(part)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn varint(&mut self) -> Result<usize, String> {
        let mut value = 0usize;
        for shift in (0..VARINT_MAX_BITS).step_by(VARINT_SHIFT_STEP) {
            let byte = self.byte()?;
            value |= ((byte & VARINT_DATA_MASK) as usize) << shift;
            if byte & VARINT_FINAL_BIT != 0 {
                return Ok(value);
            }
        }
        Err("a number is too long".into())
    }

    fn array<const COUNT: usize>(&mut self) -> Result<[u8; COUNT], String> {
        Ok(self.take(COUNT)?.try_into().unwrap())
    }
}

/// Parses a binary `NIBArchive` byte buffer into an `Archive`.
pub fn parse(bytes: &[u8]) -> Result<Archive, String> {
    if bytes.len() < HEADER_BYTES || &bytes[..HEADER_MAGIC_BYTES] != ARCHIVE_MAGIC {
        return Err("not a NIBArchive file".into());
    }
    let word = |index: usize| {
        let start = HEADER_MAGIC_BYTES + index * HEADER_WORD_BYTES;
        u32::from_le_bytes(bytes[start..start + HEADER_WORD_BYTES].try_into().unwrap()) as usize
    };
    let (object_count, object_offset, key_count, key_offset) = (word(2), word(3), word(4), word(5));
    let (value_count, value_offset, class_count, class_offset) = (word(6), word(7), word(8), word(9));
    let reader_at = |at: usize| Reader { bytes, at };
    // Counts come from the file: a damaged one must not make huge lists up front.
    let room = |count: usize| count.min(bytes.len());

    let classes = parse_classes(reader_at(class_offset), class_count, room)?;
    let keys = parse_keys(reader_at(key_offset), key_count, room)?;
    let values = parse_values(reader_at(value_offset), value_count, key_count, object_count, room)?;
    let objects = parse_objects(reader_at(object_offset), object_count, class_count, value_count, room)?;
    if objects.is_empty() {
        return Err("the archive has no root object".into());
    }
    Ok(Archive {
        objects,
        keys,
        values,
        classes,
    })
}

/// Decodes the numeric fields of a struct stored as archive data.
///
/// Type byte 6 encodes little-endian 32-bit floats and type byte 7 encodes 64-bit floats.
pub fn struct_fields(data: &[u8]) -> Option<Vec<f64>> {
    let (&kind, rest) = data.split_first()?;
    match kind {
        STRUCT_FLOAT32_TAG if rest.len() % FLOAT32_BYTES == 0 => Some(
            rest.chunks(FLOAT32_BYTES)
                .map(|chunk| f32::from_le_bytes(chunk.try_into().unwrap()) as f64)
                .collect(),
        ),
        STRUCT_FLOAT64_TAG if rest.len() % FLOAT64_BYTES == 0 => Some(
            rest.chunks(FLOAT64_BYTES)
                .map(|chunk| f64::from_le_bytes(chunk.try_into().unwrap()))
                .collect(),
        ),
        _ => None,
    }
}

fn parse_classes(
    mut reader: Reader<'_>,
    class_count: usize,
    room: impl Fn(usize) -> usize,
) -> Result<Vec<ArchiveClass>, String> {
    let mut classes = Vec::with_capacity(room(class_count));
    for _ in 0..class_count {
        let length = reader.varint()?;
        let fallback_count = reader.varint()?;
        let mut fallbacks = Vec::with_capacity(room(fallback_count));
        for _ in 0..fallback_count {
            fallbacks.push(u32::from_le_bytes(reader.array()?) as usize);
        }
        let name = reader.take(length)?;
        let name = name.strip_suffix(&[0]).unwrap_or(name);
        classes.push(ArchiveClass {
            name: String::from_utf8_lossy(name).into_owned(),
            fallbacks,
        });
    }
    if classes
        .iter()
        .any(|class| class.fallbacks.iter().any(|&fallback| fallback >= class_count))
    {
        return Err("a fallback class is not in the class list".into());
    }
    Ok(classes)
}

fn parse_keys(mut reader: Reader<'_>, key_count: usize, room: impl Fn(usize) -> usize) -> Result<Vec<String>, String> {
    let mut keys = Vec::with_capacity(room(key_count));
    for _ in 0..key_count {
        let length = reader.varint()?;
        keys.push(String::from_utf8_lossy(reader.take(length)?).into_owned());
    }
    Ok(keys)
}

fn parse_values(
    mut reader: Reader<'_>,
    value_count: usize,
    key_count: usize,
    object_count: usize,
    room: impl Fn(usize) -> usize,
) -> Result<Vec<(usize, Value)>, String> {
    let mut values = Vec::with_capacity(room(value_count));
    for _ in 0..value_count {
        let key = reader.varint()?;
        if key >= key_count {
            return Err(format!("value {} names key {key} of {key_count}", values.len()));
        }
        let value = match reader.byte()? {
            VALUE_INT8 => Value::Integer(i8::from_le_bytes(reader.array()?) as i64),
            VALUE_INT16 => Value::Integer(i16::from_le_bytes(reader.array()?) as i64),
            VALUE_INT32 => Value::Integer(i32::from_le_bytes(reader.array()?) as i64),
            VALUE_INT64 => Value::Integer(i64::from_le_bytes(reader.array()?)),
            VALUE_FALSE => Value::Bool(false),
            VALUE_TRUE => Value::Bool(true),
            VALUE_FLOAT32 => Value::Float(f32::from_le_bytes(reader.array()?)),
            VALUE_FLOAT64 => Value::Double(f64::from_le_bytes(reader.array()?)),
            VALUE_DATA => {
                let length = reader.varint()?;
                Value::Data(reader.take(length)?.to_vec())
            }
            VALUE_NIL => Value::Nil,
            VALUE_OBJECT => {
                let index = u32::from_le_bytes(reader.array()?) as usize;
                if index >= object_count {
                    return Err(format!("a value refers to object {index} of {object_count}"));
                }
                Value::Object(index)
            }
            other => return Err(format!("value kind {other} is not known")),
        };
        values.push((key, value));
    }
    Ok(values)
}

fn parse_objects(
    mut reader: Reader<'_>,
    object_count: usize,
    class_count: usize,
    value_count: usize,
    room: impl Fn(usize) -> usize,
) -> Result<Vec<ArchiveObject>, String> {
    let mut objects = Vec::with_capacity(room(object_count));
    for _ in 0..object_count {
        let class = reader.varint()?;
        let first = reader.varint()?;
        let count = reader.varint()?;
        if class >= class_count {
            return Err(format!("object {} names class {class} of {class_count}", objects.len()));
        }
        let end = first
            .checked_add(count)
            .filter(|&end| end <= value_count)
            .ok_or("an object's values are past the end")?;
        objects.push(ArchiveObject {
            class,
            values: first..end,
        });
    }
    Ok(objects)
}
