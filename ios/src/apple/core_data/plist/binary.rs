//! Binary property list (`bplist00`) reader and writer.
//!
//! Used by `super` (`parse_any`, `to_binary`), `super::serialization`, and `apple::services::system`
//! keyed archiving. Uses `super::Value`.
//!
//! Main parts, in order: binary format constants, `to_binary` writer, and `parse_binary` reader
//! with its recursive object-table decoder, which bounds what shared objects may grow to.

use super::Value;

const BINARY_HEADER: &[u8] = b"bplist00";
const TRAILER_SIZE: usize = 32;
use super::MAX_NESTING_DEPTH;
/// Objects a list may amount to once every shared one is written out, a copied byte counting as one:
/// so many for any list, and so many more for each byte of its file.
const LEAST_EXPANSION: usize = 1 << 22;
const EXPANSION_PER_BYTE: usize = 64;

/// Encodes `value` in Apple's `bplist00` binary format with the root object at index 0.
pub fn to_binary(value: &Value) -> Vec<u8> {
    enum Node {
        Bytes(Vec<u8>),
        Array(Vec<usize>),
        Dict(Vec<usize>, Vec<usize>),
    }
    fn header(marker: u8, length: usize, output: &mut Vec<u8>) {
        if length < 15 {
            output.push(marker | length as u8);
        } else {
            output.push(marker | 0xF);
            output.extend(integer(length as i64));
        }
    }
    fn integer(number: i64) -> Vec<u8> {
        match number {
            0..=0xFF => vec![0x10, number as u8],
            0x100..=0xFFFF => [vec![0x11], (number as u16).to_be_bytes().to_vec()].concat(),
            0x1_0000..=0xFFFF_FFFF => [vec![0x12], (number as u32).to_be_bytes().to_vec()].concat(),
            _ => [vec![0x13], number.to_be_bytes().to_vec()].concat(),
        }
    }
    fn encode_text(text: &str) -> Vec<u8> {
        let mut output = Vec::new();
        if text.is_ascii() {
            header(0x50, text.len(), &mut output);
            output.extend(text.as_bytes());
        } else {
            let units: Vec<u16> = text.encode_utf16().collect();
            header(0x60, units.len(), &mut output);
            output.extend(units.iter().flat_map(|unit| unit.to_be_bytes()));
        }
        output
    }
    fn add(value: &Value, nodes: &mut Vec<Node>) -> usize {
        let index = nodes.len();
        nodes.push(Node::Bytes(Vec::new()));
        let node = match value {
            Value::Dict(entries) => {
                let keys = entries
                    .iter()
                    .map(|(key, _)| add(&Value::String(key.clone()), nodes))
                    .collect();
                let values = entries.iter().map(|(_, entry)| add(entry, nodes)).collect();
                Node::Dict(keys, values)
            }
            Value::Array(items) => Node::Array(items.iter().map(|item| add(item, nodes)).collect()),
            Value::String(text) => Node::Bytes(encode_text(text)),
            Value::Integer(number) => Node::Bytes(integer(*number)),
            Value::Unsigned(number) => Node::Bytes([vec![0x14], (*number as u128).to_be_bytes().to_vec()].concat()),
            Value::Real(float_value) => Node::Bytes([vec![0x23], float_value.to_be_bytes().to_vec()].concat()),
            Value::Bool(flag) => Node::Bytes(vec![if *flag { 0x09 } else { 0x08 }]),
            Value::Data(bytes) => {
                let mut output = Vec::new();
                header(0x40, bytes.len(), &mut output);
                output.extend(bytes);
                Node::Bytes(output)
            }
            Value::Date(seconds) => Node::Bytes([vec![0x33], seconds.to_be_bytes().to_vec()].concat()),
            Value::Uid(number) => Node::Bytes([vec![0x87], number.to_be_bytes().to_vec()].concat()),
        };
        nodes[index] = node;
        index
    }
    let mut nodes = Vec::new();
    add(value, &mut nodes);
    let width = |largest: usize| match largest {
        0..=0xFF => 1,
        0x100..=0xFFFF => 2,
        0x1_0000..=0xFFFF_FFFF => 4,
        _ => 8,
    };
    let reference_size = width(nodes.len());
    let write_reference = |reference: usize, output: &mut Vec<u8>| {
        output.extend(&(reference as u64).to_be_bytes()[8 - reference_size..]);
    };
    let mut output = BINARY_HEADER.to_vec();
    let mut offsets = Vec::with_capacity(nodes.len());
    for node in &nodes {
        offsets.push(output.len());
        match node {
            Node::Bytes(bytes) => output.extend(bytes),
            Node::Array(items) => {
                header(0xA0, items.len(), &mut output);
                items
                    .iter()
                    .for_each(|&reference| write_reference(reference, &mut output));
            }
            Node::Dict(keys, values) => {
                header(0xD0, keys.len(), &mut output);
                keys.iter()
                    .chain(values)
                    .for_each(|&reference| write_reference(reference, &mut output));
            }
        }
    }
    let table = output.len();
    let offset_size = width(table);
    for offset in offsets {
        output.extend(&(offset as u64).to_be_bytes()[8 - offset_size..]);
    }
    output.extend([0; 6]);
    output.extend([offset_size as u8, reference_size as u8]);
    output.extend((nodes.len() as u64).to_be_bytes());
    output.extend(0u64.to_be_bytes());
    output.extend((table as u64).to_be_bytes());
    output
}

pub(super) fn parse_binary(bytes: &[u8]) -> Option<Value> {
    let trailer = bytes.get(bytes.len().checked_sub(TRAILER_SIZE)?..)?;
    let offset_size = trailer[6] as usize;
    let reference_size = trailer[7] as usize;
    let count = u64::from_be_bytes(trailer[8..16].try_into().ok()?) as usize;
    let top = u64::from_be_bytes(trailer[16..24].try_into().ok()?) as usize;
    let table = u64::from_be_bytes(trailer[24..32].try_into().ok()?) as usize;
    // A damaged list may claim more objects than it has room for, or numbers without any bytes.
    let widths = 1..=size_of::<usize>();
    if count > bytes.len() || !widths.contains(&offset_size) || !widths.contains(&reference_size) {
        return None;
    }
    let offsets: Vec<usize> = (0..count)
        .map(|place| read_big_endian(bytes, table.checked_add(place * offset_size)?, offset_size))
        .collect::<Option<_>>()?;
    let mut decoder = Decoder {
        // Objects stand before the table of their offsets.
        objects: bytes.get(..table)?,
        reference_size,
        open: vec![false; offsets.len()],
        offsets,
        budget: bytes
            .len()
            .saturating_mul(EXPANSION_PER_BYTE)
            .saturating_add(LEAST_EXPANSION),
    };
    decoder.object(top, 0)
}

fn read_big_endian(bytes: &[u8], offset: usize, width: usize) -> Option<usize> {
    let slice = bytes.get(offset..offset.checked_add(width)?)?;
    Some(
        slice
            .iter()
            .fold(0usize, |accumulator, &byte| (accumulator << 8) | byte as usize),
    )
}

/// What decoding one list keeps track of.
struct Decoder<'bytes> {
    objects: &'bytes [u8],
    offsets: Vec<usize>,
    reference_size: usize,
    /// The containers being decoded, none of which may hold itself.
    open: Vec<bool>,
    /// What may still be written out; shared objects are counted every time.
    budget: usize,
}

impl Decoder<'_> {
    fn spend(&mut self, amount: usize) -> Option<()> {
        self.budget = self.budget.checked_sub(amount)?;
        Some(())
    }

    /// The object number at `start`, one reference long.
    fn reference(&self, start: usize) -> Option<usize> {
        read_big_endian(self.objects, start, self.reference_size)
    }

    fn object(&mut self, index: usize, depth: usize) -> Option<Value> {
        if depth > MAX_NESTING_DEPTH || *self.open.get(index)? {
            return None;
        }
        self.spend(1)?;
        let bytes = self.objects;
        let offset = *self.offsets.get(index)?;
        let marker = *bytes.get(offset)?;
        let (kind, info) = (marker >> 4, (marker & 0x0F) as usize);
        let read_length = |base: usize| -> Option<(usize, usize)> {
            if info != 0x0F {
                return Some((info, base + 1));
            }
            let int_marker = *bytes.get(base + 1)?;
            let width = 1usize << (int_marker & 0x0F);
            // Everything counted here takes at least a byte each.
            let count = read_big_endian(bytes, base + 2, width).filter(|&count| count <= bytes.len())?;
            Some((count, base + 2 + width))
        };
        Some(match kind {
            0x0 => match info {
                8 => Value::Bool(false),
                9 => Value::Bool(true),
                _ => Value::Integer(0),
            },
            0x1 => {
                let width = 1usize << info;
                let raw = bytes.get(offset + 1..offset + 1 + width)?;
                match width {
                    1 | 2 | 4 => Value::Integer(raw.iter().fold(0, |whole, &byte| (whole << 8) | i64::from(byte))),
                    8 => Value::Integer(i64::from_be_bytes(raw.try_into().ok()?)),
                    16 => {
                        let wide = i128::from_be_bytes(raw.try_into().ok()?);
                        match i64::try_from(wide) {
                            Ok(signed) => Value::Integer(signed),
                            Err(_) => Value::Unsigned(u64::try_from(wide).ok()?),
                        }
                    }
                    _ => return None,
                }
            }
            0x2 => {
                let width = 1usize << info;
                let raw = bytes.get(offset + 1..offset + 1 + width)?;
                Value::Real(if width == 4 {
                    f32::from_be_bytes(raw.try_into().ok()?) as f64
                } else {
                    f64::from_be_bytes(raw.try_into().ok()?)
                })
            }
            0x8 => Value::Uid(read_big_endian(bytes, offset + 1, info + 1)? as u64),
            0x3 => Value::Date(f64::from_be_bytes(bytes.get(offset + 1..offset + 9)?.try_into().ok()?)),
            0x4 => {
                let (count, start) = read_length(offset)?;
                let raw = bytes.get(start..start.checked_add(count)?)?;
                self.spend(raw.len())?;
                Value::Data(raw.to_vec())
            }
            0x5 => {
                let (count, start) = read_length(offset)?;
                let raw = bytes.get(start..start.checked_add(count)?)?;
                self.spend(raw.len())?;
                Value::String(String::from_utf8_lossy(raw).into_owned())
            }
            0x6 => {
                let (count, start) = read_length(offset)?;
                let raw = bytes.get(start..start.checked_add(count.checked_mul(2)?)?)?;
                self.spend(raw.len())?;
                let units: Vec<u16> = raw
                    .chunks_exact(2)
                    .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                    .collect();
                Value::String(String::from_utf16_lossy(&units))
            }
            0xA => {
                let (count, start) = read_length(offset)?;
                // All the references have to be there before room is made for what they name.
                bytes.get(start..start.checked_add(count.checked_mul(self.reference_size)?)?)?;
                let mut items = Vec::new();
                items.try_reserve_exact(count.min(self.budget)).ok()?;
                self.open[index] = true;
                for place in 0..count {
                    let child = self.reference(start + place * self.reference_size)?;
                    items.push(self.object(child, depth + 1)?);
                }
                self.open[index] = false;
                Value::Array(items)
            }
            0xD => {
                let (count, start) = read_length(offset)?;
                let span = count.checked_mul(2 * self.reference_size)?;
                bytes.get(start..start.checked_add(span)?)?;
                let mut entries = Vec::new();
                entries.try_reserve_exact(count.min(self.budget)).ok()?;
                self.open[index] = true;
                for place in 0..count {
                    let key = self.reference(start + place * self.reference_size)?;
                    let value = self.reference(start + (count + place) * self.reference_size)?;
                    let key = match self.object(key, depth + 1)? {
                        Value::String(text) => text,
                        _ => return None,
                    };
                    entries.push((key, self.object(value, depth + 1)?));
                }
                self.open[index] = false;
                Value::Dict(entries)
            }
            _ => return None,
        })
    }
}
