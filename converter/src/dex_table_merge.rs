//! Parses DEX headers/map lists and merges new `LegacyCompat` string, type, proto, and method IDs.
//!
//! Used by `dex_tables.rs` before re-emitting a DEX file's data sections. Uses `dex_sections.rs` and
//! `little_endian.rs`.
//!
//! Keeps every index mapping strictly order-preserving so existing field IDs, annotations, and class data
//! stay in canonical DEX sort order while new entries land at their exact sorted positions.
//!
//! Main parts, in order: DEX map constants, merged table types (`MethodSpec`, `MergedDexTables`),
//! `merge_dex_tables()`, and the per-table parsers and mergers.

use std::collections::{BTreeSet, HashMap};

use crate::dex_sections::{align_four_offset, read_uleb, IndexMaps};
use crate::little_endian::{read_half, read_word};

pub const DEX_HEADER_SIZE: usize = 0x70;
pub const DEX_ENDIAN_CONSTANT: u32 = 0x1234_5678;
pub const NO_INDEX: u32 = 0xFFFF_FFFF;
const MAX_SHORT_TABLE_SIZE: usize = 65_535;

pub const MAP_HEADER: u16 = 0x0000;
pub const MAP_STRING_ID: u16 = 0x0001;
pub const MAP_TYPE_ID: u16 = 0x0002;
pub const MAP_PROTO_ID: u16 = 0x0003;
pub const MAP_FIELD_ID: u16 = 0x0004;
pub const MAP_METHOD_ID: u16 = 0x0005;
pub const MAP_CLASS_DEF: u16 = 0x0006;
pub const MAP_CALL_SITE_ID: u16 = 0x0007;
pub const MAP_METHOD_HANDLE: u16 = 0x0008;
pub const MAP_LIST: u16 = 0x1000;
pub const MAP_TYPE_LIST: u16 = 0x1001;
pub const MAP_ANNOTATION_SET_REF: u16 = 0x1002;
pub const MAP_ANNOTATION_SET: u16 = 0x1003;
pub const MAP_CLASS_DATA: u16 = 0x2000;
pub const MAP_CODE: u16 = 0x2001;
pub const MAP_STRING_DATA: u16 = 0x2002;
pub const MAP_DEBUG_INFO: u16 = 0x2003;
pub const MAP_ANNOTATION: u16 = 0x2004;
pub const MAP_ENCODED_ARRAY: u16 = 0x2005;
pub const MAP_ANNOTATIONS_DIRECTORY: u16 = 0x2006;

/// One method reference to ensure exists in the rebuilt DEX file.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct MethodSpec {
    pub class_descriptor: &'static str,
    pub method_name: &'static str,
    pub return_type: &'static str,
    pub parameter_types: &'static [&'static str],
}

/// Counts and offsets of the fixed ID tables read from the original DEX header.
pub struct HeaderCounts {
    pub string_count: usize,
    pub string_offset: usize,
    pub type_count: usize,
    pub type_offset: usize,
    pub proto_count: usize,
    pub proto_offset: usize,
    pub field_count: usize,
    pub field_offset: usize,
    pub method_count: usize,
    pub method_offset: usize,
    pub class_count: usize,
    pub class_offset: usize,
}

/// One entry in the merged `string_ids` table: either raw original bytes or a newly inserted ASCII string.
pub enum StringEntry<'a> {
    Existing(&'a [u8]),
    Added(String),
}

/// One entry in the merged `proto_ids` table.
pub struct ProtoEntry {
    pub shorty_index: u32,
    pub return_type_index: u32,
    pub old_parameters_offset: Option<u32>,
    pub parameters: Vec<u16>,
}

/// All merged ID tables, existing type lists, map sections, and index remappings for a DEX rebuild.
pub struct MergedDexTables<'a> {
    pub counts: HeaderCounts,
    pub sections: HashMap<u16, (usize, usize)>,
    pub strings: Vec<StringEntry<'a>>,
    pub type_descriptors: Vec<u32>,
    pub existing_type_lists: Vec<(u32, Vec<u16>)>,
    pub protos: Vec<ProtoEntry>,
    pub methods: Vec<(u16, u32, u16)>,
    pub maps: IndexMaps,
}

struct MergedStrings<'a> {
    entries: Vec<StringEntry<'a>>,
    old_to_new: Vec<u32>,
    lookup: HashMap<String, u32>,
}

struct MergedTypes {
    descriptors: Vec<u32>,
    old_to_new: Vec<u32>,
    by_descriptor: HashMap<u32, u32>,
}

struct MergedProtos {
    entries: Vec<ProtoEntry>,
    old_to_new: Vec<u32>,
    by_key: HashMap<(u32, Vec<u16>), u32>,
}

struct MergedMethods {
    entries: Vec<(u16, u32, u16)>,
    old_to_new: Vec<u32>,
    spec_indices: Vec<u16>,
}

/// Validates `data`, reads its header and `map_list`, and merges all strings/types/protos/methods in `specs`.
pub fn merge_dex_tables<'a>(data: &'a [u8], specs: &[MethodSpec]) -> Option<MergedDexTables<'a>> {
    let (counts, sections) = parse_header_and_map(data)?;
    let merged_strings = merge_strings(data, &counts, specs)?;
    let merged_types = merge_types(data, &counts, &merged_strings, specs)?;
    let existing_type_lists = read_type_lists(data, &sections, &merged_types.old_to_new)?;
    let merged_protos = merge_protos(
        data,
        &counts,
        &merged_strings,
        &merged_types,
        &existing_type_lists,
        specs,
    )?;
    let merged_methods = merge_methods(data, &counts, &merged_strings, &merged_types, &merged_protos, specs)?;
    let maps = IndexMaps {
        strings: merged_strings.old_to_new,
        types: merged_types.old_to_new,
        protos: merged_protos.old_to_new,
        methods: merged_methods.old_to_new,
        new_methods: merged_methods.spec_indices,
    };
    Some(MergedDexTables {
        counts,
        sections,
        strings: merged_strings.entries,
        type_descriptors: merged_types.descriptors,
        existing_type_lists,
        protos: merged_protos.entries,
        methods: merged_methods.entries,
        maps,
    })
}

fn parse_header_and_map(data: &[u8]) -> Option<(HeaderCounts, HashMap<u16, (usize, usize)>)> {
    if data.len() < DEX_HEADER_SIZE || !data.starts_with(b"dex\n") || data[7] != 0 {
        return None;
    }
    if read_word(data, 0x20)? as usize != data.len()
        || read_word(data, 0x24)? as usize != DEX_HEADER_SIZE
        || read_word(data, 0x28)? != DEX_ENDIAN_CONSTANT
        || read_word(data, 0x2C)? != 0
    {
        return None;
    }
    let counts = HeaderCounts {
        string_count: read_word(data, 0x38)? as usize,
        string_offset: read_word(data, 0x3C)? as usize,
        type_count: read_word(data, 0x40)? as usize,
        type_offset: read_word(data, 0x44)? as usize,
        proto_count: read_word(data, 0x48)? as usize,
        proto_offset: read_word(data, 0x4C)? as usize,
        field_count: read_word(data, 0x50)? as usize,
        field_offset: read_word(data, 0x54)? as usize,
        method_count: read_word(data, 0x58)? as usize,
        method_offset: read_word(data, 0x5C)? as usize,
        class_count: read_word(data, 0x60)? as usize,
        class_offset: read_word(data, 0x64)? as usize,
    };
    let map_offset = read_word(data, 0x34)? as usize;
    if map_offset == 0 {
        return None;
    }
    let map_count = read_word(data, map_offset)? as usize;
    let mut sections = HashMap::with_capacity(map_count);
    for index in 0..map_count {
        let entry = map_offset + 4 + index * 12;
        let item_type = read_half(data, entry)?;
        let size = read_word(data, entry + 4)? as usize;
        let offset = read_word(data, entry + 8)? as usize;
        if !is_supported_map_type(item_type) || sections.insert(item_type, (size, offset)).is_some() {
            return None;
        }
    }
    if sections
        .get(&MAP_STRING_DATA)
        .is_some_and(|&(size, _)| size != counts.string_count)
    {
        return None;
    }
    Some((counts, sections))
}

fn is_supported_map_type(item_type: u16) -> bool {
    matches!(
        item_type,
        MAP_HEADER
            | MAP_STRING_ID
            | MAP_TYPE_ID
            | MAP_PROTO_ID
            | MAP_FIELD_ID
            | MAP_METHOD_ID
            | MAP_CLASS_DEF
            | MAP_CALL_SITE_ID
            | MAP_METHOD_HANDLE
            | MAP_LIST
            | MAP_TYPE_LIST
            | MAP_ANNOTATION_SET_REF
            | MAP_ANNOTATION_SET
            | MAP_CLASS_DATA
            | MAP_CODE
            | MAP_STRING_DATA
            | MAP_DEBUG_INFO
            | MAP_ANNOTATION
            | MAP_ENCODED_ARRAY
            | MAP_ANNOTATIONS_DIRECTORY
    )
}

fn merge_strings<'a>(data: &'a [u8], counts: &HeaderCounts, specs: &[MethodSpec]) -> Option<MergedStrings<'a>> {
    let mut needed = BTreeSet::new();
    for spec in specs {
        needed.insert(spec.class_descriptor.to_string());
        needed.insert(spec.method_name.to_string());
        needed.insert(spec.return_type.to_string());
        for &parameter in spec.parameter_types {
            needed.insert(parameter.to_string());
        }
        needed.insert(build_shorty(spec.return_type, spec.parameter_types)?);
    }

    let mut existing: Vec<(&'a [u8], Vec<u16>)> = Vec::with_capacity(counts.string_count);
    let mut existing_needed = BTreeSet::new();
    for index in 0..counts.string_count {
        let data_offset = read_word(data, counts.string_offset + index * 4)? as usize;
        let mut cursor = data_offset;
        read_uleb(data, &mut cursor)?;
        let rest = data.get(cursor..)?;
        let nul_position = rest.iter().position(|&byte| byte == 0)?;
        let text_bytes = &rest[..nul_position];
        let raw_slice = &data[data_offset..=cursor + nul_position];
        if let Ok(text) = std::str::from_utf8(text_bytes) {
            if needed.contains(text) {
                existing_needed.insert(text.to_string());
            }
        }
        existing.push((raw_slice, mutf8_to_utf16(text_bytes)));
    }

    let mut added: Vec<(String, Vec<u16>)> = needed
        .iter()
        .filter(|text| !existing_needed.contains(*text))
        .map(|text| (text.clone(), text.encode_utf16().collect()))
        .collect();
    added.sort_by(|left, right| left.1.cmp(&right.1));

    let mut entries = Vec::with_capacity(existing.len() + added.len());
    let mut old_to_new = vec![0u32; existing.len()];
    let mut lookup = HashMap::with_capacity(needed.len());
    let (mut old_index, mut add_index) = (0usize, 0usize);
    while old_index < existing.len() || add_index < added.len() {
        let take_added = if old_index >= existing.len() {
            true
        } else if add_index >= added.len() {
            false
        } else {
            added[add_index].1 < existing[old_index].1
        };
        let new_index = u32::try_from(entries.len()).ok()?;
        if take_added {
            let text = added[add_index].0.clone();
            lookup.insert(text.clone(), new_index);
            entries.push(StringEntry::Added(text));
            add_index += 1;
        } else {
            let raw = existing[old_index].0;
            let mut cursor = 0usize;
            read_uleb(raw, &mut cursor)?;
            if let Ok(text) = std::str::from_utf8(&raw[cursor..raw.len() - 1]) {
                if needed.contains(text) {
                    lookup.insert(text.to_string(), new_index);
                }
            }
            old_to_new[old_index] = new_index;
            entries.push(StringEntry::Existing(raw));
            old_index += 1;
        }
    }
    Some(MergedStrings {
        entries,
        old_to_new,
        lookup,
    })
}

fn merge_types(
    data: &[u8],
    counts: &HeaderCounts,
    strings: &MergedStrings<'_>,
    specs: &[MethodSpec],
) -> Option<MergedTypes> {
    let mut existing = Vec::with_capacity(counts.type_count);
    let mut present = BTreeSet::new();
    for index in 0..counts.type_count {
        let old_descriptor = read_word(data, counts.type_offset + index * 4)?;
        let new_descriptor = *strings.old_to_new.get(old_descriptor as usize)?;
        existing.push(new_descriptor);
        present.insert(new_descriptor);
    }
    let mut added = BTreeSet::new();
    for spec in specs {
        for &name in std::iter::once(&spec.class_descriptor)
            .chain(std::iter::once(&spec.return_type))
            .chain(spec.parameter_types.iter())
        {
            let descriptor = *strings.lookup.get(name)?;
            if !present.contains(&descriptor) {
                added.insert(descriptor);
            }
        }
    }
    let added: Vec<u32> = added.into_iter().collect();
    if existing.len() + added.len() > MAX_SHORT_TABLE_SIZE {
        return None;
    }
    let mut descriptors = Vec::with_capacity(existing.len() + added.len());
    let mut old_to_new = vec![0u32; existing.len()];
    let mut by_descriptor = HashMap::with_capacity(existing.len() + added.len());
    let (mut old_index, mut add_index) = (0usize, 0usize);
    while old_index < existing.len() || add_index < added.len() {
        let take_added = if old_index >= existing.len() {
            true
        } else if add_index >= added.len() {
            false
        } else {
            added[add_index] < existing[old_index]
        };
        let new_index = descriptors.len() as u32;
        if take_added {
            let descriptor = added[add_index];
            descriptors.push(descriptor);
            by_descriptor.insert(descriptor, new_index);
            add_index += 1;
        } else {
            let descriptor = existing[old_index];
            descriptors.push(descriptor);
            old_to_new[old_index] = new_index;
            by_descriptor.insert(descriptor, new_index);
            old_index += 1;
        }
    }
    Some(MergedTypes {
        descriptors,
        old_to_new,
        by_descriptor,
    })
}

fn read_type_lists(
    data: &[u8],
    sections: &HashMap<u16, (usize, usize)>,
    type_map: &[u32],
) -> Option<Vec<(u32, Vec<u16>)>> {
    let Some(&(count, start)) = sections.get(&MAP_TYPE_LIST) else {
        return Some(Vec::new());
    };
    let mut lists = Vec::with_capacity(count);
    let mut cursor = start;
    for _ in 0..count {
        cursor = align_four_offset(cursor);
        let old_offset = u32::try_from(cursor).ok()?;
        let size = read_word(data, cursor)? as usize;
        cursor += 4;
        let mut types = Vec::with_capacity(size);
        for _ in 0..size {
            let old_type = read_half(data, cursor)? as usize;
            cursor += 2;
            types.push(u16::try_from(*type_map.get(old_type)?).ok()?);
        }
        lists.push((old_offset, types));
    }
    Some(lists)
}

fn merge_protos(
    data: &[u8],
    counts: &HeaderCounts,
    strings: &MergedStrings<'_>,
    types: &MergedTypes,
    existing_type_lists: &[(u32, Vec<u16>)],
    specs: &[MethodSpec],
) -> Option<MergedProtos> {
    let list_lookup: HashMap<u32, &[u16]> = existing_type_lists
        .iter()
        .map(|(offset, list)| (*offset, list.as_slice()))
        .collect();
    let mut existing = Vec::with_capacity(counts.proto_count);
    let mut existing_keys = BTreeSet::new();
    for index in 0..counts.proto_count {
        let entry = counts.proto_offset + index * 12;
        let shorty_index = *strings.old_to_new.get(read_word(data, entry)? as usize)?;
        let return_type_index = *types.old_to_new.get(read_word(data, entry + 4)? as usize)?;
        let parameters_offset = read_word(data, entry + 8)?;
        let parameters = if parameters_offset == 0 {
            Vec::new()
        } else {
            list_lookup.get(&parameters_offset)?.to_vec()
        };
        existing_keys.insert((return_type_index, parameters.clone()));
        existing.push(ProtoEntry {
            shorty_index,
            return_type_index,
            old_parameters_offset: (parameters_offset != 0).then_some(parameters_offset),
            parameters,
        });
    }

    let mut added_map: HashMap<(u32, Vec<u16>), u32> = HashMap::new();
    for spec in specs {
        let shorty = build_shorty(spec.return_type, spec.parameter_types)?;
        let shorty_index = *strings.lookup.get(&shorty)?;
        let return_type_index = *types.by_descriptor.get(strings.lookup.get(spec.return_type)?)?;
        let mut parameters = Vec::with_capacity(spec.parameter_types.len());
        for &parameter in spec.parameter_types {
            let type_index = *types.by_descriptor.get(strings.lookup.get(parameter)?)?;
            parameters.push(u16::try_from(type_index).ok()?);
        }
        let key = (return_type_index, parameters);
        if !existing_keys.contains(&key) {
            added_map.entry(key).or_insert(shorty_index);
        }
    }
    let mut added: Vec<ProtoEntry> = added_map
        .into_iter()
        .map(|((return_type_index, parameters), shorty_index)| ProtoEntry {
            shorty_index,
            return_type_index,
            old_parameters_offset: None,
            parameters,
        })
        .collect();
    added.sort_by(|left, right| {
        left.return_type_index
            .cmp(&right.return_type_index)
            .then_with(|| left.parameters.cmp(&right.parameters))
    });
    if existing.len() + added.len() > MAX_SHORT_TABLE_SIZE {
        return None;
    }

    let mut entries = Vec::with_capacity(existing.len() + added.len());
    let mut old_to_new = vec![0u32; existing.len()];
    let mut by_key = HashMap::with_capacity(existing.len() + added.len());
    let mut existing_iter = existing.into_iter().enumerate().peekable();
    let mut added_iter = added.into_iter().peekable();
    while existing_iter.peek().is_some() || added_iter.peek().is_some() {
        let take_added = match (existing_iter.peek(), added_iter.peek()) {
            (None, Some(_)) => true,
            (Some(_), None) => false,
            (Some((_, left)), Some(right)) => {
                (right.return_type_index, &right.parameters) < (left.return_type_index, &left.parameters)
            }
            (None, None) => break,
        };
        let new_index = entries.len() as u32;
        if take_added {
            let entry = added_iter.next()?;
            by_key.insert((entry.return_type_index, entry.parameters.clone()), new_index);
            entries.push(entry);
        } else {
            let (old_index, entry) = existing_iter.next()?;
            old_to_new[old_index] = new_index;
            by_key.insert((entry.return_type_index, entry.parameters.clone()), new_index);
            entries.push(entry);
        }
    }
    Some(MergedProtos {
        entries,
        old_to_new,
        by_key,
    })
}

fn merge_methods(
    data: &[u8],
    counts: &HeaderCounts,
    strings: &MergedStrings<'_>,
    types: &MergedTypes,
    protos: &MergedProtos,
    specs: &[MethodSpec],
) -> Option<MergedMethods> {
    let mut existing = Vec::with_capacity(counts.method_count);
    let mut present = BTreeSet::new();
    for index in 0..counts.method_count {
        let entry = counts.method_offset + index * 8;
        let class_index = u16::try_from(*types.old_to_new.get(read_half(data, entry)? as usize)?).ok()?;
        let proto_index = u16::try_from(*protos.old_to_new.get(read_half(data, entry + 2)? as usize)?).ok()?;
        let name_index = *strings.old_to_new.get(read_word(data, entry + 4)? as usize)?;
        let key = (class_index, name_index, proto_index);
        existing.push(key);
        present.insert(key);
    }

    let mut spec_keys = Vec::with_capacity(specs.len());
    let mut added_set = BTreeSet::new();
    for spec in specs {
        let class_index = u16::try_from(*types.by_descriptor.get(strings.lookup.get(spec.class_descriptor)?)?).ok()?;
        let name_index = *strings.lookup.get(spec.method_name)?;
        let return_type_index = *types.by_descriptor.get(strings.lookup.get(spec.return_type)?)?;
        let mut parameters = Vec::with_capacity(spec.parameter_types.len());
        for &parameter in spec.parameter_types {
            parameters.push(u16::try_from(*types.by_descriptor.get(strings.lookup.get(parameter)?)?).ok()?);
        }
        let proto_index = u16::try_from(*protos.by_key.get(&(return_type_index, parameters))?).ok()?;
        let key = (class_index, name_index, proto_index);
        spec_keys.push(key);
        if !present.contains(&key) {
            added_set.insert(key);
        }
    }
    let added: Vec<(u16, u32, u16)> = added_set.into_iter().collect();
    if existing.len() + added.len() > MAX_SHORT_TABLE_SIZE {
        return None;
    }

    let mut entries = Vec::with_capacity(existing.len() + added.len());
    let mut old_to_new = vec![0u32; existing.len()];
    let mut by_key = HashMap::with_capacity(existing.len() + added.len());
    let (mut old_index, mut add_index) = (0usize, 0usize);
    while old_index < existing.len() || add_index < added.len() {
        let take_added = if old_index >= existing.len() {
            true
        } else if add_index >= added.len() {
            false
        } else {
            added[add_index] < existing[old_index]
        };
        let new_index = entries.len() as u32;
        if take_added {
            let key = added[add_index];
            entries.push(key);
            by_key.insert(key, u16::try_from(new_index).ok()?);
            add_index += 1;
        } else {
            let key = existing[old_index];
            entries.push(key);
            old_to_new[old_index] = new_index;
            by_key.insert(key, u16::try_from(new_index).ok()?);
            old_index += 1;
        }
    }
    let spec_indices: Vec<u16> = spec_keys
        .into_iter()
        .map(|key| by_key.get(&key).copied())
        .collect::<Option<Vec<_>>>()?;
    Some(MergedMethods {
        entries,
        old_to_new,
        spec_indices,
    })
}

fn mutf8_to_utf16(bytes: &[u8]) -> Vec<u16> {
    let mut units = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let first = bytes[index];
        if first < 0x80 {
            units.push(u16::from(first));
            index += 1;
        } else if (first & 0xE0) == 0xC0 && index + 1 < bytes.len() {
            units.push((u16::from(first & 0x1F) << 6) | u16::from(bytes[index + 1] & 0x3F));
            index += 2;
        } else if (first & 0xF0) == 0xE0 && index + 2 < bytes.len() {
            units.push(
                (u16::from(first & 0x0F) << 12)
                    | (u16::from(bytes[index + 1] & 0x3F) << 6)
                    | u16::from(bytes[index + 2] & 0x3F),
            );
            index += 3;
        } else {
            units.push(u16::from(first));
            index += 1;
        }
    }
    units
}

fn build_shorty(return_type: &str, parameter_types: &[&str]) -> Option<String> {
    let mut shorty = String::with_capacity(1 + parameter_types.len());
    shorty.push(shorty_char(return_type)?);
    for &parameter in parameter_types {
        shorty.push(shorty_char(parameter)?);
    }
    Some(shorty)
}

fn shorty_char(descriptor: &str) -> Option<char> {
    match descriptor.as_bytes().first()? {
        b'L' | b'[' => Some('L'),
        &code @ (b'V' | b'Z' | b'B' | b'S' | b'C' | b'I' | b'J' | b'F' | b'D') => Some(code as char),
        _ => None,
    }
}
