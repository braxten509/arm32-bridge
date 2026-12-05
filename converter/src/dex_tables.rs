//! Rebuilds a DEX file with merged `LegacyCompat` method references and in-place call redirects.
//!
//! Used by `dex_runtime_shims.rs` to redirect Android 8/12/14 framework calls without altering bytecode
//! lengths, branch offsets, or try/catch ranges. Uses `dex_table_merge.rs`, `dex_sections.rs`,
//! `dex::reseal`, and `little_endian.rs`.
//!
//! Emits fixed ID tables, re-encodes every data section with remapped indices and redirects, writes
//! the sorted `map_list`, backpatches all section offsets, and reseals the header SHA-1 and Adler32.
//!
//! Main parts, in order: `MethodSpec` re-export, `TableOffsets`, `rebuild_dex_with_methods()`, data
//! section emitters, and table/header backpatchers.

use std::collections::{BTreeSet, HashMap};

use crate::dex::reseal;
use crate::dex_sections::{
    align_four, rewrite_annotation_set_refs, rewrite_annotation_sets, rewrite_annotations,
    rewrite_annotations_directories, rewrite_class_datas, rewrite_code_items, rewrite_debug_infos,
    rewrite_encoded_arrays, write_uleb, CallRedirect, IndexMaps,
};
pub use crate::dex_table_merge::MethodSpec;
use crate::dex_table_merge::{
    merge_dex_tables, HeaderCounts, ProtoEntry, StringEntry, DEX_ENDIAN_CONSTANT, DEX_HEADER_SIZE, MAP_ANNOTATION,
    MAP_ANNOTATIONS_DIRECTORY, MAP_ANNOTATION_SET, MAP_ANNOTATION_SET_REF, MAP_CALL_SITE_ID, MAP_CLASS_DATA,
    MAP_CLASS_DEF, MAP_CODE, MAP_DEBUG_INFO, MAP_ENCODED_ARRAY, MAP_FIELD_ID, MAP_HEADER, MAP_LIST, MAP_METHOD_HANDLE,
    MAP_METHOD_ID, MAP_PROTO_ID, MAP_STRING_DATA, MAP_STRING_ID, MAP_TYPE_ID, MAP_TYPE_LIST, NO_INDEX,
};
use crate::little_endian::{read_half, read_word, write_word};

struct TableOffsets {
    string_ids: usize,
    type_ids: usize,
    proto_ids: usize,
    field_ids: usize,
    method_ids: usize,
    class_defs: usize,
    data_start: usize,
    data_size: usize,
    map_offset: usize,
}

/// Rebuilds `data` with all `specs` added to the DEX ID tables and all `redirects` applied.
///
/// Returns `None` without modifying anything if the DEX uses unsupported map sections (such as
/// hidden-API class data), has a non-empty link section, or would overflow 16-bit table indices.
pub fn rebuild_dex_with_methods(data: &[u8], specs: &[MethodSpec], redirects: &[CallRedirect]) -> Option<Vec<u8>> {
    let merged = merge_dex_tables(data, specs)?;
    let counts = &merged.counts;
    let sections = &merged.sections;
    let maps = &merged.maps;

    let mut output = Vec::with_capacity(data.len() + 4096);
    output.resize(DEX_HEADER_SIZE, 0);
    let mut map_entries: Vec<(u16, u32, u32)> = vec![(MAP_HEADER, 1, 0)];

    let string_ids = reserve_table(&mut output, merged.strings.len(), 4);
    record_map(&mut map_entries, MAP_STRING_ID, merged.strings.len(), string_ids);

    let type_ids = if merged.type_descriptors.is_empty() {
        0
    } else {
        let start = output.len();
        for &descriptor in &merged.type_descriptors {
            output.extend_from_slice(&descriptor.to_le_bytes());
        }
        start
    };
    record_map(&mut map_entries, MAP_TYPE_ID, merged.type_descriptors.len(), type_ids);

    let proto_ids = reserve_table(&mut output, merged.protos.len(), 12);
    record_map(&mut map_entries, MAP_PROTO_ID, merged.protos.len(), proto_ids);

    let field_ids = emit_field_ids(data, counts, maps, &mut output)?;
    record_map(&mut map_entries, MAP_FIELD_ID, counts.field_count, field_ids);

    let method_ids = if merged.methods.is_empty() {
        0
    } else {
        let start = output.len();
        for &(class_index, name_index, proto_index) in &merged.methods {
            output.extend_from_slice(&class_index.to_le_bytes());
            output.extend_from_slice(&proto_index.to_le_bytes());
            output.extend_from_slice(&name_index.to_le_bytes());
        }
        start
    };
    record_map(&mut map_entries, MAP_METHOD_ID, merged.methods.len(), method_ids);

    let class_defs = reserve_table(&mut output, counts.class_count, 32);
    record_map(&mut map_entries, MAP_CLASS_DEF, counts.class_count, class_defs);

    let data_start = output.len();
    let (type_list_by_old, type_list_by_content) = emit_type_lists(
        &merged.existing_type_lists,
        &merged.protos,
        &mut output,
        &mut map_entries,
    )?;

    let annotation_offsets = match sections.get(&MAP_ANNOTATION) {
        Some(&(count, start)) if count > 0 => {
            let section_start = output.len();
            let offsets = rewrite_annotations(data, start, count, maps, &mut output)?;
            record_map(&mut map_entries, MAP_ANNOTATION, count, section_start);
            offsets
        }
        _ => HashMap::new(),
    };
    let annotation_set_offsets = match sections.get(&MAP_ANNOTATION_SET) {
        Some(&(count, start)) if count > 0 => {
            align_four(&mut output);
            let section_start = output.len();
            let offsets = rewrite_annotation_sets(data, start, count, &annotation_offsets, &mut output)?;
            record_map(&mut map_entries, MAP_ANNOTATION_SET, count, section_start);
            offsets
        }
        _ => HashMap::new(),
    };
    let annotation_ref_offsets = match sections.get(&MAP_ANNOTATION_SET_REF) {
        Some(&(count, start)) if count > 0 => {
            align_four(&mut output);
            let section_start = output.len();
            let offsets = rewrite_annotation_set_refs(data, start, count, &annotation_set_offsets, &mut output)?;
            record_map(&mut map_entries, MAP_ANNOTATION_SET_REF, count, section_start);
            offsets
        }
        _ => HashMap::new(),
    };
    let directory_offsets = match sections.get(&MAP_ANNOTATIONS_DIRECTORY) {
        Some(&(count, start)) if count > 0 => {
            align_four(&mut output);
            let section_start = output.len();
            let offsets = rewrite_annotations_directories(
                data,
                start,
                count,
                maps,
                &annotation_set_offsets,
                &annotation_ref_offsets,
                &mut output,
            )?;
            record_map(&mut map_entries, MAP_ANNOTATIONS_DIRECTORY, count, section_start);
            offsets
        }
        _ => HashMap::new(),
    };

    let string_data_offsets = emit_string_data(&merged.strings, &mut output, &mut map_entries)?;

    let debug_offsets = match sections.get(&MAP_DEBUG_INFO) {
        Some(&(count, start)) if count > 0 => {
            let section_start = output.len();
            let offsets = rewrite_debug_infos(data, start, count, maps, &mut output)?;
            record_map(&mut map_entries, MAP_DEBUG_INFO, count, section_start);
            offsets
        }
        _ => HashMap::new(),
    };
    let code_offsets = match sections.get(&MAP_CODE) {
        Some(&(count, start)) if count > 0 => {
            align_four(&mut output);
            let section_start = output.len();
            let offsets = rewrite_code_items(data, start, count, maps, &debug_offsets, redirects, &mut output)?;
            record_map(&mut map_entries, MAP_CODE, count, section_start);
            offsets
        }
        _ => HashMap::new(),
    };
    let class_data_offsets = match sections.get(&MAP_CLASS_DATA) {
        Some(&(count, start)) if count > 0 => {
            let section_start = output.len();
            let offsets = rewrite_class_datas(data, start, count, maps, &code_offsets, &mut output)?;
            record_map(&mut map_entries, MAP_CLASS_DATA, count, section_start);
            offsets
        }
        _ => HashMap::new(),
    };
    let encoded_array_offsets = match sections.get(&MAP_ENCODED_ARRAY) {
        Some(&(count, start)) if count > 0 => {
            let section_start = output.len();
            let offsets = rewrite_encoded_arrays(data, start, count, maps, &mut output)?;
            record_map(&mut map_entries, MAP_ENCODED_ARRAY, count, section_start);
            offsets
        }
        _ => HashMap::new(),
    };
    emit_call_sites(data, sections, &encoded_array_offsets, &mut output, &mut map_entries)?;
    emit_method_handles(data, sections, maps, &mut output, &mut map_entries)?;

    align_four(&mut output);
    let map_offset = output.len();
    record_map(&mut map_entries, MAP_LIST, 1, map_offset);
    output.extend_from_slice(&(map_entries.len() as u32).to_le_bytes());
    for &(item_type, size, offset) in &map_entries {
        output.extend_from_slice(&item_type.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&size.to_le_bytes());
        output.extend_from_slice(&offset.to_le_bytes());
    }
    let data_size = output.len() - data_start;

    let offsets = TableOffsets {
        string_ids,
        type_ids,
        proto_ids,
        field_ids,
        method_ids,
        class_defs,
        data_start,
        data_size,
        map_offset,
    };
    patch_string_ids(&mut output, offsets.string_ids, &string_data_offsets);
    patch_proto_ids(
        &mut output,
        offsets.proto_ids,
        &merged.protos,
        &type_list_by_old,
        &type_list_by_content,
    )?;
    patch_class_defs(
        data,
        counts,
        maps,
        &type_list_by_old,
        &directory_offsets,
        &class_data_offsets,
        &encoded_array_offsets,
        &mut output,
        offsets.class_defs,
    )?;
    patch_header(
        data,
        &mut output,
        &offsets,
        merged.strings.len(),
        merged.type_descriptors.len(),
        merged.protos.len(),
        counts.field_count,
        merged.methods.len(),
        counts.class_count,
    )?;
    reseal(&mut output);
    Some(output)
}

fn reserve_table(output: &mut Vec<u8>, count: usize, stride: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let start = output.len();
    output.resize(start + count * stride, 0);
    start
}

fn record_map(entries: &mut Vec<(u16, u32, u32)>, item_type: u16, count: usize, offset: usize) {
    if count > 0 {
        entries.push((item_type, count as u32, offset as u32));
    }
}

fn emit_field_ids(data: &[u8], counts: &HeaderCounts, maps: &IndexMaps, output: &mut Vec<u8>) -> Option<usize> {
    if counts.field_count == 0 {
        return Some(0);
    }
    let start = output.len();
    for index in 0..counts.field_count {
        let entry = counts.field_offset + index * 8;
        let class_index = u16::try_from(*maps.types.get(read_half(data, entry)? as usize)?).ok()?;
        let type_index = u16::try_from(*maps.types.get(read_half(data, entry + 2)? as usize)?).ok()?;
        let name_index = *maps.strings.get(read_word(data, entry + 4)? as usize)?;
        output.extend_from_slice(&class_index.to_le_bytes());
        output.extend_from_slice(&type_index.to_le_bytes());
        output.extend_from_slice(&name_index.to_le_bytes());
    }
    Some(start)
}

fn emit_type_lists(
    existing: &[(u32, Vec<u16>)],
    protos: &[ProtoEntry],
    output: &mut Vec<u8>,
    map_entries: &mut Vec<(u16, u32, u32)>,
) -> Option<(HashMap<u32, u32>, HashMap<Vec<u16>, u32>)> {
    let mut by_old = HashMap::with_capacity(existing.len());
    let mut by_content: HashMap<Vec<u16>, u32> = HashMap::with_capacity(existing.len());
    let mut extra_lists: Vec<Vec<u16>> = Vec::new();
    let existing_contents: BTreeSet<&[u16]> = existing.iter().map(|(_, list)| list.as_slice()).collect();
    let mut seen_extra = BTreeSet::new();
    for proto in protos {
        if !proto.parameters.is_empty()
            && !existing_contents.contains(proto.parameters.as_slice())
            && seen_extra.insert(proto.parameters.clone())
        {
            extra_lists.push(proto.parameters.clone());
        }
    }
    let total = existing.len() + extra_lists.len();
    if total == 0 {
        return Some((by_old, by_content));
    }
    align_four(output);
    let section_start = output.len();
    for (old_offset, types) in existing {
        align_four(output);
        let new_offset = u32::try_from(output.len()).ok()?;
        write_type_list(output, types);
        by_old.insert(*old_offset, new_offset);
        by_content.entry(types.clone()).or_insert(new_offset);
    }
    for types in extra_lists {
        align_four(output);
        let new_offset = u32::try_from(output.len()).ok()?;
        write_type_list(output, &types);
        by_content.insert(types, new_offset);
    }
    record_map(map_entries, MAP_TYPE_LIST, total, section_start);
    Some((by_old, by_content))
}

fn write_type_list(output: &mut Vec<u8>, types: &[u16]) {
    output.extend_from_slice(&(types.len() as u32).to_le_bytes());
    for &type_index in types {
        output.extend_from_slice(&type_index.to_le_bytes());
    }
}

fn emit_string_data(
    entries: &[StringEntry<'_>],
    output: &mut Vec<u8>,
    map_entries: &mut Vec<(u16, u32, u32)>,
) -> Option<Vec<u32>> {
    if entries.is_empty() {
        return Some(Vec::new());
    }
    let section_start = output.len();
    let mut offsets = Vec::with_capacity(entries.len());
    for entry in entries {
        offsets.push(u32::try_from(output.len()).ok()?);
        match entry {
            StringEntry::Existing(raw) => output.extend_from_slice(raw),
            StringEntry::Added(text) => {
                write_uleb(output, u32::try_from(text.encode_utf16().count()).ok()?);
                output.extend_from_slice(text.as_bytes());
                output.push(0);
            }
        }
    }
    record_map(map_entries, MAP_STRING_DATA, entries.len(), section_start);
    Some(offsets)
}

fn emit_call_sites(
    data: &[u8],
    sections: &HashMap<u16, (usize, usize)>,
    encoded_arrays: &HashMap<u32, u32>,
    output: &mut Vec<u8>,
    map_entries: &mut Vec<(u16, u32, u32)>,
) -> Option<()> {
    let Some(&(count, start)) = sections.get(&MAP_CALL_SITE_ID) else {
        return Some(());
    };
    if count == 0 {
        return Some(());
    }
    align_four(output);
    let section_start = output.len();
    for index in 0..count {
        let old_offset = read_word(data, start + index * 4)?;
        let new_offset = *encoded_arrays.get(&old_offset)?;
        output.extend_from_slice(&new_offset.to_le_bytes());
    }
    record_map(map_entries, MAP_CALL_SITE_ID, count, section_start);
    Some(())
}

fn emit_method_handles(
    data: &[u8],
    sections: &HashMap<u16, (usize, usize)>,
    maps: &IndexMaps,
    output: &mut Vec<u8>,
    map_entries: &mut Vec<(u16, u32, u32)>,
) -> Option<()> {
    let Some(&(count, start)) = sections.get(&MAP_METHOD_HANDLE) else {
        return Some(());
    };
    if count == 0 {
        return Some(());
    }
    align_four(output);
    let section_start = output.len();
    for index in 0..count {
        let entry = start + index * 8;
        let handle_type = read_half(data, entry)?;
        let target = read_half(data, entry + 4)?;
        let mapped_target = match handle_type {
            0..=3 => target,
            4..=8 => u16::try_from(*maps.methods.get(target as usize)?).ok()?,
            _ => return None,
        };
        output.extend_from_slice(&handle_type.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
        output.extend_from_slice(&mapped_target.to_le_bytes());
        output.extend_from_slice(&0u16.to_le_bytes());
    }
    record_map(map_entries, MAP_METHOD_HANDLE, count, section_start);
    Some(())
}

fn patch_string_ids(output: &mut [u8], table_offset: usize, data_offsets: &[u32]) {
    for (index, &offset) in data_offsets.iter().enumerate() {
        write_word(output, table_offset + index * 4, offset);
    }
}

fn patch_proto_ids(
    output: &mut [u8],
    table_offset: usize,
    protos: &[ProtoEntry],
    by_old: &HashMap<u32, u32>,
    by_content: &HashMap<Vec<u16>, u32>,
) -> Option<()> {
    for (index, proto) in protos.iter().enumerate() {
        let entry = table_offset + index * 12;
        let parameters_offset = if proto.parameters.is_empty() {
            0
        } else if let Some(old_offset) = proto.old_parameters_offset {
            *by_old.get(&old_offset)?
        } else {
            *by_content.get(&proto.parameters)?
        };
        write_word(output, entry, proto.shorty_index);
        write_word(output, entry + 4, proto.return_type_index);
        write_word(output, entry + 8, parameters_offset);
    }
    Some(())
}

#[allow(clippy::too_many_arguments)]
fn patch_class_defs(
    data: &[u8],
    counts: &HeaderCounts,
    maps: &IndexMaps,
    type_lists: &HashMap<u32, u32>,
    directories: &HashMap<u32, u32>,
    class_datas: &HashMap<u32, u32>,
    encoded_arrays: &HashMap<u32, u32>,
    output: &mut [u8],
    table_offset: usize,
) -> Option<()> {
    for index in 0..counts.class_count {
        let source = counts.class_offset + index * 32;
        let target = table_offset + index * 32;
        let class_index = *maps.types.get(read_word(data, source)? as usize)?;
        let access_flags = read_word(data, source + 4)?;
        let old_super = read_word(data, source + 8)?;
        let superclass_index = if old_super == NO_INDEX {
            NO_INDEX
        } else {
            *maps.types.get(old_super as usize)?
        };
        let old_interfaces = read_word(data, source + 12)?;
        let interfaces_offset = if old_interfaces == 0 {
            0
        } else {
            *type_lists.get(&old_interfaces)?
        };
        let old_source_file = read_word(data, source + 16)?;
        let source_file_index = if old_source_file == NO_INDEX {
            NO_INDEX
        } else {
            *maps.strings.get(old_source_file as usize)?
        };
        let old_annotations = read_word(data, source + 20)?;
        let annotations_offset = if old_annotations == 0 {
            0
        } else {
            *directories.get(&old_annotations)?
        };
        let old_class_data = read_word(data, source + 24)?;
        let class_data_offset = if old_class_data == 0 {
            0
        } else {
            *class_datas.get(&old_class_data)?
        };
        let old_static_values = read_word(data, source + 28)?;
        let static_values_offset = if old_static_values == 0 {
            0
        } else {
            *encoded_arrays.get(&old_static_values)?
        };
        write_word(output, target, class_index);
        write_word(output, target + 4, access_flags);
        write_word(output, target + 8, superclass_index);
        write_word(output, target + 12, interfaces_offset);
        write_word(output, target + 16, source_file_index);
        write_word(output, target + 20, annotations_offset);
        write_word(output, target + 24, class_data_offset);
        write_word(output, target + 28, static_values_offset);
    }
    Some(())
}

#[allow(clippy::too_many_arguments)]
fn patch_header(
    original: &[u8],
    output: &mut [u8],
    offsets: &TableOffsets,
    string_count: usize,
    type_count: usize,
    proto_count: usize,
    field_count: usize,
    method_count: usize,
    class_count: usize,
) -> Option<()> {
    output[..8].copy_from_slice(&original[..8]);
    write_word(output, 0x20, u32::try_from(output.len()).ok()?);
    write_word(output, 0x24, DEX_HEADER_SIZE as u32);
    write_word(output, 0x28, DEX_ENDIAN_CONSTANT);
    write_word(output, 0x2C, 0);
    write_word(output, 0x30, 0);
    write_word(output, 0x34, u32::try_from(offsets.map_offset).ok()?);
    write_word(output, 0x38, string_count as u32);
    write_word(output, 0x3C, offsets.string_ids as u32);
    write_word(output, 0x40, type_count as u32);
    write_word(output, 0x44, offsets.type_ids as u32);
    write_word(output, 0x48, proto_count as u32);
    write_word(output, 0x4C, offsets.proto_ids as u32);
    write_word(output, 0x50, field_count as u32);
    write_word(output, 0x54, offsets.field_ids as u32);
    write_word(output, 0x58, method_count as u32);
    write_word(output, 0x5C, offsets.method_ids as u32);
    write_word(output, 0x60, class_count as u32);
    write_word(output, 0x64, offsets.class_defs as u32);
    write_word(output, 0x68, u32::try_from(offsets.data_size).ok()?);
    write_word(output, 0x6C, u32::try_from(offsets.data_start).ok()?);
    Some(())
}
