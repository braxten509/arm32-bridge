//! Re-encodes variable-length DEX data sections with remapped string, type, proto, and method indices.
//!
//! Used by `dex_tables.rs` when inserting new `LegacyCompat` method references into a game's dex file.
//! Uses `dex_reader::instruction_length` and `little_endian::{read_half, read_word}`.
//!
//! Preserves exact DEX alignment rules, updates `try_item` handler offsets when catch-handler ULEB128
//! lengths grow, and applies in-place `CallRedirect` opcode and method replacements inside code items.
//!
//! Main parts, in order: `IndexMaps` and `CallRedirect`, alignment and LEB128 helpers, encoded-value
//! and annotation section re-emitters, `debug_info_item` re-emitter, `code_item` re-emitter, and
//! `class_data_item` re-emitter.

use std::collections::HashMap;

use crate::dex_reader::instruction_length;
use crate::little_endian::{read_half, read_word};

/// Index remappings computed by `dex_tables.rs` (all strictly order-preserving).
pub struct IndexMaps {
    pub strings: Vec<u32>,
    pub types: Vec<u32>,
    pub protos: Vec<u32>,
    pub methods: Vec<u32>,
    pub new_methods: Vec<u16>,
}

/// One invoke instruction inside a `code_item` to redirect to a newly added method index.
#[derive(Clone, Copy)]
pub struct CallRedirect {
    pub code_offset: usize,
    pub unit_index: usize,
    pub new_opcode: u8,
    pub target_spec: usize,
}

/// Pads `output` with zero bytes to the next 4-byte boundary.
pub fn align_four(output: &mut Vec<u8>) {
    while !output.len().is_multiple_of(4) {
        output.push(0);
    }
}

/// Rounds `offset` up to the next 4-byte boundary.
pub fn align_four_offset(offset: usize) -> usize {
    (offset + 3) & !3
}

/// Reads an unsigned LEB128 integer at `at`, advancing `at`.
pub fn read_uleb(data: &[u8], at: &mut usize) -> Option<u32> {
    let mut value = 0u32;
    for shift in (0..35).step_by(7) {
        let byte = *data.get(*at)?;
        *at += 1;
        value |= u32::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// Reads a signed LEB128 integer at `at`, advancing `at`.
pub fn read_sleb(data: &[u8], at: &mut usize) -> Option<i32> {
    let mut value = 0i32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let byte = *data.get(*at)?;
        *at += 1;
        value |= i32::from(byte & 0x7F) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            if shift < 32 && (byte & 0x40) != 0 {
                value |= !0i32 << shift;
            }
            return Some(value);
        }
    }
    None
}

/// Appends an unsigned LEB128 integer to `output`.
pub fn write_uleb(output: &mut Vec<u8>, mut value: u32) {
    loop {
        let mut byte = (value & 0x7F) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        output.push(byte);
        if value == 0 {
            break;
        }
    }
}

/// Appends a signed LEB128 integer to `output`.
pub fn write_sleb(output: &mut Vec<u8>, mut value: i32) {
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        let done = (value == 0 && (byte & 0x40) == 0) || (value == -1 && (byte & 0x40) != 0);
        output.push(if done { byte } else { byte | 0x80 });
        if done {
            break;
        }
    }
}

/// Re-encodes all `encoded_array_item` entries and returns their old-to-new offset map.
pub fn rewrite_encoded_arrays(
    data: &[u8],
    start: usize,
    count: usize,
    maps: &IndexMaps,
    output: &mut Vec<u8>,
) -> Option<HashMap<u32, u32>> {
    let mut offsets = HashMap::with_capacity(count);
    let mut cursor = start;
    for _ in 0..count {
        let old_offset = u32::try_from(cursor).ok()?;
        let new_offset = u32::try_from(output.len()).ok()?;
        rewrite_encoded_array(data, &mut cursor, maps, output)?;
        offsets.insert(old_offset, new_offset);
    }
    Some(offsets)
}

/// Re-encodes all `annotation_item` entries and returns their old-to-new offset map.
pub fn rewrite_annotations(
    data: &[u8],
    start: usize,
    count: usize,
    maps: &IndexMaps,
    output: &mut Vec<u8>,
) -> Option<HashMap<u32, u32>> {
    let mut offsets = HashMap::with_capacity(count);
    let mut cursor = start;
    for _ in 0..count {
        let old_offset = u32::try_from(cursor).ok()?;
        let new_offset = u32::try_from(output.len()).ok()?;
        output.push(*data.get(cursor)?);
        cursor += 1;
        rewrite_encoded_annotation(data, &mut cursor, maps, output)?;
        offsets.insert(old_offset, new_offset);
    }
    Some(offsets)
}

/// Re-encodes all `annotation_set_item` entries and returns their old-to-new offset map.
pub fn rewrite_annotation_sets(
    data: &[u8],
    start: usize,
    count: usize,
    annotation_offsets: &HashMap<u32, u32>,
    output: &mut Vec<u8>,
) -> Option<HashMap<u32, u32>> {
    rewrite_offset_lists(data, start, count, annotation_offsets, false, output)
}

/// Re-encodes all `annotation_set_ref_list` entries and returns their old-to-new offset map.
pub fn rewrite_annotation_set_refs(
    data: &[u8],
    start: usize,
    count: usize,
    set_offsets: &HashMap<u32, u32>,
    output: &mut Vec<u8>,
) -> Option<HashMap<u32, u32>> {
    rewrite_offset_lists(data, start, count, set_offsets, true, output)
}

/// Re-encodes all `annotations_directory_item` entries and returns their old-to-new offset map.
pub fn rewrite_annotations_directories(
    data: &[u8],
    start: usize,
    count: usize,
    maps: &IndexMaps,
    set_offsets: &HashMap<u32, u32>,
    reference_offsets: &HashMap<u32, u32>,
    output: &mut Vec<u8>,
) -> Option<HashMap<u32, u32>> {
    let mut offsets = HashMap::with_capacity(count);
    let mut cursor = start;
    for _ in 0..count {
        cursor = align_four_offset(cursor);
        align_four(output);
        let old_offset = u32::try_from(cursor).ok()?;
        let new_offset = u32::try_from(output.len()).ok()?;
        let class_offset = read_word(data, cursor)?;
        let fields_size = read_word(data, cursor + 4)? as usize;
        let methods_size = read_word(data, cursor + 8)? as usize;
        let parameters_size = read_word(data, cursor + 12)? as usize;
        cursor += 16;
        push_word(output, map_optional_offset(class_offset, set_offsets)?);
        push_word(output, fields_size as u32);
        push_word(output, methods_size as u32);
        push_word(output, parameters_size as u32);
        for _ in 0..fields_size {
            let field_index = read_word(data, cursor)?;
            let annotation_offset = read_word(data, cursor + 4)?;
            cursor += 8;
            push_word(output, field_index);
            push_word(output, map_optional_offset(annotation_offset, set_offsets)?);
        }
        for _ in 0..methods_size {
            let old_method = read_word(data, cursor)?;
            let annotation_offset = read_word(data, cursor + 4)?;
            cursor += 8;
            push_word(output, *maps.methods.get(old_method as usize)?);
            push_word(output, map_optional_offset(annotation_offset, set_offsets)?);
        }
        for _ in 0..parameters_size {
            let old_method = read_word(data, cursor)?;
            let annotation_offset = read_word(data, cursor + 4)?;
            cursor += 8;
            push_word(output, *maps.methods.get(old_method as usize)?);
            push_word(output, map_optional_offset(annotation_offset, reference_offsets)?);
        }
        offsets.insert(old_offset, new_offset);
    }
    Some(offsets)
}

/// Re-encodes all `debug_info_item` entries and returns their old-to-new offset map.
pub fn rewrite_debug_infos(
    data: &[u8],
    start: usize,
    count: usize,
    maps: &IndexMaps,
    output: &mut Vec<u8>,
) -> Option<HashMap<u32, u32>> {
    let mut offsets = HashMap::with_capacity(count);
    let mut cursor = start;
    for _ in 0..count {
        let old_offset = u32::try_from(cursor).ok()?;
        let new_offset = u32::try_from(output.len()).ok()?;
        let line_start = read_uleb(data, &mut cursor)?;
        let parameter_count = read_uleb(data, &mut cursor)?;
        write_uleb(output, line_start);
        write_uleb(output, parameter_count);
        for _ in 0..parameter_count {
            let raw_name = read_uleb(data, &mut cursor)?;
            write_uleb(output, remap_uleb_plus_one(raw_name, &maps.strings)?);
        }
        loop {
            let opcode = *data.get(cursor)?;
            cursor += 1;
            output.push(opcode);
            match opcode {
                0x00 => break,
                0x01 | 0x05 | 0x06 => write_uleb(output, read_uleb(data, &mut cursor)?),
                0x02 => write_sleb(output, read_sleb(data, &mut cursor)?),
                0x03 | 0x04 => {
                    let register = read_uleb(data, &mut cursor)?;
                    let name = remap_uleb_plus_one(read_uleb(data, &mut cursor)?, &maps.strings)?;
                    let kind = remap_uleb_plus_one(read_uleb(data, &mut cursor)?, &maps.types)?;
                    write_uleb(output, register);
                    write_uleb(output, name);
                    write_uleb(output, kind);
                    if opcode == 0x04 {
                        let signature = remap_uleb_plus_one(read_uleb(data, &mut cursor)?, &maps.strings)?;
                        write_uleb(output, signature);
                    }
                }
                0x09 => write_uleb(
                    output,
                    remap_uleb_plus_one(read_uleb(data, &mut cursor)?, &maps.strings)?,
                ),
                _ => {}
            }
        }
        offsets.insert(old_offset, new_offset);
    }
    Some(offsets)
}

/// Re-encodes all `code_item` entries, applying index remaps and call redirects, and returns their offset map.
pub fn rewrite_code_items(
    data: &[u8],
    start: usize,
    count: usize,
    maps: &IndexMaps,
    debug_offsets: &HashMap<u32, u32>,
    redirects: &[CallRedirect],
    output: &mut Vec<u8>,
) -> Option<HashMap<u32, u32>> {
    let mut redirect_lookup: HashMap<(usize, usize), CallRedirect> = HashMap::with_capacity(redirects.len());
    for &redirect in redirects {
        redirect_lookup.insert((redirect.code_offset, redirect.unit_index), redirect);
    }
    let mut offsets = HashMap::with_capacity(count);
    let mut cursor = start;
    for _ in 0..count {
        cursor = align_four_offset(cursor);
        align_four(output);
        let code_offset = cursor;
        let new_offset = u32::try_from(output.len()).ok()?;
        let header = data.get(cursor..cursor + 16)?;
        let tries_size = read_half(data, cursor + 6)? as usize;
        let old_debug = read_word(data, cursor + 8)?;
        let instruction_size = read_word(data, cursor + 12)? as usize;
        let new_debug = map_optional_offset(old_debug, debug_offsets)?;
        output.extend_from_slice(&header[..8]);
        push_word(output, new_debug);
        push_word(output, instruction_size as u32);
        cursor += 16;
        let mut units = Vec::with_capacity(instruction_size);
        for index in 0..instruction_size {
            units.push(read_half(data, cursor + index * 2)?);
        }
        cursor += instruction_size * 2;
        rewrite_instructions(code_offset, &mut units, maps, &redirect_lookup)?;
        for unit in units {
            output.extend_from_slice(&unit.to_le_bytes());
        }
        if tries_size > 0 {
            if instruction_size % 2 == 1 {
                cursor += 2;
                output.extend_from_slice(&[0, 0]);
            }
            rewrite_tries_and_handlers(data, &mut cursor, tries_size, maps, output)?;
        }
        offsets.insert(u32::try_from(code_offset).ok()?, new_offset);
    }
    Some(offsets)
}

/// Re-encodes all `class_data_item` entries and returns their old-to-new offset map.
pub fn rewrite_class_datas(
    data: &[u8],
    start: usize,
    count: usize,
    maps: &IndexMaps,
    code_offsets: &HashMap<u32, u32>,
    output: &mut Vec<u8>,
) -> Option<HashMap<u32, u32>> {
    let mut offsets = HashMap::with_capacity(count);
    let mut cursor = start;
    for _ in 0..count {
        let old_offset = u32::try_from(cursor).ok()?;
        let new_offset = u32::try_from(output.len()).ok()?;
        let static_fields = read_uleb(data, &mut cursor)?;
        let instance_fields = read_uleb(data, &mut cursor)?;
        let direct_methods = read_uleb(data, &mut cursor)?;
        let virtual_methods = read_uleb(data, &mut cursor)?;
        write_uleb(output, static_fields);
        write_uleb(output, instance_fields);
        write_uleb(output, direct_methods);
        write_uleb(output, virtual_methods);
        for field_count in [static_fields, instance_fields] {
            for _ in 0..field_count {
                write_uleb(output, read_uleb(data, &mut cursor)?);
                write_uleb(output, read_uleb(data, &mut cursor)?);
            }
        }
        for method_count in [direct_methods, virtual_methods] {
            let mut old_method = 0u32;
            let mut previous_new = 0u32;
            for index in 0..method_count {
                old_method = old_method.checked_add(read_uleb(data, &mut cursor)?)?;
                let access_flags = read_uleb(data, &mut cursor)?;
                let old_code = read_uleb(data, &mut cursor)?;
                let new_method = *maps.methods.get(old_method as usize)?;
                let delta = if index == 0 {
                    new_method
                } else {
                    new_method.checked_sub(previous_new)?
                };
                previous_new = new_method;
                let new_code = map_optional_offset(old_code, code_offsets)?;
                write_uleb(output, delta);
                write_uleb(output, access_flags);
                write_uleb(output, new_code);
            }
        }
        offsets.insert(old_offset, new_offset);
    }
    Some(offsets)
}

fn push_word(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn map_optional_offset(old_offset: u32, offsets: &HashMap<u32, u32>) -> Option<u32> {
    if old_offset == 0 {
        Some(0)
    } else {
        offsets.get(&old_offset).copied()
    }
}

fn remap_uleb_plus_one(raw: u32, map: &[u32]) -> Option<u32> {
    if raw == 0 {
        Some(0)
    } else {
        Some(*map.get((raw - 1) as usize)? + 1)
    }
}

fn write_unsigned_encoded(output: &mut Vec<u8>, value_type: u8, value: u32) {
    let bytes = value.to_le_bytes();
    let count = if value > 0xFF_FFFF {
        4
    } else if value > 0xFFFF {
        3
    } else if value > 0xFF {
        2
    } else {
        1
    };
    output.push(((count as u8 - 1) << 5) | value_type);
    output.extend_from_slice(&bytes[..count]);
}

fn read_unsigned_encoded(data: &[u8], at: &mut usize, count: usize) -> Option<u32> {
    if count == 0 || count > 4 {
        return None;
    }
    let slice = data.get(*at..*at + count)?;
    *at += count;
    let mut bytes = [0u8; 4];
    bytes[..count].copy_from_slice(slice);
    Some(u32::from_le_bytes(bytes))
}

fn rewrite_encoded_value(data: &[u8], at: &mut usize, maps: &IndexMaps, output: &mut Vec<u8>) -> Option<()> {
    let header = *data.get(*at)?;
    *at += 1;
    let value_type = header & 0x1F;
    let value_argument = (header >> 5) as usize;
    match value_type {
        0x00 | 0x02 | 0x03 | 0x04 | 0x06 | 0x10 | 0x11 | 0x16 | 0x19 | 0x1B => {
            let length = value_argument + 1;
            let bytes = data.get(*at..*at + length)?;
            *at += length;
            output.push(header);
            output.extend_from_slice(bytes);
        }
        0x15 | 0x17 | 0x18 | 0x1A => {
            let old = read_unsigned_encoded(data, at, value_argument + 1)?;
            let table = match value_type {
                0x15 => &maps.protos,
                0x17 => &maps.strings,
                0x18 => &maps.types,
                _ => &maps.methods,
            };
            write_unsigned_encoded(output, value_type, *table.get(old as usize)?);
        }
        0x1C => {
            output.push(header);
            rewrite_encoded_array(data, at, maps, output)?;
        }
        0x1D => {
            output.push(header);
            rewrite_encoded_annotation(data, at, maps, output)?;
        }
        0x1E | 0x1F => output.push(header),
        _ => return None,
    }
    Some(())
}

fn rewrite_encoded_array(data: &[u8], at: &mut usize, maps: &IndexMaps, output: &mut Vec<u8>) -> Option<()> {
    let count = read_uleb(data, at)?;
    write_uleb(output, count);
    for _ in 0..count {
        rewrite_encoded_value(data, at, maps, output)?;
    }
    Some(())
}

fn rewrite_encoded_annotation(data: &[u8], at: &mut usize, maps: &IndexMaps, output: &mut Vec<u8>) -> Option<()> {
    let old_type = read_uleb(data, at)?;
    let count = read_uleb(data, at)?;
    write_uleb(output, *maps.types.get(old_type as usize)?);
    write_uleb(output, count);
    for _ in 0..count {
        let old_name = read_uleb(data, at)?;
        write_uleb(output, *maps.strings.get(old_name as usize)?);
        rewrite_encoded_value(data, at, maps, output)?;
    }
    Some(())
}

fn rewrite_offset_lists(
    data: &[u8],
    start: usize,
    count: usize,
    item_offsets: &HashMap<u32, u32>,
    allow_zero: bool,
    output: &mut Vec<u8>,
) -> Option<HashMap<u32, u32>> {
    let mut offsets = HashMap::with_capacity(count);
    let mut cursor = start;
    for _ in 0..count {
        cursor = align_four_offset(cursor);
        align_four(output);
        let old_offset = u32::try_from(cursor).ok()?;
        let new_offset = u32::try_from(output.len()).ok()?;
        let size = read_word(data, cursor)? as usize;
        cursor += 4;
        push_word(output, size as u32);
        for _ in 0..size {
            let old_item = read_word(data, cursor)?;
            cursor += 4;
            let mapped = if allow_zero && old_item == 0 {
                0
            } else {
                *item_offsets.get(&old_item)?
            };
            push_word(output, mapped);
        }
        offsets.insert(old_offset, new_offset);
    }
    Some(offsets)
}

/// Bounds-checked instruction length in 16-bit code units (including switch and array payloads).
pub fn safe_instruction_length(units: &[u16]) -> Option<usize> {
    let first = *units.first()?;
    match first {
        0x0100 | 0x0200 if units.len() < 2 => return None,
        0x0300 if units.len() < 4 => return None,
        _ => {}
    }
    let length = instruction_length(units);
    (length > 0 && length <= units.len()).then_some(length)
}

fn rewrite_instructions(
    code_offset: usize,
    units: &mut [u16],
    maps: &IndexMaps,
    redirects: &HashMap<(usize, usize), CallRedirect>,
) -> Option<()> {
    let mut unit_position = 0;
    while unit_position < units.len() {
        let length = safe_instruction_length(&units[unit_position..])?;
        let first = units[unit_position];
        if matches!(first, 0x0100 | 0x0200 | 0x0300) {
            unit_position += length;
            continue;
        }
        if let Some(redirect) = redirects.get(&(code_offset, unit_position)) {
            if length < 2 {
                return None;
            }
            let target_method = *maps.new_methods.get(redirect.target_spec)?;
            units[unit_position] = (first & 0xFF00) | u16::from(redirect.new_opcode);
            units[unit_position + 1] = target_method;
            unit_position += length;
            continue;
        }
        let opcode = (first & 0xFF) as u8;
        match opcode {
            0x1A => {
                let mapped = *maps.strings.get(units[unit_position + 1] as usize)?;
                units[unit_position + 1] = u16::try_from(mapped).ok()?;
            }
            0x1B => {
                let old = u32::from(units[unit_position + 1]) | (u32::from(units[unit_position + 2]) << 16);
                let mapped = *maps.strings.get(old as usize)?;
                units[unit_position + 1] = mapped as u16;
                units[unit_position + 2] = (mapped >> 16) as u16;
            }
            0x1C | 0x1F | 0x20 | 0x22 | 0x23 | 0x24 | 0x25 => {
                let mapped = *maps.types.get(units[unit_position + 1] as usize)?;
                units[unit_position + 1] = u16::try_from(mapped).ok()?;
            }
            0x6E..=0x72 | 0x74..=0x78 => {
                let mapped = *maps.methods.get(units[unit_position + 1] as usize)?;
                units[unit_position + 1] = u16::try_from(mapped).ok()?;
            }
            0xFA | 0xFB => {
                let mapped_method = *maps.methods.get(units[unit_position + 1] as usize)?;
                let mapped_proto = *maps.protos.get(units[unit_position + 3] as usize)?;
                units[unit_position + 1] = u16::try_from(mapped_method).ok()?;
                units[unit_position + 3] = u16::try_from(mapped_proto).ok()?;
            }
            0xFF => {
                let mapped = *maps.protos.get(units[unit_position + 1] as usize)?;
                units[unit_position + 1] = u16::try_from(mapped).ok()?;
            }
            _ => {}
        }
        unit_position += length;
    }
    Some(())
}

fn rewrite_tries_and_handlers(
    data: &[u8],
    cursor: &mut usize,
    tries_size: usize,
    maps: &IndexMaps,
    output: &mut Vec<u8>,
) -> Option<()> {
    let mut tries = Vec::with_capacity(tries_size);
    for _ in 0..tries_size {
        let start_address = read_word(data, *cursor)?;
        let instruction_count = read_half(data, *cursor + 4)?;
        let handler_offset = read_half(data, *cursor + 6)?;
        *cursor += 8;
        tries.push((start_address, instruction_count, handler_offset));
    }
    let handlers_start = *cursor;
    let list_size = read_uleb(data, cursor)?;
    let mut encoded_handlers = Vec::new();
    write_uleb(&mut encoded_handlers, list_size);
    let mut handler_offset_map = HashMap::with_capacity(list_size as usize);
    for _ in 0..list_size {
        let old_relative = u16::try_from(*cursor - handlers_start).ok()?;
        let new_relative = u16::try_from(encoded_handlers.len()).ok()?;
        handler_offset_map.insert(old_relative, new_relative);
        let size = read_sleb(data, cursor)?;
        write_sleb(&mut encoded_handlers, size);
        for _ in 0..size.unsigned_abs() {
            let old_type = read_uleb(data, cursor)?;
            let catch_address = read_uleb(data, cursor)?;
            write_uleb(&mut encoded_handlers, *maps.types.get(old_type as usize)?);
            write_uleb(&mut encoded_handlers, catch_address);
        }
        if size <= 0 {
            write_uleb(&mut encoded_handlers, read_uleb(data, cursor)?);
        }
    }
    for (start_address, instruction_count, old_handler_offset) in tries {
        let new_handler_offset = *handler_offset_map.get(&old_handler_offset)?;
        push_word(output, start_address);
        output.extend_from_slice(&instruction_count.to_le_bytes());
        output.extend_from_slice(&new_handler_offset.to_le_bytes());
    }
    output.extend_from_slice(&encoded_handlers);
    Some(())
}
