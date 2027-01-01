//! Reading compiled Objective-C classes, categories, `+load` hooks, and protocols from Mach-O.
//!
//! Re-exported by `apple_objects::runtime` for `loader::load`, `loader::start_up`, `reflect`, and
//! framework protocol checks. Uses `crate::loader::Loaded` and `super` runtime tables.
//!
//! Main parts, in order: Mach-O layout constants and image/load statics, public image and
//! class-pair loaders (`read_class_pair`, `load_images`, `run_load_methods`, `game_method_names`),
//! protocol lookup and conformance helpers, and private section/class-realization helpers.

use std::sync::Mutex;

use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use crate::loader::Loaded;

use super::swift_classes::{note_our_swift, note_swift_set_up, renew_swift_mark};
use super::{
    class_protocols, compiled_methods, cstr, lock, read, sel, Class, ClassObject, ClassRec, Id, Imp, Init, Runtime, Sel,
};

const DATA_SEGMENTS: &[&str] = &["__DATA", "__DATA_CONST", "__DATA_DIRTY"];
const POINTER_BYTES: usize = 8;
const LIST_COUNT_OFFSET: usize = 4;
const LIST_HEADER_BYTES: usize = 8;
const CLASS_DATA_MASK: usize = !7;
const CLASS_FLAG_ROOT: u32 = 2;
const CLASS_RO_INSTANCE_START_OFFSET: usize = 4;
const CLASS_RO_INSTANCE_SIZE_OFFSET: usize = 8;
const CLASS_RO_NAME_OFFSET: usize = 24;
const CLASS_RO_METHODS_OFFSET: usize = 32;
const CLASS_RO_PROTOCOLS_OFFSET: usize = 40;
const CLASS_RO_IVARS_OFFSET: usize = 48;
/// The field `SWIFT_HEAPOBJECT_NON_OBJC_MEMBERS` declares in the open-source Swift runtime.
const SWIFT_COUNT_FIELD: &str = "refCounts";
const IVAR_ALIGNMENT_OFFSET: usize = 24;
const METACLASS_INSTANCE_SIZE: usize = 40;
const PROTOCOL_NAME_OFFSET: usize = 8;
const PROTOCOL_INCLUDED_OFFSET: usize = 16;
const PROTOCOL_MAX_DEPTH: usize = 16;
const CATEGORY_CLASS_OFFSET: usize = 8;
const CATEGORY_INSTANCE_METHODS_OFFSET: usize = 16;
const CATEGORY_CLASS_METHODS_OFFSET: usize = 24;
const CATEGORY_PROTOCOLS_OFFSET: usize = 32;
const CATEGORY_PROPERTIES_OFFSET: usize = 40;
const CATEGORY_CLASS_PROPERTIES_OFFSET: usize = 48;
/// The image info record is { u32 version; u32 flags }.
const IMAGE_INFO_BYTES: u64 = 8;
const IMAGE_INFO_FLAGS_OFFSET: u64 = 4;
/// The flag saying that this program's categories have the class-properties field.
const IMAGE_HAS_CATEGORY_CLASS_PROPERTIES: u32 = 1 << 6;

/// The game's classes, file by file, in the order their class lists give them.
static IMAGE_CLASSES: Mutex<Vec<Class>> = Mutex::new(Vec::new());
/// +load calls not made yet: (file number, class, code, name).
static LOAD_CALLS: Mutex<Vec<(usize, Class, Imp, String)>> = Mutex::new(Vec::new());

/// Each game class's own +load (categories may add another one).
static BASE_LOAD: Mutex<Option<HashMap<Class, Imp>>> = Mutex::new(None);

/// objc_readClassPair: takes in one class laid out the way the compiler
/// writes it. Gives 0 if its parent is unknown (and it is not a root class).
pub fn read_class_pair(class: Class) -> Class {
    let mut runtime = lock();
    if runtime.classes.contains_key(&class) {
        return class;
    }
    let (superclass, root) = unsafe {
        let object = &*(class as *const ClassObject);
        (
            object.superclass,
            read::<u32>(object.data & CLASS_DATA_MASK) & CLASS_FLAG_ROOT != 0,
        )
    };
    let parent_ok = match superclass {
        0 => root,
        _ => runtime
            .classes
            .get(&superclass)
            .map(|record| !record.meta)
            .unwrap_or(false),
    };
    if !parent_ok {
        crate::log!("objc_readClassPair: class at {class:#x} has an unknown parent {superclass:#x}");
        return 0;
    }
    match realize(&mut runtime, class, &HashSet::default()) {
        Ok(()) => class,
        Err(error) => {
            crate::log!("objc_readClassPair: {error}");
            0
        }
    }
}

pub(super) fn record_image_class(class: Class) {
    let mut list = IMAGE_CLASSES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !list.contains(&class) {
        list.push(class);
    }
}

pub fn image_classes() -> Vec<Class> {
    IMAGE_CLASSES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// Takes in the classes, categories and protocols of newly mapped files, given in
/// load order (a class may inherit from one in another of them).
pub fn load_images(files: &[&Loaded]) -> Result<(), String> {
    let mut runtime = lock();
    if files.iter().any(|file| crate::loader::is_our_swift(file)) {
        note_our_swift();
    }
    for file in files {
        // Selector references: make every name point at one shared selector.
        for cell in section_words(file, DATA_SEGMENTS, "__objc_selrefs") {
            unsafe {
                let name = cstr(read::<usize>(cell));
                let selector = runtime.sel(&name);
                std::ptr::write_unaligned(cell as *mut usize, selector);
            }
        }
        // Protocols: set `isa` to the Objective-C `Protocol` class and unify duplicates by name.
        let protocol_class = runtime.by_name.get("Protocol").copied().unwrap_or(0);
        for cell in section_words(file, DATA_SEGMENTS, "__objc_protolist") {
            unsafe {
                let protocol = read::<usize>(cell);
                if protocol == 0 {
                    continue;
                }
                if protocol_class != 0 && read::<usize>(protocol) == 0 {
                    std::ptr::write_unaligned(protocol as *mut usize, protocol_class);
                }
                let name = cstr(read::<usize>(protocol + PROTOCOL_NAME_OFFSET));
                runtime.protocols.entry(name).or_insert(protocol);
            }
        }
        for cell in section_words(file, DATA_SEGMENTS, "__objc_protorefs") {
            unsafe {
                let protocol = read::<usize>(cell);
                if protocol == 0 {
                    continue;
                }
                let name = cstr(read::<usize>(protocol + PROTOCOL_NAME_OFFSET));
                if let Some(&canonical) = runtime.protocols.get(&name) {
                    if protocol_class != 0 && read::<usize>(canonical) == 0 {
                        std::ptr::write_unaligned(canonical as *mut usize, protocol_class);
                    }
                    std::ptr::write_unaligned(cell as *mut usize, canonical);
                } else {
                    if protocol_class != 0 && read::<usize>(protocol) == 0 {
                        std::ptr::write_unaligned(protocol as *mut usize, protocol_class);
                    }
                    runtime.protocols.insert(name, protocol);
                }
            }
        }
    }
    // Classes, parents first.
    let class_cells: Vec<(usize, usize)> = files
        .iter()
        .flat_map(|file| {
            section_words(file, DATA_SEGMENTS, "__objc_classlist")
                .into_iter()
                .map(|cell| (file.number, cell))
        })
        .collect();
    let game_classes: HashSet<Class> = class_cells
        .iter()
        .map(|&(_, cell)| unsafe { read::<usize>(cell) })
        .collect();
    for &(number, cell) in &class_cells {
        let class = unsafe { read::<usize>(cell) };
        if let Err(error) = realize(&mut runtime, class, &game_classes) {
            // A program with a broken class can't run; a library's is left out.
            if number == 0 {
                return Err(error);
            }
            crate::log!("{error}");
        }
    }
    IMAGE_CLASSES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .extend(
            class_cells
                .iter()
                .map(|&(_, cell)| unsafe { read::<usize>(cell) })
                .filter(|class| runtime.classes.contains_key(class)),
        );
    // A library's categories first, so those of the files using it win over them.
    for file in crate::loader::images::dependency_order(files) {
        add_categories(&mut runtime, file);
    }
    let classes: Vec<Class> = game_classes.iter().copied().collect();
    let skipped = runtime.skip_ad_services(&classes);
    let waiting = LOAD_CALLS.lock().unwrap().len();
    for file in files {
        queue_load_methods(&mut runtime, file, &skipped);
    }
    crate::log!(
        "Objective-C: {} game classes ({} of ad services, skipped), {} selectors, {} protocols, {} +load calls",
        game_classes.len(),
        skipped.len(),
        runtime.selectors.len(),
        runtime.protocols.len(),
        LOAD_CALLS.lock().unwrap().len() - waiting
    );
    Ok(())
}

/// Makes the +load calls of file `number`.
pub fn run_load_methods(number: usize) {
    let calls: Vec<_> = {
        let mut waiting = LOAD_CALLS.lock().unwrap();
        let (now, later) = waiting.drain(..).partition(|call| call.0 == number);
        *waiting = later;
        now
    };
    let load = sel("load");
    for (_, class, implementation, name) in calls {
        crate::log!("+load {name}");
        let load_method: extern "C" fn(Id, Sel) -> Id = unsafe { std::mem::transmute(implementation) };
        load_method(class, load);
    }
}

/// "-[Class selector]" for each method the game's own classes define, by address.
pub fn game_method_names() -> Vec<(usize, String)> {
    let runtime = lock();
    let mut output = Vec::new();
    for record in runtime.classes.values().filter(|record| record.from_game) {
        let sign = if record.meta { '+' } else { '-' };
        for (&selector, &implementation) in &record.methods {
            output.push((
                implementation,
                format!("{sign}[{} {}]", record.name, runtime.sel_name(selector)),
            ));
        }
    }
    output.sort();
    output
}

pub fn protocol_named(name: &str) -> usize {
    lock().protocols.get(name).copied().unwrap_or(0)
}

/// The protocol a program asks for by name: one some file has, or any of Apple's.
pub fn protocol_or_apples(name: &str) -> usize {
    match protocol_named(name) {
        0 if class_protocols::is_apple_protocol(name) => crate::apple::shared::object::register_empty_protocol(name),
        protocol => protocol,
    }
}

/// Cached address of the Objective-C `Protocol` class so `register_protocol` avoids map lookups.
static PROTOCOL_CLASS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn cached_protocol_class(runtime: &Runtime) -> Class {
    let cached = PROTOCOL_CLASS.load(std::sync::atomic::Ordering::Relaxed);
    if cached != 0 {
        return cached;
    }
    let found = runtime.by_name.get("Protocol").copied().unwrap_or(0);
    if found != 0 {
        PROTOCOL_CLASS.store(found, std::sync::atomic::Ordering::Relaxed);
    }
    found
}

/// Makes `protocol` (a protocol_t) known by its name, unless one of that
/// name is known already; the one kept.
pub fn register_protocol(name: &str, protocol: usize) -> usize {
    let mut state = lock();
    let protocol_class = cached_protocol_class(&state);
    if protocol != 0 && protocol_class != 0 && unsafe { read::<usize>(protocol) } == 0 {
        unsafe { std::ptr::write_unaligned(protocol as *mut usize, protocol_class) };
    }
    *state.protocols.entry(name.to_string()).or_insert(protocol)
}

/// Adds protocols to the ones `class` adopts (a protocol already there is not repeated).
pub fn add_protocols(class: Class, protocols: &[usize]) {
    let mut runtime = lock();
    if let Some(record) = runtime.classes.get_mut(&class) {
        for &protocol in protocols {
            if protocol != 0 && !record.protocols.contains(&protocol) {
                record.protocols.push(protocol);
            }
        }
    }
}

/// Whether `class` or one of its parents follows `protocol`, as `conformsToProtocol:` tells.
pub fn conforms(class: Class, protocol: usize) -> bool {
    if protocol == 0 {
        return false;
    }
    let runtime = lock();
    let target = unsafe { cstr(read::<usize>(protocol + PROTOCOL_NAME_OFFSET)) };
    let mut current = class;
    while let Some(record) = runtime.classes.get(&current) {
        if declares(record, &target) {
            return true;
        }
        current = record.superclass;
    }
    false
}

/// Whether `class` itself says it follows `protocol`, as `class_conformsToProtocol` tells: what
/// its parents follow doesn't count. Firebase replaces a method once per class found this way.
pub fn conforms_itself(class: Class, protocol: usize) -> bool {
    if protocol == 0 {
        return false;
    }
    let target = unsafe { cstr(read::<usize>(protocol + PROTOCOL_NAME_OFFSET)) };
    lock()
        .classes
        .get(&class)
        .is_some_and(|record| declares(record, &target))
}

fn declares(record: &super::ClassRec, protocol: &str) -> bool {
    record
        .protocols
        .iter()
        .any(|&adopted| protocol_matches(adopted, protocol, 0))
        || (!record.meta && class_protocols::built_in_follows(&record.name, protocol))
}

pub fn protocol_matches(protocol: usize, target: &str, depth: usize) -> bool {
    if protocol == 0 || depth > PROTOCOL_MAX_DEPTH {
        return false;
    }
    unsafe {
        if cstr(read::<usize>(protocol + PROTOCOL_NAME_OFFSET)) == target {
            return true;
        }
        protocol_list(read::<usize>(protocol + PROTOCOL_INCLUDED_OFFSET))
            .into_iter()
            .any(|adopted| protocol_matches(adopted, target, depth + 1))
    }
}

fn section_words(loaded: &Loaded, segment_names: &[&str], name: &str) -> Vec<usize> {
    let mut output = Vec::new();
    for segment in segment_names {
        if let Some(section) = loaded.image.section(segment, name) {
            let start = section.address.wrapping_add(loaded.slide) as usize;
            for index in 0..(section.size as usize / POINTER_BYTES) {
                output.push(start + index * POINTER_BYTES);
            }
        }
    }
    output
}

/// Categories add methods, protocols, and properties to existing classes (ours or the game's).
fn add_categories(runtime: &mut Runtime, file: &Loaded) {
    let class_properties_listed = has_category_class_properties(file);
    for cell in section_words(file, DATA_SEGMENTS, "__objc_catlist") {
        unsafe {
            let category = read::<usize>(cell);
            let class = read::<usize>(category + CATEGORY_CLASS_OFFSET);
            if !runtime.classes.contains_key(&class) {
                crate::log!(
                    "category {} is for an unknown class {class:#x}",
                    cstr(read::<usize>(category))
                );
                continue;
            }
            let meta = runtime.classes[&class].partner;
            let instance_methods = read::<usize>(category + CATEGORY_INSTANCE_METHODS_OFFSET);
            add_category_methods(runtime, class, instance_methods);
            let class_methods = read::<usize>(category + CATEGORY_CLASS_METHODS_OFFSET);
            add_category_methods(runtime, meta, class_methods);
            let protocols = protocol_list(read::<usize>(category + CATEGORY_PROTOCOLS_OFFSET));
            runtime.classes.get_mut(&class).unwrap().protocols.extend(protocols);
            let properties = read::<usize>(category + CATEGORY_PROPERTIES_OFFSET);
            crate::apple_objects::reflect::add_category_properties(class, properties);
            if class_properties_listed {
                let properties = read::<usize>(category + CATEGORY_CLASS_PROPERTIES_OFFSET);
                crate::apple_objects::reflect::add_category_properties(meta, properties);
            }
        }
    }
}

/// Lists the +load methods a file asks for: classes (parents first), then categories.
/// Those of the `skipped` classes are left out.
fn queue_load_methods(runtime: &mut Runtime, file: &Loaded, skipped: &HashSet<Class>) {
    let load = runtime.sel("load");
    let mut order: Vec<Class> = Vec::new();
    for cell in section_words(file, DATA_SEGMENTS, "__objc_nlclslist") {
        let class = unsafe { read::<usize>(cell) };
        let mut chain = Vec::new();
        let mut current = class;
        // Parents in other files have theirs called with their own file.
        while current >= file.start
            && current < file.end
            && runtime
                .classes
                .get(&current)
                .map(|record| record.from_game)
                .unwrap_or(false)
        {
            chain.push(current);
            current = runtime.classes[&current].superclass;
        }
        for entry in chain.into_iter().rev() {
            if !order.contains(&entry) && !skipped.contains(&entry) {
                order.push(entry);
            }
        }
    }
    let mut calls = LOAD_CALLS.lock().unwrap();
    let base_load = BASE_LOAD.lock().unwrap().clone().unwrap_or_default();
    for class in order {
        if let Some(&implementation) = base_load.get(&class) {
            calls.push((file.number, class, implementation, runtime.classes[&class].name.clone()));
        }
    }
    for cell in section_words(file, DATA_SEGMENTS, "__objc_nlcatlist") {
        unsafe {
            let category = read::<usize>(cell);
            let class = read::<usize>(category + CATEGORY_CLASS_OFFSET);
            // A category of a missing class (a weak import left 0) is not loaded at all.
            if !runtime.classes.contains_key(&class) || skipped.contains(&class) {
                continue;
            }
            for (selector, implementation, _) in
                method_list(runtime, read::<usize>(category + CATEGORY_CLASS_METHODS_OFFSET))
            {
                if selector == load {
                    let name = format!("category {}", cstr(read::<usize>(category)));
                    calls.push((file.number, class, implementation, name));
                }
            }
        }
    }
}

/// Each method of a compiled method list: its selector, code, and type string.
pub(super) unsafe fn method_list(runtime: &mut Runtime, list: usize) -> Vec<(Sel, Imp, usize)> {
    compiled_methods(list)
        .into_iter()
        .map(|method| (runtime.sel(&cstr(method.name)), method.implementation, method.types))
        .collect()
}

/// Adds a category's methods to `class`. They replace the class's own, type strings too.
unsafe fn add_category_methods(runtime: &mut Runtime, class: Class, list: usize) {
    for (selector, implementation, types) in method_list(runtime, list) {
        runtime.add_game_method(class, selector, implementation);
        runtime.declare_category_types(class, selector, types);
    }
}

/// Whether the program says its categories carry class properties (older ones end before them).
fn has_category_class_properties(loaded: &Loaded) -> bool {
    DATA_SEGMENTS
        .iter()
        .find_map(|segment| loaded.image.section(segment, "__objc_imageinfo"))
        .filter(|section| section.size >= IMAGE_INFO_BYTES)
        .is_some_and(|section| {
            let flags = section.address.wrapping_add(loaded.slide) + IMAGE_INFO_FLAGS_OFFSET;
            unsafe { read::<u32>(flags as usize) & IMAGE_HAS_CATEGORY_CLASS_PROPERTIES != 0 }
        })
}

pub(super) unsafe fn protocol_list(list: usize) -> Vec<usize> {
    if list == 0 {
        return Vec::new();
    }
    let count = read::<u64>(list) as usize;
    (0..count)
        .map(|i| read::<usize>(list + LIST_HEADER_BYTES + i * POINTER_BYTES))
        .collect()
}

/// Whether a class's first field is the reference count of Swift's own objects.
///
/// Swift's collection base classes (`__SwiftNativeNSSetBase` and the like) are such. The Swift
/// library is compiled with that count at byte 8 and its fields right after it, so they can't
/// move for a parent of ours that is bigger than Apple's. They never use the parent's storage.
pub(super) unsafe fn begins_with_swift_count(read_only: usize) -> bool {
    let ivars = read::<usize>(read_only + CLASS_RO_IVARS_OFFSET);
    if ivars == 0 || read::<u32>(ivars + LIST_COUNT_OFFSET) == 0 {
        return false;
    }
    let name = read::<usize>(ivars + LIST_HEADER_BYTES + POINTER_BYTES);
    name != 0 && cstr(name) == SWIFT_COUNT_FIELD
}

/// Computes the smallest slide that keeps every named ivar aligned.
unsafe fn ivar_slide(read_only: usize, gap: usize) -> usize {
    let alignment = ivar_entries(read_only)
        .filter(|&entry| read::<usize>(entry) != 0)
        .map(|entry| match read::<u32>(entry + IVAR_ALIGNMENT_OFFSET) {
            u32::MAX => POINTER_BYTES,
            shift => 1u32.checked_shl(shift).unwrap_or(1) as usize,
        })
        .max()
        .unwrap_or(1);
    gap.div_ceil(alignment) * alignment
}

unsafe fn ivar_entries(read_only: usize) -> impl Iterator<Item = usize> {
    let ivars = read::<usize>(read_only + CLASS_RO_IVARS_OFFSET);
    let (entry_size, count) = if ivars == 0 {
        (0, 0)
    } else {
        (
            read::<u32>(ivars) as usize,
            read::<u32>(ivars + LIST_COUNT_OFFSET) as usize,
        )
    };
    (0..count).map(move |index| ivars + LIST_HEADER_BYTES + index * entry_size)
}

/// Slides a class's compiled ivar offset cells up past a bigger parent and returns by how much.
///
/// The new start and size go into the class's fixed part, as Apple's runtime writes them: Swift
/// lays out a class whose fields it only knows at run time from the start that stands there.
pub(super) unsafe fn slide_ivars(read_only: usize, gap: usize) -> usize {
    let delta = ivar_slide(read_only, gap);
    for entry in ivar_entries(read_only) {
        let offset_cell = read::<usize>(entry);
        if offset_cell != 0 {
            let value = read::<u32>(offset_cell);
            std::ptr::write_unaligned(offset_cell as *mut u32, value + delta as u32);
        }
    }
    for part in [CLASS_RO_INSTANCE_START_OFFSET, CLASS_RO_INSTANCE_SIZE_OFFSET] {
        let value = read::<u32>(read_only + part);
        std::ptr::write_unaligned((read_only + part) as *mut u32, value + delta as u32);
    }
    delta
}

fn realize(runtime: &mut Runtime, class: Class, game_classes: &HashSet<Class>) -> Result<(), String> {
    if runtime.classes.contains_key(&class) {
        return Ok(());
    }
    unsafe {
        renew_swift_mark(class);
        let object = &*(class as *const ClassObject);
        let superclass = object.superclass;
        if superclass != 0 && !runtime.classes.contains_key(&superclass) {
            if game_classes.contains(&superclass) {
                realize(runtime, superclass, game_classes)?;
            } else {
                return Err(format!("class at {class:#x} has an unknown parent {superclass:#x}"));
            }
        }
        let read_only = object.data & CLASS_DATA_MASK;
        let meta = object.isa;
        let meta_read_only = (*(meta as *const ClassObject)).data & CLASS_DATA_MASK;
        let name = cstr(read::<usize>(read_only + CLASS_RO_NAME_OFFSET));
        let instance_start = read::<u32>(read_only + CLASS_RO_INSTANCE_START_OFFSET) as usize;
        let mut instance_size = read::<u32>(read_only + CLASS_RO_INSTANCE_SIZE_OFFSET) as usize;
        let super_size = runtime
            .classes
            .get(&superclass)
            .map(|record| record.instance_size)
            .unwrap_or(0);
        if superclass != 0 && super_size > instance_start && !begins_with_swift_count(read_only) {
            // Our parent class is bigger than the game expected: move the
            // game's fields up, as Apple's runtime does.
            let delta = slide_ivars(read_only, super_size - instance_start);
            crate::log!("class {name}: fields moved up by {delta} bytes for a bigger parent");
            instance_size += delta;
        }
        let own_methods = |runtime: &mut Runtime, read_only: usize| -> Vec<(Sel, Imp)> {
            let list = read::<usize>(read_only + CLASS_RO_METHODS_OFFSET);
            let methods = method_list(runtime, list).into_iter();
            methods
                .map(|(selector, implementation, _)| (selector, implementation))
                .collect()
        };
        let methods = own_methods(runtime, read_only);
        let class_methods = own_methods(runtime, meta_read_only);
        let load = runtime.sel("load");
        if let Some(&(_, implementation)) = class_methods.iter().find(|(selector, _)| *selector == load) {
            BASE_LOAD
                .lock()
                .unwrap()
                .get_or_insert_with(HashMap::default)
                .insert(class, implementation);
        }
        note_swift_set_up(class, read_only);
        let protocols = protocol_list(read::<usize>(read_only + CLASS_RO_PROTOCOLS_OFFSET));
        let meta_super = (*(meta as *const ClassObject)).superclass;
        // A root metaclass's parent is its own class, recorded just below.
        if meta_super != 0 && meta_super != class && !runtime.classes.contains_key(&meta_super) {
            return Err(format!("metaclass of {name} has an unknown parent {meta_super:#x}"));
        }
        runtime.classes.insert(
            class,
            ClassRec {
                name: name.clone(),
                superclass,
                meta: false,
                partner: meta,
                methods: methods.into_iter().collect(),
                instance_size,
                protocols,
                from_game: true,
                placeholder: false,
                init: Init::No,
                constructs: None,
            },
        );
        runtime.classes.insert(
            meta,
            ClassRec {
                name: name.clone(),
                superclass: meta_super,
                meta: true,
                partner: class,
                methods: class_methods.into_iter().collect(),
                instance_size: METACLASS_INSTANCE_SIZE,
                protocols: Vec::new(),
                from_game: true,
                placeholder: false,
                init: Init::No,
                constructs: None,
            },
        );
        runtime.note_counting(class);
        runtime.note_counting(meta);
        // Swift names some of its classes only when somebody asks.
        if name.is_empty() {
            return Ok(());
        }
        let taken = runtime
            .by_name
            .get(&name)
            .and_then(|existing| runtime.classes.get(existing))
            .is_some_and(|record| record.from_game);
        if taken {
            crate::log!("class {name} is in two of the game's files; the first one keeps the name");
        } else if let Some(old) = runtime.by_name.insert(name.clone(), class) {
            crate::log!("class {name} from the game replaces our own version ({old:#x})");
        }
    }
    Ok(())
}
