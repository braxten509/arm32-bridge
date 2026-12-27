//! Core Graphics `CGPDFDocument` and `CGPDFPage` PDF parsing, page tree, and box transforms.
//!
//! Used by `pdf::register`, `pdf::scanner`, and `pdf::context` to parse `%PDF-X.Y` files from a
//! `CGDataProvider` or `CFURL`, walk the `/Pages` tree with inherited `/MediaBox` and `/Rotate`,
//! expose catalog/info/ID dictionaries, and compute `CGPDFPageGetDrawingTransform`.
//!
//! Uses `super::{define_counted_class, make_counted, object_state, objects}`,
//! `super::super::{image_extras, shapes}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: box/version constants, `PdfDocumentState` and `PdfPageState` types,
//! `register()`, PDF object-table parser and page-tree flattener, and all 25 `CGPDFDocument*`/
//! `CGPDFPage*` C entry points.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::ffi::c_char;
use std::sync::{Arc, OnceLock};

use super::loading::{load, Loaded};
use super::objects::{materialize_array, materialize_dictionary};
use super::outline::read_outline;
use super::parser::{dict_lookup, find_subslice, parse_version, resolve_value, PdfObjectKey, PdfValue};
use super::{define_counted_class, make_counted, object_state};
use crate::apple::graphics::drawing::image_extras::file_path_from_url;
use crate::apple::graphics::drawing::shapes::provider_bytes;
use crate::apple::graphics::geometry::{self, Rect, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Class, Id};
use crate::loader::symbols::Registry;

const BOX_MEDIA: i32 = 0;
const BOX_CROP: i32 = 1;
const BOX_BLEED: i32 = 2;
const BOX_TRIM: i32 = 3;
const BOX_ART: i32 = 4;

const MAX_RESOLVE_DEPTH: usize = 16;
const DEGREES_FULL_TURN: i32 = 360;
const DEGREES_PER_RADIAN_HALF_TURN: f64 = 180.0;
const RIGHT_ANGLE_DEGREES: i32 = 90;
const HALF_DIVISOR: f64 = 2.0;
const PAYLOAD_OFFSET: usize = 8;

static DOCUMENT_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static PAGE_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

struct PdfDocumentState {
    major_version: i32,
    minor_version: i32,
    encrypted: bool,
    catalog: Id,
    info: Id,
    id_array: Id,
    outline: Id,
    pages: Vec<Id>,
    permissions: i32,
    /// The file, kept while its password is still unknown.
    locked: Option<Vec<u8>>,
}

impl Drop for PdfDocumentState {
    fn drop(&mut self) {
        if self.catalog != 0 {
            counted::release(self.catalog);
        }
        if self.info != 0 {
            counted::release(self.info);
        }
        if self.id_array != 0 {
            counted::release(self.id_array);
        }
        if self.outline != 0 {
            counted::release(self.outline);
        }
        for &page in &self.pages {
            counted::release(page);
        }
    }
}

pub(super) struct PdfPageState {
    pub(super) document: Id,
    pub(super) page_number: usize,
    pub(super) dictionary: Id,
    pub(super) media_box: Rect,
    pub(super) crop_box: Option<Rect>,
    pub(super) bleed_box: Option<Rect>,
    pub(super) trim_box: Option<Rect>,
    pub(super) art_box: Option<Rect>,
    pub(super) rotation: i32,
    pub(super) content_streams: Vec<Id>,
    /// The page's own dictionary, its resources (perhaps from a parent) and the file's objects.
    pub(super) entries: Vec<(String, PdfValue)>,
    pub(super) resources: PdfValue,
    pub(super) objects: Arc<HashMap<PdfObjectKey, PdfValue>>,
}

impl Drop for PdfPageState {
    fn drop(&mut self) {
        counted::store_weak(&mut self.document, 0);
        if self.dictionary != 0 {
            counted::release(self.dictionary);
        }
        for &stream in &self.content_streams {
            counted::release(stream);
        }
    }
}

/// Registers all 16 `CGPDFDocument*` and 9 `CGPDFPage*` C functions.
pub(super) fn register(registry: &mut Registry) {
    ensure_document_class();
    ensure_page_class();
    for (name, function) in [
        ("CGPDFDocumentGetTypeID", document_get_type_id as usize),
        (
            "CGPDFDocumentCreateWithProvider",
            document_create_with_provider as usize,
        ),
        ("CGPDFDocumentCreateWithURL", document_create_with_url as usize),
        ("CGPDFDocumentRetain", document_retain as usize),
        ("CGPDFDocumentRelease", document_release as usize),
        ("CGPDFDocumentGetVersion", document_get_version as usize),
        ("CGPDFDocumentIsEncrypted", document_is_encrypted as usize),
        (
            "CGPDFDocumentUnlockWithPassword",
            document_unlock_with_password as usize,
        ),
        ("CGPDFDocumentIsUnlocked", document_is_unlocked as usize),
        ("CGPDFDocumentAllowsPrinting", document_allows_printing as usize),
        ("CGPDFDocumentAllowsCopying", document_allows_copying as usize),
        (
            "CGPDFDocumentGetAccessPermissions",
            document_access_permissions as usize,
        ),
        ("CGPDFDocumentGetNumberOfPages", document_get_number_of_pages as usize),
        ("CGPDFDocumentGetPage", document_get_page as usize),
        ("CGPDFDocumentGetCatalog", document_get_catalog as usize),
        ("CGPDFDocumentGetInfo", document_get_info as usize),
        ("CGPDFDocumentGetID", document_get_id as usize),
        ("CGPDFDocumentGetOutline", document_get_outline as usize),
        ("CGPDFPageGetTypeID", page_get_type_id as usize),
        ("CGPDFPageRetain", page_retain as usize),
        ("CGPDFPageRelease", page_release as usize),
        ("CGPDFPageGetDocument", page_get_document as usize),
        ("CGPDFPageGetPageNumber", page_get_page_number as usize),
        ("CGPDFPageGetBoxRect", page_get_box_rect as usize),
        ("CGPDFPageGetRotationAngle", page_get_rotation_angle as usize),
        ("CGPDFPageGetDrawingTransform", page_get_drawing_transform as usize),
        ("CGPDFPageGetDictionary", page_get_dictionary as usize),
    ] {
        registry.function(name, function);
    }
}

/// Returns the backing `PdfPageState` for `page`, if valid.
pub(super) fn pdf_page_state(page: Id) -> Option<&'static PdfPageState> {
    object_state::<PdfPageState>(page, ensure_page_class().0)
}

fn ensure_document_class() -> (Class, usize) {
    *DOCUMENT_CLASS.get_or_init(|| define_counted_class("CGPDFDocument"))
}

fn ensure_page_class() -> (Class, usize) {
    *PAGE_CLASS.get_or_init(|| define_counted_class("CGPDFPage"))
}

pub(super) fn parse_pdf_document(bytes: &[u8]) -> Option<Id> {
    let header = find_subslice(bytes, b"%PDF-")?;
    let version = parse_version(&bytes[header + 5..]);
    // Most protected files open with no password at all.
    let state = document_state(bytes, b"", version);
    let document = make_counted(ensure_document_class().0, state);
    bind_pages(document);
    Some(document)
}

/// What the file holds, as far as `password` opens it.
fn document_state(bytes: &[u8], password: &[u8], (major, minor): (i32, i32)) -> PdfDocumentState {
    let Loaded {
        objects,
        trailer,
        encrypted,
        locked,
        permissions,
    } = load(bytes, password);
    let mut state = PdfDocumentState {
        major_version: major,
        minor_version: minor,
        encrypted,
        catalog: 0,
        info: 0,
        id_array: 0,
        outline: 0,
        pages: Vec::new(),
        permissions,
        locked: locked.then(|| bytes.to_vec()),
    };
    if let Some(PdfValue::Array(items)) = dict_lookup(&trailer, "ID") {
        state.id_array = materialize_array(items, &objects, MAX_RESOLVE_DEPTH);
    }
    if locked {
        return state;
    }
    let root_value = dict_lookup(&trailer, "Root")
        .map(|entry| resolve_value(entry, &objects, MAX_RESOLVE_DEPTH))
        .or_else(|| find_catalog_fallback(&objects));
    let catalog_entries = match root_value {
        Some(PdfValue::Dictionary(entries)) => entries,
        _ => Vec::new(),
    };
    state.catalog = materialize_dictionary(&catalog_entries, &objects, MAX_RESOLVE_DEPTH);
    let info = dict_lookup(&trailer, "Info").map(|entry| resolve_value(entry, &objects, MAX_RESOLVE_DEPTH));
    if let Some(PdfValue::Dictionary(entries)) = info {
        state.info = materialize_dictionary(&entries, &objects, MAX_RESOLVE_DEPTH);
    }
    let objects = Arc::new(objects);
    let mut found = Vec::new();
    if let Some(pages) = dict_lookup(&catalog_entries, "Pages") {
        collect_pages(pages, &objects, &Inherited::default(), MAX_RESOLVE_DEPTH, &mut found);
    }
    let references: Vec<_> = found.iter().map(|(_, inherited)| inherited.reference).collect();
    state.outline = read_outline(&catalog_entries, &objects, &references);
    state.pages = found
        .into_iter()
        .enumerate()
        .map(|(index, page)| make_page(index + 1, page, &objects))
        .collect();
    state
}

fn make_page(
    page_number: usize,
    (entries, inherited): (Vec<(String, PdfValue)>, Inherited),
    objects: &Arc<HashMap<PdfObjectKey, PdfValue>>,
) -> Id {
    let box_named = |name: &str| parse_box_rect(&entries, name, objects);
    let state = PdfPageState {
        document: 0,
        page_number,
        dictionary: materialize_dictionary(&entries, objects, MAX_RESOLVE_DEPTH),
        media_box: inherited.media_box.unwrap_or_default(),
        crop_box: box_named("CropBox"),
        bleed_box: box_named("BleedBox"),
        trim_box: box_named("TrimBox"),
        art_box: box_named("ArtBox"),
        rotation: inherited.rotation,
        content_streams: extract_content_streams(&entries, objects),
        resources: inherited.resources,
        entries,
        objects: objects.clone(),
    };
    make_counted(ensure_page_class().0, state)
}

/// Gives each page its weak way back to the document, so a kept page never follows a freed one.
fn bind_pages(document: Id) {
    let Some(state) = object_state::<PdfDocumentState>(document, ensure_document_class().0) else {
        return;
    };
    for &page in &state.pages {
        let slot = (page + PAYLOAD_OFFSET) as *const *mut PdfPageState;
        unsafe {
            if let Some(page_state) = (*slot).as_mut() {
                counted::store_weak(&mut page_state.document, document);
            }
        }
    }
}

fn find_catalog_fallback(objects: &HashMap<PdfObjectKey, PdfValue>) -> Option<PdfValue> {
    objects.values().find_map(|value| {
        if let PdfValue::Dictionary(entries) = value {
            if matches!(dict_lookup(entries, "Type"), Some(PdfValue::Name(name)) if name == "Catalog") {
                return Some(value.clone());
            }
        }
        None
    })
}

/// What a page takes from the nodes above it when it does not say itself.
#[derive(Clone)]
struct Inherited {
    media_box: Option<Rect>,
    rotation: i32,
    resources: PdfValue,
    /// The page's own object.
    reference: Option<PdfObjectKey>,
}

impl Default for Inherited {
    fn default() -> Self {
        Self {
            media_box: None,
            rotation: 0,
            resources: PdfValue::Null,
            reference: None,
        }
    }
}

fn collect_pages(
    node: &PdfValue,
    table: &HashMap<PdfObjectKey, PdfValue>,
    above: &Inherited,
    depth: usize,
    out: &mut Vec<(Vec<(String, PdfValue)>, Inherited)>,
) {
    if depth == 0 {
        return;
    }
    let PdfValue::Dictionary(entries) = resolve_value(node, table, MAX_RESOLVE_DEPTH) else {
        return;
    };
    let here = Inherited {
        media_box: parse_box_rect(&entries, "MediaBox", table).or(above.media_box),
        rotation: parse_int_entry(&entries, "Rotate", table).unwrap_or(above.rotation),
        resources: dict_lookup(&entries, "Resources").unwrap_or(&above.resources).clone(),
        reference: match node {
            PdfValue::Reference(number, generation) => Some((*number, *generation)),
            _ => None,
        },
    };
    let kind = dict_lookup(&entries, "Type").and_then(|value| match resolve_value(value, table, MAX_RESOLVE_DEPTH) {
        PdfValue::Name(name) => Some(name),
        _ => None,
    });
    if kind.as_deref() == Some("Pages") {
        if let Some(kids) = dict_lookup(&entries, "Kids") {
            if let PdfValue::Array(children) = resolve_value(kids, table, MAX_RESOLVE_DEPTH) {
                for child in children {
                    collect_pages(&child, table, &here, depth - 1, out);
                }
            }
        }
    } else if kind.as_deref() == Some("Page") {
        out.push((entries, here));
    }
}

fn parse_box_rect(entries: &[(String, PdfValue)], key: &str, table: &HashMap<PdfObjectKey, PdfValue>) -> Option<Rect> {
    let value = dict_lookup(entries, key)?;
    let PdfValue::Array(items) = resolve_value(value, table, MAX_RESOLVE_DEPTH) else {
        return None;
    };
    if items.len() < 4 {
        return None;
    }
    let number = |item: &PdfValue| -> Option<f64> {
        match resolve_value(item, table, MAX_RESOLVE_DEPTH) {
            PdfValue::Integer(int_val) => Some(int_val as f64),
            PdfValue::Real(real_val) => Some(real_val),
            _ => None,
        }
    };
    let (x0, y0, x1, y1) = (
        number(&items[0])?,
        number(&items[1])?,
        number(&items[2])?,
        number(&items[3])?,
    );
    let min_x = x0.min(x1);
    let min_y = y0.min(y1);
    Some(Rect::new(min_x, min_y, (x1 - x0).abs(), (y1 - y0).abs()))
}

fn parse_int_entry(entries: &[(String, PdfValue)], key: &str, table: &HashMap<PdfObjectKey, PdfValue>) -> Option<i32> {
    let value = dict_lookup(entries, key)?;
    match resolve_value(value, table, MAX_RESOLVE_DEPTH) {
        PdfValue::Integer(int_val) => Some(int_val as i32),
        _ => None,
    }
}

fn extract_content_streams(entries: &[(String, PdfValue)], table: &HashMap<PdfObjectKey, PdfValue>) -> Vec<Id> {
    let Some(contents) = dict_lookup(entries, "Contents") else {
        return Vec::new();
    };
    let mut streams = Vec::new();
    match resolve_value(contents, table, MAX_RESOLVE_DEPTH) {
        PdfValue::Stream { dictionary, bytes } => {
            streams.push(super::objects::materialize_stream(
                &dictionary,
                bytes,
                table,
                MAX_RESOLVE_DEPTH,
            ));
        }
        PdfValue::Array(items) => {
            for item in items {
                if let PdfValue::Stream { dictionary, bytes } = resolve_value(&item, table, MAX_RESOLVE_DEPTH) {
                    streams.push(super::objects::materialize_stream(
                        &dictionary,
                        bytes,
                        table,
                        MAX_RESOLVE_DEPTH,
                    ));
                }
            }
        }
        _ => {}
    }
    streams
}

extern "C" fn document_get_type_id() -> usize {
    ensure_document_class().1
}

extern "C" fn document_create_with_provider(provider: Id) -> Id {
    let Some(bytes) = provider_bytes(provider) else {
        return 0;
    };
    parse_pdf_document(&bytes).unwrap_or(0)
}

extern "C" fn document_create_with_url(url: Id) -> Id {
    let Some(path) = file_path_from_url(url) else {
        return 0;
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return 0;
    };
    parse_pdf_document(&bytes).unwrap_or(0)
}

extern "C" fn document_retain(document: Id) -> Id {
    counted::retain(document)
}

extern "C" fn document_release(document: Id) {
    counted::release(document);
}

pub(super) extern "C" fn document_get_version(document: Id, major: *mut i32, minor: *mut i32) {
    let Some(state) = object_state::<PdfDocumentState>(document, ensure_document_class().0) else {
        return;
    };
    if !major.is_null() {
        unsafe { *major = state.major_version };
    }
    if !minor.is_null() {
        unsafe { *minor = state.minor_version };
    }
}

pub(super) extern "C" fn document_is_encrypted(document: Id) -> bool {
    object_state::<PdfDocumentState>(document, ensure_document_class().0).is_some_and(|state| state.encrypted)
}

pub(super) extern "C" fn document_unlock_with_password(document: Id, password: *const c_char) -> bool {
    let Some(state) = object_state::<PdfDocumentState>(document, ensure_document_class().0) else {
        return false;
    };
    let Some(source) = &state.locked else { return true };
    if password.is_null() {
        return false;
    }
    let password = unsafe { std::ffi::CStr::from_ptr(password) }.to_bytes();
    let opened = document_state(source, password, (state.major_version, state.minor_version));
    if opened.locked.is_some() {
        return false;
    }
    let slot = (document + PAYLOAD_OFFSET) as *const *mut PdfDocumentState;
    unsafe {
        if let Some(state) = (*slot).as_mut() {
            *state = opened;
        }
    }
    bind_pages(document);
    true
}

pub(super) extern "C" fn document_is_unlocked(document: Id) -> bool {
    object_state::<PdfDocumentState>(document, ensure_document_class().0).is_some_and(|state| state.locked.is_none())
}

/// The `CGPDFAccessPermissions` bit of each `P` bit of the file.
const PERMISSION_BITS: [(i32, u32); 8] = [(2, 1), (11, 2), (3, 4), (10, 8), (4, 16), (9, 32), (5, 64), (8, 128)];

pub(super) extern "C" fn document_access_permissions(document: Id) -> u32 {
    let Some(state) = object_state::<PdfDocumentState>(document, ensure_document_class().0) else {
        return 0;
    };
    if state.locked.is_some() {
        return 0;
    }
    let allowed = |bit: i32| state.permissions & (1 << bit) != 0;
    PERMISSION_BITS
        .iter()
        .filter(|(bit, _)| allowed(*bit))
        .map(|(_, flag)| flag)
        .sum()
}

extern "C" fn document_allows_printing(document: Id) -> bool {
    document_access_permissions(document) & 1 != 0
}

extern "C" fn document_allows_copying(document: Id) -> bool {
    document_access_permissions(document) & 16 != 0
}

pub(super) extern "C" fn document_get_number_of_pages(document: Id) -> usize {
    object_state::<PdfDocumentState>(document, ensure_document_class().0).map_or(0, |state| state.pages.len())
}

pub(super) extern "C" fn document_get_outline(document: Id) -> Id {
    object_state::<PdfDocumentState>(document, ensure_document_class().0).map_or(0, |state| state.outline)
}

pub(super) extern "C" fn document_get_page(document: Id, page_number: usize) -> Id {
    if page_number == 0 {
        return 0;
    }
    object_state::<PdfDocumentState>(document, ensure_document_class().0)
        .and_then(|state| state.pages.get(page_number - 1).copied())
        .unwrap_or(0)
}

extern "C" fn document_get_catalog(document: Id) -> Id {
    object_state::<PdfDocumentState>(document, ensure_document_class().0).map_or(0, |state| state.catalog)
}

extern "C" fn document_get_info(document: Id) -> Id {
    object_state::<PdfDocumentState>(document, ensure_document_class().0).map_or(0, |state| state.info)
}

extern "C" fn document_get_id(document: Id) -> Id {
    object_state::<PdfDocumentState>(document, ensure_document_class().0).map_or(0, |state| state.id_array)
}

extern "C" fn page_get_type_id() -> usize {
    ensure_page_class().1
}

extern "C" fn page_retain(page: Id) -> Id {
    counted::retain(page)
}

extern "C" fn page_release(page: Id) {
    counted::release(page);
}

extern "C" fn page_get_document(page: Id) -> Id {
    pdf_page_state(page).map_or(0, |state| {
        if state.document != 0 && counted::is_tracked(state.document) {
            state.document
        } else {
            0
        }
    })
}

extern "C" fn page_get_page_number(page: Id) -> usize {
    pdf_page_state(page).map_or(0, |state| state.page_number)
}

pub(super) extern "C" fn page_get_box_rect(page: Id, box_kind: i32) -> Rect {
    let Some(state) = pdf_page_state(page) else {
        return Rect::default();
    };
    match box_kind {
        BOX_MEDIA => state.media_box,
        BOX_CROP => state.crop_box.unwrap_or(state.media_box),
        BOX_BLEED => state.bleed_box.or(state.crop_box).unwrap_or(state.media_box),
        BOX_TRIM => state.trim_box.or(state.crop_box).unwrap_or(state.media_box),
        BOX_ART => state.art_box.or(state.crop_box).unwrap_or(state.media_box),
        _ => state.media_box,
    }
}

pub(super) extern "C" fn page_get_rotation_angle(page: Id) -> i32 {
    pdf_page_state(page).map_or(0, |state| state.rotation)
}

pub(super) extern "C" fn page_get_drawing_transform(
    page: Id,
    box_kind: i32,
    rect: Rect,
    rotate: i32,
    preserve_aspect_ratio: bool,
) -> Transform {
    let Some(state) = pdf_page_state(page) else {
        return IDENTITY;
    };
    let page_box = page_get_box_rect(page, box_kind);
    if page_box.size.width <= 0.0 || page_box.size.height <= 0.0 {
        return IDENTITY;
    }
    let total_degrees = (state.rotation + rotate).rem_euclid(DEGREES_FULL_TURN);
    let swapped = (total_degrees / RIGHT_ANGLE_DEGREES) % 2 != 0;
    let effective_width = if swapped {
        page_box.size.height
    } else {
        page_box.size.width
    };
    let effective_height = if swapped {
        page_box.size.width
    } else {
        page_box.size.height
    };
    let mut scale_x = rect.size.width / effective_width;
    let mut scale_y = rect.size.height / effective_height;
    if preserve_aspect_ratio {
        let uniform = scale_x.min(scale_y);
        scale_x = uniform;
        scale_y = uniform;
    }
    let center_x = page_box.origin.x + page_box.size.width / HALF_DIVISOR;
    let center_y = page_box.origin.y + page_box.size.height / HALF_DIVISOR;
    let target_x = rect.origin.x + rect.size.width / HALF_DIVISOR;
    let target_y = rect.origin.y + rect.size.height / HALF_DIVISOR;
    let radians = -f64::from(total_degrees) * PI / DEGREES_PER_RADIAN_HALF_TURN;
    let (sine, cosine) = radians.sin_cos();

    let to_origin = Transform {
        tx: -center_x,
        ty: -center_y,
        ..IDENTITY
    };
    let rotation_matrix = Transform {
        a: cosine,
        b: sine,
        c: -sine,
        d: cosine,
        tx: 0.0,
        ty: 0.0,
    };
    let scale_matrix = Transform {
        a: scale_x,
        d: scale_y,
        ..IDENTITY
    };
    let to_target = Transform {
        tx: target_x,
        ty: target_y,
        ..IDENTITY
    };
    geometry::tidy(geometry::concat(
        geometry::concat(geometry::concat(to_origin, rotation_matrix), scale_matrix),
        to_target,
    ))
}

extern "C" fn page_get_dictionary(page: Id) -> Id {
    pdf_page_state(page).map_or(0, |state| state.dictionary)
}
