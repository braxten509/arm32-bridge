//! `NSItemProvider`: hands text, pictures, links and files from one place to another, each in several forms.
//!
//! Used by `crate::apple::register`; games use it for sharing, dragging and pasting.
//! Uses `loading` for handing things over, `forms` for the forms of Apple's own objects, and `services::file_kinds`.
//!
//! Main parts, in order: what a provider offers, `register`, making one, adding offers, and asking what it has.

mod forms;
mod loading;

pub(crate) use loading::{bytes_of, offered_of, Offered};

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::file_kinds::objects::{name_of, object_of};
use super::file_kinds::{is_under, kind_of_name};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, handler_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, Registry};

const NAME: &str = "suggestedName";
const PREVIEW: &str = "previewImageHandler";
/// `NSItemProviderFileOptionOpenInPlace`.
const OPEN_IN_PLACE: usize = 1;

/// Where the thing behind an offer comes from. Objects and blocks are held for as long as the offer.
enum Source {
    /// An object that writes itself in the offer's form.
    Object(Id),
    /// A block that makes such an object.
    LateObject(usize),
    /// A block that gives data.
    Data(usize),
    /// A block that gives a file.
    File(usize),
    /// An existing file.
    ReadyFile(Id),
    /// A thing handed over as it is.
    Item(Id),
    /// A block that gives a thing, of the class asked for.
    LateItem(usize),
}

impl Drop for Source {
    fn drop(&mut self) {
        match *self {
            Source::Object(object) | Source::ReadyFile(object) | Source::Item(object) => counted::release(object),
            Source::LateObject(block) | Source::Data(block) | Source::File(block) | Source::LateItem(block) => {
                block_release(block as *mut BlockHeader);
            }
        }
    }
}

struct Offer {
    kind: String,
    source: Source,
    opens_in_place: bool,
}

type Offers = Option<HashMap<Id, Vec<Arc<Offer>>>>;

fn table() -> MutexGuard<'static, Offers> {
    static OFFERS: Mutex<Offers> = Mutex::new(None);
    OFFERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn offers(this: Id) -> Vec<Arc<Offer>> {
    table()
        .as_ref()
        .and_then(|all| all.get(&this).cloned())
        .unwrap_or_default()
}

/// Adds an offer; a new one for the same kind takes the old one's place.
fn add(this: Id, kind: String, source: Source, opens_in_place: bool) {
    let offer = Arc::new(Offer {
        kind,
        source,
        opens_in_place,
    });
    let replaced = {
        let mut all = table();
        let list = all.get_or_insert_with(HashMap::new).entry(this).or_default();
        match list.iter_mut().find(|known| known.kind == offer.kind) {
            Some(known) => Some(std::mem::replace(known, offer)),
            None => {
                list.push(offer);
                None
            }
        }
    };
    drop(replaced);
}

/// The first offer that is of this kind.
fn offer_for(this: Id, kind: &str) -> Option<Arc<Offer>> {
    offers(this).into_iter().find(|offer| is_under(&offer.kind, kind))
}

fn held(block: usize) -> usize {
    block_copy(block as *mut BlockHeader) as usize
}

pub fn register(registry: &mut Registry) {
    for (name, text) in [
        ("NSItemProviderErrorDomain", "NSItemProviderErrorDomain"),
        (
            "NSItemProviderPreferredImageSizeKey",
            "NSItemProviderPreferredImageSizeKey",
        ),
    ] {
        registry.data(name, leak(string::make(text)));
    }
    let class = define_class("NSItemProvider", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithObject:", init_with_object as usize),
            ("initWithContentsOfURL:", init_with_file as usize),
            (
                "initWithContentsOfURL:contentType:openInPlace:coordinated:visibility:",
                init_with_file_of_kind as usize,
            ),
            ("initWithItem:typeIdentifier:", init_with_item as usize),
            ("copyWithZone:", copy as usize),
            ("dealloc", dealloc as usize),
            ("description", description as usize),
            ("suggestedName", suggested_name as usize),
            ("setSuggestedName:", set_suggested_name as usize),
            ("previewImageHandler", preview_handler as usize),
            ("setPreviewImageHandler:", set_preview_handler as usize),
            ("registerObject:visibility:", add_object as usize),
            (
                "registerObjectOfClass:visibility:loadHandler:",
                add_late_object as usize,
            ),
            ("registerItemForTypeIdentifier:loadHandler:", add_late_item as usize),
            (
                "registerDataRepresentationForTypeIdentifier:visibility:loadHandler:",
                add_data as usize,
            ),
            (
                "registerDataRepresentationForContentType:visibility:loadHandler:",
                add_data as usize,
            ),
            (
                "registerFileRepresentationForTypeIdentifier:fileOptions:visibility:loadHandler:",
                add_file as usize,
            ),
            (
                "registerFileRepresentationForContentType:visibility:openInPlace:loadHandler:",
                add_file_of_kind as usize,
            ),
            ("registeredTypeIdentifiers", kinds as usize),
            ("registeredTypeIdentifiersWithFileOptions:", kinds_with_options as usize),
            ("registeredContentTypes", kind_objects as usize),
            ("registeredContentTypesForOpenInPlace", kind_objects_in_place as usize),
            (
                "registeredContentTypesConformingToContentType:",
                kind_objects_under as usize,
            ),
            ("hasItemConformingToTypeIdentifier:", has_kind as usize),
            (
                "hasRepresentationConformingToTypeIdentifier:fileOptions:",
                has_kind_with_options as usize,
            ),
        ],
    );
    loading::register(class);
    forms::register();
}

/// The kinds a provider offers, the best first.
pub(crate) fn kinds_of(this: Id) -> Vec<String> {
    offers(this).iter().map(|offer| offer.kind.clone()).collect()
}

/// The kind a call names by text or by a `UTType`.
fn kind_named(kind: Id) -> String {
    match name_of(kind) {
        "" if string::is_string(kind) => string::get(kind),
        name => name.to_string(),
    }
}

// ----- Making one -----

extern "C" fn init_with_object(this: Id, _: Sel, object: Id) -> Id {
    add_object(this, 0, object, 0);
    this
}

/// Offers what the file holds, its address, and the address as a link.
extern "C" fn init_with_file(this: Id, _: Sel, file: Id) -> Id {
    offer_file(this, file, None, false)
}

fn offer_file(this: Id, file: Id, kind: Option<String>, opens_in_place: bool) -> Id {
    if file == 0 || runtime::send(file, "isFileURL", &[]) & 0xFF == 0 {
        counted::release(this);
        return 0;
    }
    let path = string::get(runtime::send(file, "path", &[]));
    let kind = kind.unwrap_or_else(|| kind_of_name(&path));
    add(this, kind, Source::ReadyFile(counted::retain(file)), opens_in_place);
    for kind in ["public.file-url", "public.url"] {
        add(this, kind.to_string(), Source::Object(counted::retain(file)), false);
    }
    this
}

extern "C" fn init_with_file_of_kind(
    this: Id,
    _: Sel,
    file: Id,
    kind: Id,
    opens_in_place: bool,
    _is_coordinated: bool,
    _visibility: isize,
) -> Id {
    let kind = (kind != 0).then(|| kind_named(kind));
    offer_file(this, file, kind, opens_in_place)
}

extern "C" fn init_with_item(this: Id, _: Sel, item: Id, kind: Id) -> Id {
    if item != 0 && kind != 0 {
        add(this, kind_named(kind), Source::Item(counted::retain(item)), false);
    }
    this
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let made = runtime::send(runtime::class_named("NSItemProvider"), "alloc", &[]);
    let made = runtime::send(made, "init", &[]);
    let list = offers(this);
    table().get_or_insert_with(HashMap::new).insert(made, list);
    set_suggested_name(made, 0, suggested_name(this, 0));
    set_preview_handler(made, 0, preview_handler(this, 0));
    made
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    let gone = table().as_mut().and_then(|all| all.remove(&this));
    drop(gone);
    handler_blocks::set(this, PREVIEW, 0);
    let parent = runtime::class_named("NSObject");
    let parent = runtime::lock().lookup(parent, selector);
    if let Some(implementation) = parent {
        let finish: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
        finish(this, selector);
    }
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let list = string::get(runtime::send(kinds(this, 0), "description", &[]));
    string::hand_out(&format!("<NSItemProvider: {this:#x}> {{types = {list}}}"))
}

extern "C" fn suggested_name(this: Id, _: Sel) -> Id {
    property_get(this, NAME).unwrap_or(0) as Id
}

extern "C" fn set_suggested_name(this: Id, _: Sel, name: Id) {
    if name == 0 {
        property_set(this, NAME, 0);
        return;
    }
    let copy = string::make(&string::get(name));
    property_set_object(this, NAME, copy);
    counted::release(copy);
}

extern "C" fn preview_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, PREVIEW)
}

extern "C" fn set_preview_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, PREVIEW, block);
}

// ----- Adding offers -----

/// The forms an object, or a class of them, can write itself in.
fn writable_kinds(of: Id) -> Vec<String> {
    let selector = "writableTypeIdentifiersForItemProvider";
    if of == 0 || runtime::imp_for(of, runtime::sel(selector)).is_none() {
        return Vec::new();
    }
    let kinds = collections::array_items(runtime::send(of, selector, &[]));
    kinds.into_iter().map(string::get).collect()
}

extern "C" fn add_object(this: Id, _: Sel, object: Id, _visibility: isize) {
    if object == 0 {
        return;
    }
    let mut kinds = writable_kinds(object);
    if kinds.is_empty() {
        kinds = writable_kinds(runtime::send(object, "class", &[]));
    }
    for kind in kinds {
        add(this, kind, Source::Object(counted::retain(object)), false);
    }
}

extern "C" fn add_late_object(this: Id, _: Sel, class: Class, _visibility: isize, block: usize) {
    for kind in writable_kinds(class) {
        add(this, kind, Source::LateObject(held(block)), false);
    }
}

extern "C" fn add_late_item(this: Id, _: Sel, kind: Id, block: usize) {
    add(this, kind_named(kind), Source::LateItem(held(block)), false);
}

extern "C" fn add_data(this: Id, _: Sel, kind: Id, _visibility: isize, block: usize) {
    add(this, kind_named(kind), Source::Data(held(block)), false);
}

extern "C" fn add_file(this: Id, _: Sel, kind: Id, options: usize, _visibility: isize, block: usize) {
    let opens_in_place = options & OPEN_IN_PLACE != 0;
    add(this, kind_named(kind), Source::File(held(block)), opens_in_place);
}

extern "C" fn add_file_of_kind(this: Id, _: Sel, kind: Id, _visibility: isize, opens_in_place: bool, block: usize) {
    add(this, kind_named(kind), Source::File(held(block)), opens_in_place);
}

// ----- Asking what it has -----

fn list_of(this: Id, fits: impl Fn(&Offer) -> bool, object: fn(&str) -> Id) -> Id {
    let offers = offers(this);
    let list: Vec<Id> = offers
        .iter()
        .filter(|offer| fits(offer))
        .map(|offer| object(&offer.kind))
        .collect();
    collections::array_autoreleased(&list)
}

extern "C" fn kinds(this: Id, _: Sel) -> Id {
    list_of(this, |_| true, string::hand_out)
}

extern "C" fn kinds_with_options(this: Id, _: Sel, options: usize) -> Id {
    list_of(
        this,
        |offer| options & OPEN_IN_PLACE == 0 || offer.opens_in_place,
        string::hand_out,
    )
}

extern "C" fn kind_objects(this: Id, _: Sel) -> Id {
    list_of(this, |_| true, object_of)
}

extern "C" fn kind_objects_in_place(this: Id, _: Sel) -> Id {
    list_of(this, |offer| offer.opens_in_place, object_of)
}

extern "C" fn kind_objects_under(this: Id, _: Sel, kind: Id) -> Id {
    let wanted = kind_named(kind);
    list_of(this, |offer| is_under(&offer.kind, &wanted), object_of)
}

extern "C" fn has_kind(this: Id, _: Sel, kind: Id) -> bool {
    offer_for(this, &kind_named(kind)).is_some()
}

extern "C" fn has_kind_with_options(this: Id, _: Sel, kind: Id, options: usize) -> bool {
    let wanted = kind_named(kind);
    offers(this)
        .iter()
        .any(|offer| is_under(&offer.kind, &wanted) && (options & OPEN_IN_PLACE == 0 || offer.opens_in_place))
}
