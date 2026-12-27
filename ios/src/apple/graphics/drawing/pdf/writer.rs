//! Writing PDF files: drawn layers, links, outline, structure tags, metadata, and encryption.
//!
//! Used by `context`, which records what a `CGPDFContext` is told. Uses `encryption` to protect the
//! file and `miniz_oxide` to pack the layers.
//!
//! Main parts, in order: what is recorded (`Document` and its parts), `Raster`, the numbered
//! objects, then writing the pages, the structure tree and the outline.

use std::collections::BTreeSet;

use super::encryption::{protect, FileKey};
use crate::apple::core_data::crypto::md5;
use crate::apple::graphics::geometry::{Point, Rect};

const PACKING_LEVEL: u8 = 6;

/// What a layer painted: colors and how much they cover, both packed.
pub(super) struct Raster {
    width: usize,
    height: usize,
    color: Vec<u8>,
    coverage: Vec<u8>,
}

impl Raster {
    /// The layer in rows of premultiplied RGBA, top first; `None` when nothing is painted.
    pub(super) fn new(pixels: &[u8], width: usize, height: usize, stride: usize) -> Option<Self> {
        if pixels.iter().all(|&byte| byte == 0) {
            return None;
        }
        let mut color = Vec::with_capacity(width * height * 3);
        let mut coverage = Vec::with_capacity(width * height);
        for row in pixels.chunks(stride).take(height) {
            for pixel in row[..width * 4].chunks_exact(4) {
                let alpha = u16::from(pixel[3]);
                for &channel in &pixel[..3] {
                    let straight = (u16::from(channel) * 255).checked_div(alpha).unwrap_or(0);
                    color.push(straight.min(255) as u8);
                }
                coverage.push(pixel[3]);
            }
        }
        let pack = |bytes: &[u8]| miniz_oxide::deflate::compress_to_vec_zlib(bytes, PACKING_LEVEL);
        Some(Self {
            width,
            height,
            color: pack(&color),
            coverage: pack(&coverage),
        })
    }
}

pub(super) enum Target {
    Url(String),
    /// A destination named with `CGPDFContextAddDestinationAtPoint`.
    Named(String),
}

pub(super) enum PageContent {
    Raster(Raster),
    Vector(String),
}

#[derive(Default)]
pub(super) struct Page {
    pub(super) media_box: Rect,
    /// The other boxes, by their keys.
    pub(super) boxes: Vec<(&'static str, Rect)>,
    pub(super) links: Vec<(Rect, Target)>,
    pub(super) destinations: Vec<(String, Point)>,
    /// What was drawn, in order, each under a structure element or none.
    pub(super) contents: Vec<(Option<usize>, PageContent)>,
    /// For each of `contents`, the name of the marked content it belongs to, when no element holds it.
    pub(super) content_tags: Vec<Option<String>>,
    /// For each of `contents`, the number of the marked item it was drawn in.
    pub(super) marked_items: Vec<Option<usize>>,
    /// The structure element that owns each of `links`, if one does.
    pub(super) link_elements: Vec<Option<usize>>,
    pub(super) uses_font: bool,
    /// Fill and stroke opacities, in thousandths, that the drawing names as `Gs<fill>_<stroke>`.
    pub(super) alphas: BTreeSet<(u16, u16)>,
}

impl Page {
    /// Notes the marked content, as its number and name, that the newest of `contents` was drawn in.
    pub(super) fn note_marked(&mut self, marked: Option<(usize, String)>) {
        self.marked_items.push(marked.as_ref().map(|(item, _)| *item));
        self.content_tags.push(marked.map(|(_, name)| name));
    }
}

/// A structure element of a tagged file.
pub(super) struct Element {
    pub(super) kind: String,
    pub(super) parent: Option<usize>,
    /// `T`, `Alt`, `ActualText`, `Lang`, and `E`.
    pub(super) texts: Vec<(&'static str, String)>,
}

/// One line of the outline, and the lines under it.
pub(super) struct Bookmark {
    pub(super) title: String,
    /// The page it leads to, counted from 1.
    pub(super) page: Option<usize>,
    pub(super) url: Option<String>,
    /// The part of the page to show.
    pub(super) area: Option<Rect>,
    pub(super) children: Vec<Bookmark>,
}

pub(super) struct Protection {
    pub(super) owner: Vec<u8>,
    pub(super) user: Vec<u8>,
    /// The `P` flags.
    pub(super) permissions: i32,
}

#[derive(Default)]
pub(super) struct Document {
    /// The entries of the information dictionary.
    pub(super) information: Vec<(&'static str, String)>,
    pub(super) metadata: Vec<u8>,
    pub(super) pages: Vec<Page>,
    pub(super) elements: Vec<Element>,
    /// Optional IDTree entries mapping unique string identifiers to structure element indices.
    pub(super) id_entries: Vec<(String, usize)>,
    /// The outline's root, whose own title is not shown.
    pub(super) outline: Option<Bookmark>,
    pub(super) protection: Option<Protection>,
}

/// The objects of the file being written, by number from 1.
#[derive(Default)]
struct Objects {
    bodies: Vec<Vec<u8>>,
    key: Option<FileKey>,
}

impl Objects {
    fn reserve(&mut self) -> usize {
        self.bodies.push(Vec::new());
        self.bodies.len()
    }

    fn set(&mut self, number: usize, body: impl Into<Vec<u8>>) {
        self.bodies[number - 1] = body.into();
    }

    fn add(&mut self, body: impl Into<Vec<u8>>) -> usize {
        let number = self.reserve();
        self.set(number, body);
        number
    }

    fn sealed(&self, object: usize, bytes: &[u8]) -> Vec<u8> {
        match &self.key {
            Some(key) => key.seal((object as u32, 0), bytes),
            None => bytes.to_vec(),
        }
    }

    fn stream(&mut self, number: usize, entries: &str, bytes: &[u8]) {
        let bytes = self.sealed(number, bytes);
        let mut body = format!("<< {entries} /Length {} >>\nstream\n", bytes.len()).into_bytes();
        body.extend(bytes);
        body.extend(b"\nendstream");
        self.set(number, body);
    }

    /// A string as it stands inside object `object`: ASCII as it is, other text in UTF-16.
    fn text(&self, object: usize, text: &str) -> String {
        let bytes = match text.is_ascii() {
            true => text.as_bytes().to_vec(),
            false => [0xFE, 0xFF]
                .into_iter()
                .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
                .collect(),
        };
        let digits: String = self
            .sealed(object, &bytes)
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect();
        format!("<{digits}>")
    }
}

/// A name, with the bytes a name cannot hold written as numbers.
fn name(text: &str) -> String {
    let escaped = text.bytes().map(|byte| match byte {
        b'!'..=b'~' if !b"#()<>[]{}/%".contains(&byte) => char::from(byte).to_string(),
        _ => format!("#{byte:02X}"),
    });
    format!("/{}", escaped.collect::<String>())
}

fn corners(area: Rect) -> String {
    let (x, y) = (area.origin.x, area.origin.y);
    format!("[ {x} {y} {} {} ]", x + area.size.width, y + area.size.height)
}

/// One named graphics state of a page resources dictionary: the fill and stroke opacities.
fn graphics_state(fill: u16, stroke: u16) -> String {
    let (fill_share, stroke_share) = (f64::from(fill) / 1000.0, f64::from(stroke) / 1000.0);
    format!("/Gs{fill}_{stroke} << /Type /ExtGState /ca {fill_share:.3} /CA {stroke_share:.3} >> ")
}

fn references(numbers: &[usize]) -> String {
    numbers.iter().map(|number| format!("{number} 0 R ")).collect()
}

/// The file's bytes.
pub(super) fn write(document: &Document) -> Vec<u8> {
    let mut objects = Objects::default();
    let catalog = objects.reserve();
    let tree = objects.reserve();
    let pages: Vec<usize> = document.pages.iter().map(|_| objects.reserve()).collect();
    let elements: Vec<usize> = document.elements.iter().map(|_| objects.reserve()).collect();

    let identifier = {
        let mut seed = format!("{}", document.pages.len()).into_bytes();
        for page in &document.pages {
            for (_, item) in &page.contents {
                match item {
                    PageContent::Raster(raster) => seed.extend(md5(&raster.color)),
                    PageContent::Vector(ops) => seed.extend(md5(ops.as_bytes())),
                }
            }
        }
        for (_, value) in &document.information {
            seed.extend(value.bytes());
        }
        md5(&seed)
    };
    let mut guard = None;
    if let Some(protection) = &document.protection {
        let (entries, key) = protect(&protection.owner, &protection.user, protection.permissions, &identifier);
        // The protecting dictionary is the one thing left in the clear.
        guard = Some(objects.add(entries));
        objects.key = Some(key);
    }
    let font_object = document
        .pages
        .iter()
        .any(|page| page.uses_font)
        .then(|| objects.add("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"));

    // For each page, the elements its marked content numbers stand for.
    let mut marked: Vec<Vec<usize>> = vec![Vec::new(); document.pages.len()];
    let mut annotation_parents: Vec<(usize, usize)> = Vec::new();
    let mut next_struct_parent = document.pages.len();
    // For each element, what it holds.
    let mut kids: Vec<String> = vec![String::new(); document.elements.len()];
    let mut roots = Vec::new();
    for (place, element) in document.elements.iter().enumerate() {
        match element.parent {
            Some(parent) => kids[parent] += &format!("{} 0 R ", elements[place]),
            None => roots.push(elements[place]),
        }
    }

    for (place, page) in document.pages.iter().enumerate() {
        let number = pages[place];
        let content = objects.reserve();
        let mut drawing = String::new();
        let mut pictures = String::new();
        let mut image_index = 0usize;
        let area = page.media_box;
        for (index, (element, item)) in page.contents.iter().enumerate() {
            let shown = match item {
                PageContent::Raster(raster) => {
                    let mask = objects.reserve();
                    let picture = objects.reserve();
                    let size = format!(
                        "/Type /XObject /Subtype /Image /Width {} /Height {}",
                        raster.width, raster.height
                    );
                    let gray = format!("{size} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode");
                    objects.stream(mask, &gray, &raster.coverage);
                    let color = format!("{size} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode");
                    objects.stream(picture, &format!("{color} /SMask {mask} 0 R"), &raster.color);
                    pictures += &format!("/Im{image_index} {picture} 0 R ");
                    let draw = format!(
                        "q {} 0 0 {} {} {} cm /Im{image_index} Do Q",
                        area.size.width, area.size.height, area.origin.x, area.origin.y
                    );
                    image_index += 1;
                    draw
                }
                PageContent::Vector(ops) => ops.clone(),
            };
            match element.filter(|&element| element < elements.len()) {
                Some(element) => {
                    let mark = marked[place].len();
                    marked[place].push(elements[element]);
                    kids[element] += &format!("<< /Type /MCR /Pg {number} 0 R /MCID {mark} >> ");
                    let kind = name(&document.elements[element].kind);
                    drawing += &format!("{kind} << /MCID {mark} >> BDC {shown} EMC\n");
                }
                None => {
                    if let Some(Some(tag)) = page.content_tags.get(index) {
                        let kind = name(tag);
                        drawing += &format!("{kind} BMC {shown} EMC\n");
                    } else {
                        drawing += &format!("{shown}\n");
                    }
                }
            }
        }
        objects.stream(content, "", drawing.as_bytes());

        let mut body = format!("<< /Type /Page /Parent {tree} 0 R /MediaBox {}", corners(area));
        for (key, area) in &page.boxes {
            body += &format!(" /{key} {}", corners(*area));
        }
        let mut resources = String::new();
        if let Some(font) = font_object.filter(|_| page.uses_font) {
            resources += &format!("/Font << /F1 {font} 0 R >> ");
        }
        if !page.alphas.is_empty() {
            let states: String = page
                .alphas
                .iter()
                .map(|&(fill, stroke)| graphics_state(fill, stroke))
                .collect();
            resources += &format!("/ExtGState << {states}>> ");
        }
        if !pictures.is_empty() {
            resources += &format!("/XObject << {pictures}>> ");
        }
        body += &format!(" /Contents {content} 0 R /Resources << {resources}>>");
        if !page.links.is_empty() {
            let notes: Vec<usize> = page
                .links
                .iter()
                .enumerate()
                .map(|(link_index, (area, target))| {
                    let note = objects.reserve();
                    let target = match target {
                        Target::Url(url) => format!("/A << /S /URI /URI {} >>", objects.text(note, url)),
                        Target::Named(destination) => format!("/Dest {}", name(destination)),
                    };
                    let area = corners(*area);
                    let mut dict = format!("<< /Type /Annot /Subtype /Link /Border [ 0 0 0 ] /Rect {area} {target}");
                    if let Some(Some(elem_index)) = page.link_elements.get(link_index) {
                        if *elem_index < elements.len() {
                            let struct_parent = next_struct_parent;
                            next_struct_parent += 1;
                            annotation_parents.push((struct_parent, elements[*elem_index]));
                            dict += &format!(" /StructParent {struct_parent}");
                            kids[*elem_index] += &format!("<< /Type /OBJR /Pg {number} 0 R /Obj {note} 0 R >> ");
                        }
                    }
                    objects.set(note, dict + " >>");
                    note
                })
                .collect();
            body += &format!(" /Annots [ {}]", references(&notes));
        }
        if !document.elements.is_empty() {
            body += &format!(" /StructParents {place} /Tabs /S");
        }
        objects.set(number, body + " >>");
    }
    objects.set(
        tree,
        format!(
            "<< /Type /Pages /Kids [ {}] /Count {} >>",
            references(&pages),
            pages.len()
        ),
    );

    let mut entries = format!("<< /Type /Catalog /Pages {tree} 0 R");
    let destinations: String = document
        .pages
        .iter()
        .zip(&pages)
        .flat_map(|(page, number)| {
            let entry = move |(destination, at): &(String, Point)| {
                format!("{} [ {number} 0 R /XYZ {} {} null ] ", name(destination), at.x, at.y)
            };
            page.destinations.iter().map(entry)
        })
        .collect();
    if !destinations.is_empty() {
        entries += &format!(" /Dests << {destinations}>>");
    }
    if !document.metadata.is_empty() {
        let metadata = objects.reserve();
        objects.stream(metadata, "/Type /Metadata /Subtype /XML", &document.metadata);
        entries += &format!(" /Metadata {metadata} 0 R");
    }
    if !document.elements.is_empty() {
        let root = objects.reserve();
        for (place, element) in document.elements.iter().enumerate() {
            let number = elements[place];
            let parent = element.parent.map_or(root, |parent| elements[parent]);
            let mut body = format!("<< /Type /StructElem /S {} /P {parent} 0 R", name(&element.kind));
            for (key, value) in &element.texts {
                body += &format!(" /{key} {}", objects.text(number, value));
            }
            objects.set(number, body + &format!(" /K [ {}] >>", kids[place]));
        }
        let mut parent_entries: String = marked
            .iter()
            .enumerate()
            .map(|(place, found)| format!("{place} [ {}] ", references(found)))
            .collect();
        for (struct_parent, element_object) in &annotation_parents {
            parent_entries += &format!("{struct_parent} {element_object} 0 R ");
        }
        let numbers = objects.add(format!("<< /Nums [ {parent_entries}] >>"));
        let children = references(&roots);
        let mut root_body = format!("<< /Type /StructTreeRoot /K [ {children}] /ParentTree {numbers} 0 R");
        if !document.id_entries.is_empty() {
            let id_tree = objects.reserve();
            let mut sorted_ids = document.id_entries.clone();
            sorted_ids.sort_by(|left, right| left.0.cmp(&right.0));
            let names: String = sorted_ids
                .iter()
                .filter_map(|(id_text, element_index)| {
                    elements
                        .get(*element_index)
                        .map(|object_number| format!("{} {object_number} 0 R ", objects.text(id_tree, id_text)))
                })
                .collect();
            objects.set(id_tree, format!("<< /Names [ {names}] >>"));
            root_body += &format!(" /IDTree {id_tree} 0 R");
        }
        objects.set(root, root_body + " >>");
        entries += &format!(" /MarkInfo << /Marked true >> /StructTreeRoot {root} 0 R");
    }
    if let Some(outline) = document.outline.as_ref().filter(|outline| !outline.children.is_empty()) {
        let root = objects.reserve();
        let (first, last, count) = bookmarks(&mut objects, root, &outline.children, &pages);
        objects.set(
            root,
            format!("<< /Type /Outlines /First {first} 0 R /Last {last} 0 R /Count {count} >>"),
        );
        entries += &format!(" /Outlines {root} 0 R /PageMode /UseOutlines");
    }
    objects.set(catalog, entries + " >>");

    let information = (!document.information.is_empty()).then(|| {
        let number = objects.reserve();
        let entries: String = document
            .information
            .iter()
            .map(|(key, value)| format!(" /{key} {}", objects.text(number, value)))
            .collect();
        objects.set(number, format!("<<{entries} >>"));
        number
    });

    // Structure tags came with 1.4 and AES with 1.6.
    let version = if guard.is_some() { "1.6" } else { "1.4" };
    let mut out = format!("%PDF-{version}\n%\u{e2}\u{e3}\u{cf}\u{d3}\n").into_bytes();
    let mut offsets = Vec::with_capacity(objects.bodies.len());
    for (place, body) in objects.bodies.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", place + 1).bytes());
        out.extend(body);
        out.extend(b"\nendobj\n");
    }
    let table = out.len();
    let count = offsets.len() + 1;
    out.extend(format!("xref\n0 {count}\n0000000000 65535 f \n").bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    let digits: String = identifier.iter().map(|byte| format!("{byte:02X}")).collect();
    let mut trailer = format!("trailer\n<< /Size {count} /Root {catalog} 0 R /ID [ <{digits}> <{digits}> ]");
    if let Some(number) = information {
        trailer += &format!(" /Info {number} 0 R");
    }
    if let Some(number) = guard {
        trailer += &format!(" /Encrypt {number} 0 R");
    }
    out.extend(format!("{trailer} >>\nstartxref\n{table}\n%%EOF\n").bytes());
    out
}

/// Writes the lines under `parent`; the numbers of the first and last, and how many there are.
fn bookmarks(objects: &mut Objects, parent: usize, lines: &[Bookmark], pages: &[usize]) -> (usize, usize, usize) {
    let numbers: Vec<usize> = lines.iter().map(|_| objects.reserve()).collect();
    for (place, line) in lines.iter().enumerate() {
        let number = numbers[place];
        let mut body = format!("<< /Title {} /Parent {parent} 0 R", objects.text(number, &line.title));
        if let Some(before) = place.checked_sub(1) {
            body += &format!(" /Prev {} 0 R", numbers[before]);
        }
        if let Some(after) = numbers.get(place + 1) {
            body += &format!(" /Next {after} 0 R");
        }
        if !line.children.is_empty() {
            let (first, last, count) = bookmarks(objects, number, &line.children, pages);
            body += &format!(" /First {first} 0 R /Last {last} 0 R /Count {count}");
        }
        let page = line.page.and_then(|page| pages.get(page.checked_sub(1)?));
        match (page, &line.url, line.area) {
            (Some(page), _, Some(area)) => {
                let (x, y) = (area.origin.x, area.origin.y);
                let (right, top) = (x + area.size.width, y + area.size.height);
                body += &format!(" /Dest [ {page} 0 R /FitR {x} {y} {right} {top} ]");
            }
            (Some(page), _, None) => body += &format!(" /Dest [ {page} 0 R /Fit ]"),
            (None, Some(url), _) => body += &format!(" /A << /S /URI /URI {} >>", objects.text(number, url)),
            _ => {}
        }
        objects.set(number, body + " >>");
    }
    let first = numbers.first().copied().unwrap_or(parent);
    let last = numbers.last().copied().unwrap_or(parent);
    (first, last, lines.len())
}
