//! Writing a recorded PDF context out as a `%PDF-1.4` document.
//!
//! Used by `super::context` when a context closes. Uses `super::context`'s record of what was drawn.
//!
//! Main parts, in order: text in a document, numbering the objects, the pages and their links, and the whole file.

use std::collections::{HashMap, HashSet};

use super::context::{PdfContextState, PdfLink, RecordedPage, Target};
use super::parser::{
    dict_lookup, parse_indirect_objects, parse_trailer_dictionary, resolve_value, PdfObjectKey, PdfValue,
};

/// The first object number after the catalog and the list of pages.
const FIRST_PAGE_OBJECT_NUMBER: usize = 3;

fn escape_pdf_string(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for character in input.chars() {
        match character {
            '\\' | '(' | ')' => {
                escaped.push('\\');
                escaped.push(character);
            }
            other => escaped.push(other),
        }
    }
    escaped
}

/// One link's annotation; nothing for a destination that no page has.
fn annotation(link: &PdfLink, pages: &[RecordedPage], layout: &[(usize, usize, Option<usize>)]) -> Option<String> {
    let left = link.rect.origin.x;
    let bottom = link.rect.origin.y;
    let right = left + link.rect.size.width;
    let top = bottom + link.rect.size.height;
    let start = format!("<< /Type /Annot /Subtype /Link /Rect [ {left} {bottom} {right} {top} ] /Border [ 0 0 0 ]");
    Some(match &link.target {
        Target::Address(address) => {
            let address = escape_pdf_string(address);
            format!("{start} /A << /S /URI /URI ({address}) >> >> ")
        }
        Target::Destination(wanted) => {
            let (number, point) = pages.iter().zip(layout).find_map(|(page, &(number, _, _))| {
                let found = page.destinations.iter().find(|(name, _)| name == wanted);
                found.map(|&(_, point)| (number, point))
            })?;
            format!("{start} /Dest [ {number} 0 R /XYZ {} {} 0 ] >> ", point.x, point.y)
        }
    })
}

pub(super) fn build_pdf_bytes(state: &PdfContextState) -> Vec<u8> {
    let mut output = Vec::new();
    let mut offsets: Vec<usize> = Vec::new();
    output.extend_from_slice(b"%PDF-1.4\n");

    let page_count = state.pages.len();
    let mut next_object_id = FIRST_PAGE_OBJECT_NUMBER;
    let mut page_layout = Vec::with_capacity(page_count);
    for page in &state.pages {
        let page_id = next_object_id;
        let content_id = next_object_id + 1;
        next_object_id += 2;
        let image_id = if page.raster.is_some() {
            let id = next_object_id;
            next_object_id += 1;
            Some(id)
        } else {
            None
        };
        page_layout.push((page_id, content_id, image_id));
    }
    let has_info = state.title.is_some()
        || state.author.is_some()
        || state.subject.is_some()
        || state.keywords.is_some()
        || state.creator.is_some();
    let info_id = has_info.then_some(next_object_id);

    // Object 1: Catalog
    offsets.push(output.len());
    output.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    // Object 2: Pages
    offsets.push(output.len());
    let kids = page_layout
        .iter()
        .map(|(page_id, _, _)| format!("{page_id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    output.extend_from_slice(
        format!("2 0 obj\n<< /Type /Pages /Kids [ {kids} ] /Count {page_count} >>\nendobj\n").as_bytes(),
    );

    // Page objects, content streams, and optional raster XObjects.
    for (page, &(page_id, content_id, image_id)) in state.pages.iter().zip(&page_layout) {
        offsets.push(output.len());
        let x0 = page.media_box.origin.x;
        let y0 = page.media_box.origin.y;
        let x1 = x0 + page.media_box.size.width;
        let y1 = y0 + page.media_box.size.height;
        let mut body = format!(
            "{page_id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [ {x0} {y0} {x1} {y1} ] /Contents {content_id} 0 R"
        );
        for (name, extra_box) in [
            ("CropBox", page.crop_box),
            ("BleedBox", page.bleed_box),
            ("TrimBox", page.trim_box),
            ("ArtBox", page.art_box),
        ] {
            if let Some(area) = extra_box {
                let left = area.origin.x;
                let bottom = area.origin.y;
                let right = left + area.size.width;
                let top = bottom + area.size.height;
                body.push_str(&format!(" /{name} [ {left} {bottom} {right} {top} ]"));
            }
        }
        if let Some(xobject_id) = image_id {
            body.push_str(&format!(" /Resources << /XObject << /Im1 {xobject_id} 0 R >> >>"));
        }
        if !page.links.is_empty() {
            body.push_str(" /Annots [ ");
            for link in &page.links {
                body.extend(annotation(link, &state.pages, &page_layout));
            }
            body.push(']');
        }
        body.push_str(" >>\nendobj\n");
        output.extend_from_slice(body.as_bytes());

        // Content stream object
        offsets.push(output.len());
        let content_bytes = if image_id.is_some() {
            format!(
                "q {} 0 0 {} {} {} cm /Im1 Do Q\n",
                page.media_box.size.width, page.media_box.size.height, x0, y0
            )
            .into_bytes()
        } else {
            Vec::new()
        };
        output.extend_from_slice(
            format!("{content_id} 0 obj\n<< /Length {} >>\nstream\n", content_bytes.len()).as_bytes(),
        );
        output.extend_from_slice(&content_bytes);
        output.extend_from_slice(b"\nendstream\nendobj\n");

        // Optional image XObject stream
        if let (Some(xobject_id), Some(raster)) = (image_id, &page.raster) {
            offsets.push(output.len());
            output.extend_from_slice(
                format!(
                    "{xobject_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} \
                     /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
                    raster.width,
                    raster.height,
                    raster.compressed_rgb.len()
                )
                .as_bytes(),
            );
            output.extend_from_slice(&raster.compressed_rgb);
            output.extend_from_slice(b"\nendstream\nendobj\n");
        }
    }

    if let Some(id) = info_id {
        offsets.push(output.len());
        let mut dictionary = format!("{id} 0 obj\n<<");
        for (key, value) in [
            ("Title", &state.title),
            ("Author", &state.author),
            ("Subject", &state.subject),
            ("Keywords", &state.keywords),
            ("Creator", &state.creator),
        ] {
            if let Some(text) = value {
                dictionary.push_str(&format!(" /{key} ({})", escape_pdf_string(text)));
            }
        }
        dictionary.push_str(" >>\nendobj\n");
        output.extend_from_slice(dictionary.as_bytes());
    }

    let xref_offset = output.len();
    let total_objects = offsets.len() + 1;
    output.extend_from_slice(format!("xref\n0 {total_objects}\n0000000000 65535 f \n").as_bytes());
    for offset in &offsets {
        output.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    let mut trailer = format!("trailer\n<< /Size {total_objects} /Root 1 0 R");
    if let Some(id) = info_id {
        trailer.push_str(&format!(" /Info {id} 0 R"));
    }
    trailer.push_str(&format!(" >>\nstartxref\n{xref_offset}\n%%EOF\n"));
    output.extend_from_slice(trailer.as_bytes());
    output
}

// ----- Merging existing PDF documents -----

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

fn write_pdf_name(name: &str, out: &mut Vec<u8>) {
    out.push(b'/');
    for byte in name.as_bytes() {
        let needs_escape = *byte < 0x21 || *byte > 0x7E || b"()<>[]{}/%#".contains(byte);
        if needs_escape {
            out.extend_from_slice(format!("#{byte:02X}").as_bytes());
        } else {
            out.push(*byte);
        }
    }
}

fn write_pdf_value(value: &PdfValue, out: &mut Vec<u8>) {
    match value {
        PdfValue::Null => out.extend_from_slice(b"null"),
        PdfValue::Boolean(flag) => out.extend_from_slice(if *flag { b"true" } else { b"false" }),
        PdfValue::Integer(number) => out.extend_from_slice(number.to_string().as_bytes()),
        PdfValue::Real(number) => out.extend_from_slice(format!("{number}").as_bytes()),
        PdfValue::Name(name) => write_pdf_name(name, out),
        PdfValue::String(bytes) => {
            out.push(b'<');
            for byte in bytes {
                out.extend_from_slice(format!("{byte:02X}").as_bytes());
            }
            out.push(b'>');
        }
        PdfValue::Array(items) => {
            out.extend_from_slice(b"[ ");
            for item in items {
                write_pdf_value(item, out);
                out.push(b' ');
            }
            out.push(b']');
        }
        PdfValue::Dictionary(entries) => {
            out.extend_from_slice(b"<< ");
            for (key, item) in entries {
                write_pdf_name(key, out);
                out.push(b' ');
                write_pdf_value(item, out);
                out.push(b' ');
            }
            out.extend_from_slice(b">>");
        }
        PdfValue::Stream { dictionary, bytes } => {
            let mut updated: Vec<(String, PdfValue)> =
                dictionary.iter().filter(|(key, _)| key != "Length").cloned().collect();
            updated.push(("Length".to_string(), PdfValue::Integer(bytes.len() as i64)));
            write_pdf_value(&PdfValue::Dictionary(updated), out);
            out.extend_from_slice(b"\nstream\n");
            out.extend_from_slice(bytes);
            out.extend_from_slice(b"\nendstream");
        }
        PdfValue::Reference(number, generation) => {
            out.extend_from_slice(format!("{number} {generation} R").as_bytes());
        }
    }
}

/// Losslessly merges multiple PDF documents by renumbering indirect objects and combining their `/Pages` trees.
pub(super) fn merge_pdf_bytes(sources: &[&[u8]]) -> Option<(Vec<u8>, usize)> {
    let mut next_id = FIRST_PAGE_OBJECT_NUMBER;
    let mut combined_kids: Vec<usize> = Vec::new();
    let mut copied_objects: Vec<(usize, PdfValue)> = Vec::new();

    for bytes in sources {
        let objects = parse_indirect_objects(bytes);
        let trailer = parse_trailer_dictionary(bytes)?;
        if dict_lookup(&trailer, "Encrypt").is_some() {
            return None;
        }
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
                    for (extra_key, extra_val) in inherited {
                        if dict_lookup(entries, extra_key).is_none() {
                            entries.push((extra_key.clone(), remap_pdf_value(extra_val, &id_map)));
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
    output.extend_from_slice(b"%PDF-1.4\n");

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
