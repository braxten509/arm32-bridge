//! Writing a recorded PDF context out as a `%PDF-1.4` document.
//!
//! Used by `super::context` when a context closes. Uses `super::context`'s record of what was drawn.
//!
//! Main parts, in order: text in a document, numbering the objects, the pages and their links, and the whole file.

use super::context::{PdfContextState, PdfLink, RecordedPage, Target};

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
