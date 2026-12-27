//! Losslessly merging existing PDF documents by renumbering indirect objects and combining `/Pages` trees.
//!
//! Used by `super::pages::merge_pdf_documents` for UIKit printing. Uses `super::{loading, parser}`.
//!
//! Main parts, in order: walking inherited page trees, remapping object references, writing PDF
//! values, and `merge_pdf_bytes`.

use std::collections::{HashMap, HashSet};

use super::loading::{load, Loaded};
use super::parser::{dict_lookup, resolve_value, PdfObjectKey, PdfValue};

/// The first object number after the catalog and the list of pages.
const FIRST_PAGE_OBJECT_NUMBER: usize = 3;

const INHERITED_PAGE_KEYS: [&str; 7] = [
    "MediaBox",
    "CropBox",
    "BleedBox",
    "TrimBox",
    "ArtBox",
    "Rotate",
    "Resources",
];

fn collect_leaf_pages(
    key: PdfObjectKey,
    objects: &HashMap<PdfObjectKey, PdfValue>,
    inherited: &[(String, PdfValue)],
    visited: &mut HashSet<PdfObjectKey>,
    leaves: &mut Vec<(PdfObjectKey, Vec<(String, PdfValue)>)>,
) {
    if !visited.insert(key) {
        return;
    }
    let Some(PdfValue::Dictionary(entries)) = objects.get(&key) else {
        return;
    };
    let mut merged = inherited.to_vec();
    for name in INHERITED_PAGE_KEYS {
        if let Some(value) = dict_lookup(entries, name) {
            if let Some(slot) = merged.iter_mut().find(|(existing, _)| existing == name) {
                slot.1 = value.clone();
            } else {
                merged.push((name.to_string(), value.clone()));
            }
        }
    }
    let is_pages_node = matches!(dict_lookup(entries, "Type"), Some(PdfValue::Name(kind)) if kind == "Pages");
    if is_pages_node {
        if let Some(kids_raw) = dict_lookup(entries, "Kids") {
            if let PdfValue::Array(kids) = resolve_value(kids_raw, objects, 8) {
                for kid in kids {
                    if let PdfValue::Reference(number, generation) = kid {
                        collect_leaf_pages((number, generation), objects, &merged, visited, leaves);
                    }
                }
            }
        }
    } else {
        leaves.push((key, merged));
    }
}

fn remap_pdf_value(value: &PdfValue, id_map: &HashMap<PdfObjectKey, usize>) -> PdfValue {
    match value {
        PdfValue::Reference(number, generation) => match id_map.get(&(*number, *generation)) {
            Some(&mapped) => PdfValue::Reference(mapped as u32, 0),
            None => PdfValue::Null,
        },
        PdfValue::Array(items) => PdfValue::Array(items.iter().map(|item| remap_pdf_value(item, id_map)).collect()),
        PdfValue::Dictionary(entries) => PdfValue::Dictionary(
            entries
                .iter()
                .map(|(key, item)| (key.clone(), remap_pdf_value(item, id_map)))
                .collect(),
        ),
        PdfValue::Stream { dictionary, bytes } => PdfValue::Stream {
            dictionary: dictionary
                .iter()
                .map(|(key, item)| (key.clone(), remap_pdf_value(item, id_map)))
                .collect(),
            bytes: bytes.clone(),
        },
        other => other.clone(),
    }
}

fn write_pdf_name(name: &str, output: &mut Vec<u8>) {
    output.push(b'/');
    for byte in name.as_bytes() {
        let needs_escape = *byte < 0x21 || *byte > 0x7E || b"()<>[]{}/%#".contains(byte);
        if needs_escape {
            output.extend_from_slice(format!("#{byte:02X}").as_bytes());
        } else {
            output.push(*byte);
        }
    }
}

fn write_pdf_value(value: &PdfValue, output: &mut Vec<u8>) {
    match value {
        PdfValue::Null => output.extend_from_slice(b"null"),
        PdfValue::Boolean(flag) => output.extend_from_slice(if *flag { b"true" } else { b"false" }),
        PdfValue::Integer(number) => output.extend_from_slice(number.to_string().as_bytes()),
        PdfValue::Real(number) => output.extend_from_slice(format!("{number}").as_bytes()),
        PdfValue::Name(name) => write_pdf_name(name, output),
        PdfValue::String(bytes) => {
            output.push(b'<');
            for byte in bytes {
                output.extend_from_slice(format!("{byte:02X}").as_bytes());
            }
            output.push(b'>');
        }
        PdfValue::Array(items) => {
            output.extend_from_slice(b"[ ");
            for item in items {
                write_pdf_value(item, output);
                output.push(b' ');
            }
            output.push(b']');
        }
        PdfValue::Dictionary(entries) => {
            output.extend_from_slice(b"<< ");
            for (key, item) in entries {
                write_pdf_name(key, output);
                output.push(b' ');
                write_pdf_value(item, output);
                output.push(b' ');
            }
            output.extend_from_slice(b">>");
        }
        PdfValue::Stream { dictionary, bytes } => {
            let mut updated: Vec<(String, PdfValue)> =
                dictionary.iter().filter(|(key, _)| key != "Length").cloned().collect();
            updated.push(("Length".to_string(), PdfValue::Integer(bytes.len() as i64)));
            write_pdf_value(&PdfValue::Dictionary(updated), output);
            output.extend_from_slice(b"\nstream\n");
            output.extend_from_slice(bytes);
            output.extend_from_slice(b"\nendstream");
        }
        PdfValue::Reference(number, generation) => {
            output.extend_from_slice(format!("{number} {generation} R").as_bytes());
        }
    }
}

/// Whether an object only says where others are; `load` has unpacked those, and the merged file has a table.
fn is_bookkeeping(value: &PdfValue) -> bool {
    let PdfValue::Stream { dictionary, .. } = value else {
        return false;
    };
    matches!(dict_lookup(dictionary, "Type"), Some(PdfValue::Name(kind)) if kind == "XRef" || kind == "ObjStm")
}

/// Losslessly merges multiple PDF documents by renumbering indirect objects and combining their `/Pages` trees.
pub(super) fn merge_pdf_bytes(sources: &[&[u8]]) -> Option<(Vec<u8>, usize)> {
    let mut next_id = FIRST_PAGE_OBJECT_NUMBER;
    let mut combined_kids: Vec<usize> = Vec::new();
    let mut copied_objects: Vec<(usize, PdfValue)> = Vec::new();

    for bytes in sources {
        let Loaded {
            mut objects,
            trailer,
            encrypted,
            ..
        } = load(bytes, b"");
        if encrypted {
            return None;
        }
        objects.retain(|_, value| !is_bookkeeping(value));
        let root_dict = match resolve_value(dict_lookup(&trailer, "Root")?, &objects, 8) {
            PdfValue::Dictionary(entries) => entries,
            _ => return None,
        };
        let pages_key = match dict_lookup(&root_dict, "Pages")? {
            PdfValue::Reference(number, generation) => (*number, *generation),
            _ => return None,
        };
        let mut leaves = Vec::new();
        let mut visited = HashSet::new();
        collect_leaf_pages(pages_key, &objects, &[], &mut visited, &mut leaves);
        if leaves.is_empty() {
            return None;
        }
        let mut keys: Vec<PdfObjectKey> = objects.keys().copied().collect();
        keys.sort_unstable();
        let mut id_map = HashMap::with_capacity(keys.len());
        for key in &keys {
            id_map.insert(*key, next_id);
            next_id += 1;
        }
        let leaf_map: HashMap<PdfObjectKey, Vec<(String, PdfValue)>> = leaves.iter().cloned().collect();
        for (leaf_key, _) in &leaves {
            combined_kids.push(*id_map.get(leaf_key)?);
        }
        for key in keys {
            let mapped_id = id_map[&key];
            let mut value = remap_pdf_value(&objects[&key], &id_map);
            if let Some(inherited) = leaf_map.get(&key) {
                if let PdfValue::Dictionary(ref mut entries) = value {
                    entries.retain(|(entry_key, _)| entry_key != "Parent");
                    entries.push(("Parent".to_string(), PdfValue::Reference(2, 0)));
                    for (extra_key, extra_value) in inherited {
                        if dict_lookup(entries, extra_key).is_none() {
                            entries.push((extra_key.clone(), remap_pdf_value(extra_value, &id_map)));
                        }
                    }
                }
            }
            copied_objects.push((mapped_id, value));
        }
    }

    if combined_kids.is_empty() {
        return None;
    }
    let mut output = Vec::new();
    let mut offsets: Vec<usize> = Vec::with_capacity(copied_objects.len() + 2);
    output.extend_from_slice(b"%PDF-1.7\n");

    offsets.push(output.len());
    output.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    offsets.push(output.len());
    let kids = combined_kids
        .iter()
        .map(|id| format!("{id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let page_count = combined_kids.len();
    output.extend_from_slice(
        format!("2 0 obj\n<< /Type /Pages /Kids [ {kids} ] /Count {page_count} >>\nendobj\n").as_bytes(),
    );

    for (object_id, value) in &copied_objects {
        offsets.push(output.len());
        output.extend_from_slice(format!("{object_id} 0 obj\n").as_bytes());
        write_pdf_value(value, &mut output);
        output.extend_from_slice(b"\nendobj\n");
    }

    let xref_offset = output.len();
    let total_objects = offsets.len() + 1;
    output.extend_from_slice(format!("xref\n0 {total_objects}\n0000000000 65535 f \n").as_bytes());
    for offset in &offsets {
        output.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    output.extend_from_slice(
        format!("trailer\n<< /Size {total_objects} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes(),
    );
    Some((output, page_count))
}
