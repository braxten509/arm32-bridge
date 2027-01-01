//! CoreText `CTFontCollection` and `CTFontManager` font discovery and dynamic registration APIs.
//!
//! Used by `core_text::register` to expose all 6 `CTFontCollection*` and 11 `CTFontManager*` C
//! functions for querying available font descriptors and dynamically loading font URLs or `CGFont`s.
//!
//! Uses `super::{constants, descriptor}`, `done_blocks`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::drawing`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: error constants and `CollectionState`, `register()`, private collection
//! and error helpers, `CTFontCollection*` entry points, and `CTFontManager*` entry points.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::OnceLock;

use super::constants::{
    KEY_COLLECTION_REMOVE_DUPLICATES, KEY_FONT_FAMILY_NAME, KEY_FONT_MANAGER_ERROR_DOMAIN, KEY_FONT_MANAGER_ERROR_URLS,
    KEY_FONT_NAME, KEY_FONT_STYLE_NAME, KEY_FONT_TRAITS, KEY_FONT_URL,
};
use super::descriptor::{available_descriptors, descriptor_state, make_descriptor_from_pairs};
use super::font_faces::{traits_dictionary, traits_of_face};
use super::{
    define_counted_class, dictionary_bool, dictionary_string, file_url_path, graphics_font_state, make_counted_object,
    object_state, retained_copy,
};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::{
    is_custom_font_registered, load_face_from_bytes, load_face_from_path, name_record, own_names, register_custom_font,
    unregister_custom_font, LoadedFace,
};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const ERROR_FILE_NOT_FOUND: isize = 101;
const ERROR_ALREADY_REGISTERED: isize = 105;
const ERROR_NOT_REGISTERED: isize = 201;

type SortDescriptorsCallback = extern "C" fn(Id, Id, usize) -> isize;

/// Backing storage for `CTFontCollectionRef`.
struct CollectionState {
    descriptors: Vec<Id>,
    remove_duplicates: bool,
}

impl Drop for CollectionState {
    fn drop(&mut self) {
        for &descriptor in &self.descriptors {
            counted::release(descriptor);
        }
    }
}

static COLLECTION_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

/// Registers all 6 `CTFontCollection*` and 11 `CTFontManager*` C functions.
pub(super) fn register(registry: &mut Registry) {
    ensure_collection_class();
    for (name, function) in [
        ("CTFontCollectionGetTypeID", collection_get_type_id as usize),
        (
            "CTFontCollectionCreateFromAvailableFonts",
            collection_create_from_available as usize,
        ),
        (
            "CTFontCollectionCreateWithFontDescriptors",
            collection_create_with_descriptors as usize,
        ),
        (
            "CTFontCollectionCreateCopyWithFontDescriptors",
            collection_create_copy_with_descriptors as usize,
        ),
        (
            "CTFontCollectionCreateMatchingFontDescriptors",
            collection_create_matching_descriptors as usize,
        ),
        (
            "CTFontCollectionCreateMatchingFontDescriptorsSortedWithCallback",
            collection_create_matching_sorted as usize,
        ),
        ("CTFontManagerRegisterFontsForURL", manager_register_url as usize),
        ("CTFontManagerUnregisterFontsForURL", manager_unregister_url as usize),
        (
            "CTFontManagerRegisterGraphicsFont",
            manager_register_graphics_font as usize,
        ),
        (
            "CTFontManagerUnregisterGraphicsFont",
            manager_unregister_graphics_font as usize,
        ),
        ("CTFontManagerRegisterFontsForURLs", manager_register_urls as usize),
        ("CTFontManagerUnregisterFontsForURLs", manager_unregister_urls as usize),
        ("CTFontManagerRegisterFontURLs", register_urls_and_tell as usize),
        ("CTFontManagerUnregisterFontURLs", unregister_urls_and_tell as usize),
        ("CTFontManagerRequestFonts", request_fonts as usize),
        (
            "CTFontManagerCopyAvailableFontFamilyNames",
            manager_copy_families as usize,
        ),
        ("CTFontManagerCopyAvailablePostScriptNames", manager_copy_names as usize),
        (
            "CTFontManagerCreateFontDescriptorsFromURL",
            manager_descriptors_from_url as usize,
        ),
        (
            "CTFontManagerCreateFontDescriptorsFromData",
            manager_descriptors_from_data as usize,
        ),
        (
            "CTFontManagerCreateFontDescriptorFromData",
            manager_descriptor_from_data as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

fn ensure_collection_class() -> (Class, usize) {
    *COLLECTION_CLASS.get_or_init(|| define_counted_class("CTFontCollection"))
}

fn make_font_manager_error(code: isize, url: Id) -> Id {
    let error_class = runtime::class_named("NSError");
    let domain = string::hand_out(KEY_FONT_MANAGER_ERROR_DOMAIN);
    let user_info = if url != 0 {
        let urls = collections::array_autoreleased(&[url]);
        collections::dictionary_from(&[(string::hand_out(KEY_FONT_MANAGER_ERROR_URLS), urls)])
    } else {
        0
    };
    let error = runtime::send(
        error_class,
        "errorWithDomain:code:userInfo:",
        &[domain, code as usize, user_info],
    );
    // The error holds the dictionary now.
    counted::release(user_info);
    retained_copy(error)
}

extern "C" fn collection_get_type_id() -> usize {
    ensure_collection_class().1
}

extern "C" fn collection_create_from_available(options: Id) -> Id {
    let descriptors = available_descriptors();
    let remove_duplicates = dictionary_bool(options, KEY_COLLECTION_REMOVE_DUPLICATES).unwrap_or(false);
    let (class, _) = ensure_collection_class();
    make_counted_object(
        class,
        CollectionState {
            descriptors,
            remove_duplicates,
        },
    )
}

extern "C" fn collection_create_with_descriptors(query_descriptors: Id, options: Id) -> Id {
    let mut descriptors = Vec::new();
    if query_descriptors != 0 && collections::is_array(query_descriptors) {
        for item in collections::array_items(query_descriptors) {
            if descriptor_state(item).is_some() {
                counted::retain(item);
                descriptors.push(item);
            }
        }
    }
    let remove_duplicates = dictionary_bool(options, KEY_COLLECTION_REMOVE_DUPLICATES).unwrap_or(false);
    let (class, _) = ensure_collection_class();
    make_counted_object(
        class,
        CollectionState {
            descriptors,
            remove_duplicates,
        },
    )
}

extern "C" fn collection_create_copy_with_descriptors(original: Id, query_descriptors: Id, options: Id) -> Id {
    let (class, _) = ensure_collection_class();
    let mut descriptors = Vec::new();
    let mut remove_duplicates = dictionary_bool(options, KEY_COLLECTION_REMOVE_DUPLICATES).unwrap_or(false);
    if let Some(state) = object_state::<CollectionState>(original, class) {
        remove_duplicates =
            dictionary_bool(options, KEY_COLLECTION_REMOVE_DUPLICATES).unwrap_or(state.remove_duplicates);
        for &item in &state.descriptors {
            counted::retain(item);
            descriptors.push(item);
        }
    }
    if query_descriptors != 0 && collections::is_array(query_descriptors) {
        for item in collections::array_items(query_descriptors) {
            if descriptor_state(item).is_some() {
                counted::retain(item);
                descriptors.push(item);
            }
        }
    }
    make_counted_object(
        class,
        CollectionState {
            descriptors,
            remove_duplicates,
        },
    )
}

extern "C" fn collection_create_matching_descriptors(collection: Id) -> Id {
    let (class, _) = ensure_collection_class();
    let Some(state) = object_state::<CollectionState>(collection, class) else {
        return 0;
    };
    let mut results = Vec::new();
    let mut seen_names = HashSet::new();
    for &descriptor in &state.descriptors {
        if state.remove_duplicates {
            let name = descriptor_state(descriptor)
                .and_then(|entry| dictionary_string(entry.attributes, KEY_FONT_NAME))
                .unwrap_or_default();
            if !name.is_empty() && !seen_names.insert(name) {
                continue;
            }
        }
        results.push(descriptor);
    }
    retained_copy(collections::array_from(&results))
}

extern "C" fn collection_create_matching_sorted(
    collection: Id,
    sort_callback: Option<SortDescriptorsCallback>,
    context_pointer: usize,
) -> Id {
    let array = collection_create_matching_descriptors(collection);
    if array == 0 {
        return 0;
    }
    let Some(callback) = sort_callback else {
        return array;
    };
    let mut items = collections::array_items(array);
    items.sort_by(|&first, &second| {
        let comparison = callback(first, second, context_pointer);
        if comparison < 0 {
            Ordering::Less
        } else if comparison > 0 {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    });
    counted::release(array);
    retained_copy(collections::array_from(&items))
}

extern "C" fn manager_register_url(font_url: Id, _scope: u32, out_error: *mut Id) -> bool {
    let Some(path) = file_url_path(font_url) else {
        if !out_error.is_null() {
            unsafe { *out_error = make_font_manager_error(ERROR_FILE_NOT_FOUND, font_url) };
        }
        return false;
    };
    let tag = format!("url:{path}");
    if is_custom_font_registered(&tag) {
        if !out_error.is_null() {
            unsafe { *out_error = make_font_manager_error(ERROR_ALREADY_REGISTERED, font_url) };
        }
        return false;
    }
    let Some(loaded) = load_face_from_path(&path) else {
        if !out_error.is_null() {
            unsafe { *out_error = make_font_manager_error(ERROR_FILE_NOT_FOUND, font_url) };
        }
        return false;
    };
    let stem = path.rsplit('/').next().unwrap_or(&path);
    if !register_custom_font(&tag, stem, loaded) {
        if !out_error.is_null() {
            unsafe { *out_error = make_font_manager_error(ERROR_ALREADY_REGISTERED, font_url) };
        }
        return false;
    }
    true
}

extern "C" fn manager_unregister_url(font_url: Id, _scope: u32, out_error: *mut Id) -> bool {
    let Some(path) = file_url_path(font_url) else {
        if !out_error.is_null() {
            unsafe { *out_error = make_font_manager_error(ERROR_NOT_REGISTERED, font_url) };
        }
        return false;
    };
    if !unregister_custom_font(&format!("url:{path}")) {
        if !out_error.is_null() {
            unsafe { *out_error = make_font_manager_error(ERROR_NOT_REGISTERED, font_url) };
        }
        return false;
    }
    true
}

/// The `key` of every font there is, each value once.
fn available_values(key: &str) -> Id {
    let mut seen = HashSet::new();
    let mut values = Vec::new();
    for descriptor in available_descriptors() {
        let value = descriptor_state(descriptor).and_then(|entry| dictionary_string(entry.attributes, key));
        values.extend(
            value
                .filter(|value| seen.insert(value.clone()))
                .map(|value| string::hand_out(&value)),
        );
        counted::release(descriptor);
    }
    retained_copy(collections::array_from(&values))
}

extern "C" fn manager_copy_families() -> Id {
    available_values(KEY_FONT_FAMILY_NAME)
}

extern "C" fn manager_copy_names() -> Id {
    available_values(KEY_FONT_NAME)
}

/// Describes a font file, and makes it findable by its name from now on.
fn describe_font(tag: &str, loaded: LoadedFace, url: Id) -> Id {
    let (name, family) = own_names(&loaded);
    if !is_custom_font_registered(tag) {
        register_custom_font(tag, &name, loaded);
    }
    let style = name_record(loaded, 17)
        .or_else(|| name_record(loaded, 2))
        .unwrap_or_else(|| "Regular".to_string());
    let traits = traits_of_face(&name, Some(loaded));
    let traits_table = counted::autorelease(traits_dictionary(&name, traits, Some(loaded)));
    let mut pairs = vec![
        (string::hand_out(KEY_FONT_NAME), string::hand_out(&name)),
        (string::hand_out(KEY_FONT_FAMILY_NAME), string::hand_out(&family)),
        (string::hand_out(KEY_FONT_STYLE_NAME), string::hand_out(&style)),
        (string::hand_out(KEY_FONT_TRAITS), traits_table),
    ];
    if url != 0 {
        pairs.push((string::hand_out(KEY_FONT_URL), url));
    }
    make_descriptor_from_pairs(&pairs)
}

extern "C" fn manager_descriptors_from_url(font_url: Id) -> Id {
    let path = file_url_path(font_url);
    let Some((path, loaded)) = path.and_then(|path| Some((path.clone(), load_face_from_path(&path)?))) else {
        return 0;
    };
    list_of_one(describe_font(&format!("described:{path}"), loaded, font_url))
}

extern "C" fn manager_descriptor_from_data(font_data: Id) -> Id {
    let bytes = (font_data != 0).then(|| data::bytes(font_data));
    let Some(loaded) = bytes.and_then(|bytes| load_face_from_bytes(&bytes)) else {
        return 0;
    };
    let (name, _) = own_names(&loaded);
    describe_font(&format!("described:{name}"), loaded, 0)
}

extern "C" fn manager_descriptors_from_data(font_data: Id) -> Id {
    match manager_descriptor_from_data(font_data) {
        0 => retained_copy(collections::array_from(&[])),
        descriptor => list_of_one(descriptor),
    }
}

/// A list that takes over its only item.
fn list_of_one(item: Id) -> Id {
    let list = retained_copy(collections::array_from(&[item]));
    counted::release(item);
    list
}

extern "C" fn manager_register_graphics_font(graphics_font: Id, out_error: *mut Id) -> bool {
    let Some(state) = graphics_font_state(graphics_font) else {
        if !out_error.is_null() {
            unsafe { *out_error = make_font_manager_error(ERROR_FILE_NOT_FOUND, 0) };
        }
        return false;
    };
    let Some(loaded) = state.loaded else {
        if !out_error.is_null() {
            unsafe { *out_error = make_font_manager_error(ERROR_FILE_NOT_FOUND, 0) };
        }
        return false;
    };
    if !register_custom_font(&format!("cgfont:{graphics_font:#x}"), &state.name, loaded) {
        if !out_error.is_null() {
            unsafe { *out_error = make_font_manager_error(ERROR_ALREADY_REGISTERED, 0) };
        }
        return false;
    }
    true
}

extern "C" fn manager_unregister_graphics_font(graphics_font: Id, out_error: *mut Id) -> bool {
    if !unregister_custom_font(&format!("cgfont:{graphics_font:#x}")) {
        if !out_error.is_null() {
            unsafe { *out_error = make_font_manager_error(ERROR_NOT_REGISTERED, 0) };
        }
        return false;
    }
    true
}

extern "C" fn manager_register_urls(font_urls: Id, scope: u32, out_errors: *mut Id) -> bool {
    let urls = if font_urls != 0 && collections::is_array(font_urls) {
        collections::array_items(font_urls)
    } else {
        return true;
    };
    let mut errors = Vec::new();
    for url in urls {
        let mut single_error: Id = 0;
        if !manager_register_url(url, scope, &mut single_error) && single_error != 0 {
            errors.push(single_error);
        }
    }
    if errors.is_empty() {
        return true;
    }
    if !out_errors.is_null() {
        let array = collections::array_from(&errors);
        unsafe { *out_errors = retained_copy(array) };
    }
    for error in errors {
        counted::release(error);
    }
    false
}

extern "C" fn manager_unregister_urls(font_urls: Id, scope: u32, out_errors: *mut Id) -> bool {
    let urls = if font_urls != 0 && collections::is_array(font_urls) {
        collections::array_items(font_urls)
    } else {
        return true;
    };
    let mut errors = Vec::new();
    for url in urls {
        let mut single_error: Id = 0;
        if !manager_unregister_url(url, scope, &mut single_error) && single_error != 0 {
            errors.push(single_error);
        }
    }
    if errors.is_empty() {
        return true;
    }
    if !out_errors.is_null() {
        let array = collections::array_from(&errors);
        unsafe { *out_errors = retained_copy(array) };
    }
    for error in errors {
        counted::release(error);
    }
    false
}

/// Hands the block what went wrong (an empty list: nothing) and that this was all; a block may be left out.
fn tell_errors(block: usize, errors: Id) {
    let errors = if errors == 0 {
        collections::array_from(&[])
    } else {
        errors
    };
    done_blocks::tell_words(block, [errors, usize::from(true), 0], vec![errors]);
}

/// `CTFontManagerRegisterFontURLs(urls, scope, enabled, block)`.
extern "C" fn register_urls_and_tell(font_urls: Id, scope: u32, _enabled: bool, block: usize) {
    let mut errors = 0;
    manager_register_urls(font_urls, scope, &mut errors);
    tell_errors(block, errors);
}

extern "C" fn unregister_urls_and_tell(font_urls: Id, scope: u32, block: usize) {
    let mut errors = 0;
    manager_unregister_urls(font_urls, scope, &mut errors);
    tell_errors(block, errors);
}

/// `CTFontManagerRequestFonts(descriptors, block)`: the block gets the fonts that could not be had,
/// which are all of them, as only the player can add fonts to an iPhone.
extern "C" fn request_fonts(descriptors: Id, block: usize) {
    done_blocks::tell(block, &[descriptors]);
}
