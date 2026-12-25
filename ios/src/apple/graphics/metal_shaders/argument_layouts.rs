//! What a Metal argument buffer holds and where: textures, samplers, other buffers and plain values.
//!
//! Used by `air_metadata.rs`, which finds the description of a buffer argument, by `air_held.rs`,
//! which looks up what a shader loads, and by the `MTLArgumentEncoder` class, which writes one.
//! Uses `bitcode_model` and the `Description` of `air_metadata.rs`.
//!
//! Main parts, in order: `HeldKind`, `ArgumentSlot`, `ArgumentLayout`, and `read_layout` with the
//! walk through nested structs and arrays.

use super::air_metadata::Description;
use super::bitcode_model::AirModule;

/// Bytes a texture, sampler or buffer takes in an argument buffer.
pub const HELD_BYTES: u64 = 8;
/// Most entries one layout lists, which bounds what a damaged shader file can ask for.
const MOST_SLOTS: usize = 8192;
/// Deepest nesting of structs and of buffers inside buffers that is followed.
const DEEPEST: usize = 6;

/// What one place in an argument buffer holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldKind {
    Buffer,
    Texture,
    Sampler,
    /// A plain value.
    Constant,
}

/// One place in an argument buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgumentSlot {
    /// The number the game names it by.
    pub id: u32,
    pub offset: u64,
    pub kind: HeldKind,
    /// The Metal type, as in `texture2d<float, sample>`.
    pub type_name: String,
    /// For a buffer that is an argument buffer too: what that holds.
    pub inner: Option<ArgumentLayout>,
}

/// Everything one argument buffer holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArgumentLayout {
    pub bytes: u64,
    pub alignment: u64,
    pub slots: Vec<ArgumentSlot>,
}

impl ArgumentLayout {
    /// The slot that starts exactly at `offset`, which may lie in a later element of an array.
    pub fn slot_at(&self, offset: u64) -> Option<&ArgumentSlot> {
        let within = offset % self.bytes.max(1);
        self.slots.iter().find(|slot| slot.offset == within)
    }
}

/// Reads the layout of the buffer that `description` is about, if it holds more than plain values.
pub(crate) fn read_layout(description: &Description<'_>) -> Option<ArgumentLayout> {
    layout_within(description, 0)
}

fn layout_within(description: &Description<'_>, depth: usize) -> Option<ArgumentLayout> {
    if !description.has("air.indirect_buffer") || depth > DEEPEST {
        return None;
    }
    let types = description.position_of("air.struct_type_info")? + 1;
    let mut layout = ArgumentLayout {
        bytes: u64::from(description.integer_after("air.arg_type_size")?),
        alignment: u64::from(description.integer_after("air.arg_type_align_size").unwrap_or(1)),
        slots: Vec::new(),
    };
    let node = description.node_at(types)?;
    read_members(description.module, node, (0, 0), depth, &mut layout.slots);
    Some(layout)
}

/// Adds the members of one struct, which starts at byte and number `base`; returns its last number.
///
/// The list repeats offset, size, count, type, name and then what it is as an argument. A struct
/// inside the struct comes right after a description of its own.
fn read_members(module: &AirModule, node: usize, base: (u64, u32), depth: usize, slots: &mut Vec<ArgumentSlot>) -> u32 {
    let (base_offset, base_id) = base;
    let mut last_id = base_id;
    let Some(items) = module.metadata_tuple(node).filter(|_| depth <= DEEPEST) else {
        return last_id;
    };
    let list = Description { module, items };
    let mut at = 0;
    let mut inside = None;
    while at < items.len() {
        if list.string_at(at) == Some("air.struct_type_info") {
            inside = list.node_at(at + 1);
            at += 2;
            continue;
        }
        let number = |index: usize| list.integer_at(index).and_then(|value| u64::try_from(value).ok());
        let (Some(offset), Some(bytes), Some(count)) = (number(at), number(at + 1), number(at + 2)) else {
            return last_id;
        };
        let type_name = list.string_at(at + 3).unwrap_or_default();
        let start = base_offset + offset;
        at += 5;
        if list.string_at(at) != Some("air.indirect_argument") {
            inside = None;
            continue;
        }
        let first_id = number(at + 1).and_then(|id| u32::try_from(id).ok());
        let details = list.node_at(at + 1).and_then(|node| module.metadata_tuple(node));
        at += 2;
        if let (Some(node), Some(first_id)) = (inside.take(), first_id) {
            let mut next = base_id + first_id;
            for element in 0..count.max(1) {
                if slots.len() >= MOST_SLOTS {
                    break;
                }
                last_id = read_members(module, node, (start + element * bytes, next), depth + 1, slots);
                next = last_id + 1;
            }
        } else if let Some(items) = details {
            let argument = Description { module, items };
            last_id = add_argument(&argument, (start, base_id), (bytes, count), type_name, depth, slots);
        }
    }
    last_id
}

/// Adds one member, or every element of an array of them; returns the last number used.
fn add_argument(
    argument: &Description<'_>,
    base: (u64, u32),
    size: (u64, u64),
    type_name: &str,
    depth: usize,
    slots: &mut Vec<ArgumentSlot>,
) -> u32 {
    let kind = if argument.has("air.texture") {
        HeldKind::Texture
    } else if argument.has("air.sampler") {
        HeldKind::Sampler
    } else if argument.has("air.buffer") || argument.has("air.indirect_buffer") {
        HeldKind::Buffer
    } else {
        HeldKind::Constant
    };
    let ((start, base_id), (bytes, count)) = (base, size);
    let place = argument.position_of("air.location_index");
    let number = |after: usize| place.and_then(|at| argument.integer_at(at + after)).unwrap_or(0);
    let id = base_id + number(1).max(0) as u32;
    let elements = count.max(number(2).max(1) as u64);
    // An `array<>` gives its whole size, a C array that of one element.
    let stride = if count > 0 { bytes } else { bytes / elements };
    let inner = layout_within(argument, depth + 1);
    let mut last_id = id;
    for element in 0..elements {
        if slots.len() >= MOST_SLOTS {
            break;
        }
        last_id = id + element as u32;
        slots.push(ArgumentSlot {
            id: last_id,
            offset: start + element * stride,
            kind,
            type_name: element_type(type_name).to_string(),
            inner: inner.clone(),
        });
    }
    last_id
}

/// The type of an array's elements: `sampler` for `array<sampler, 2>`; other types as they are.
fn element_type(name: &str) -> &str {
    let inside = name.trim_start_matches("metal::").strip_prefix("array<");
    match inside.and_then(|inside| inside.rsplit_once(',')) {
        Some((element, _)) => element.trim(),
        None => name,
    }
}
