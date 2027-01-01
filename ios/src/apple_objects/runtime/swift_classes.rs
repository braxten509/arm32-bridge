//! Realizing Swift-defined Objective-C classes dynamically into the Objective-C runtime tables.
//!
//! Used by `apple_objects::swift_bridge` (for `_objc_realizeClassFromSwift`), re-exported from
//! `super`. Uses `super` runtime tables and `super::loading` metadata readers (`method_list`,
//! `protocol_list`, `slide_ivars`, `begins_with_swift_count`, `record_image_class`) and
//! `crate::loader::images`.
//!
//! Main parts, in order: Mach-O class metadata constants, a class's Swift mark, public
//! `swift_class_named` and `realize_swift_class`, Swift's own set-up of
//! a class, classes found at their first message, the
//! recursive realization and stub-merging helpers, and moving a class under another parent.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use rustc_hash::FxHashMap as HashMap;

use super::loading::{begins_with_swift_count, method_list, protocol_list, record_image_class, slide_ivars};
use super::{cstr, lock, read, Class, ClassObject, ClassRec, Imp, Init, Runtime, Sel};
use crate::apple_system::threads::lasting::Lasting;
use crate::loader::images;

const MAX_SUPERCLASS_DEPTH: usize = 256;
const CLASS_DATA_MASK: usize = !7;
/// The flag (in the first word of a class's fixed part) that says it is a metaclass.
const CLASS_RO_META: u32 = 1;
/// The flag that says a function of Swift's lays out the class before its first use, and where that function is.
const CLASS_RO_HAS_SWIFT_SET_UP: u32 = 1 << 6;
const CLASS_RO_SWIFT_SET_UP_OFFSET: usize = 72;
const CLASS_RO_INSTANCE_START_OFFSET: usize = 4;
const CLASS_RO_INSTANCE_SIZE_OFFSET: usize = 8;
const CLASS_RO_NAME_OFFSET: usize = 24;
const CLASS_RO_METHODS_OFFSET: usize = 32;
const CLASS_RO_PROTOCOLS_OFFSET: usize = 40;
const MIN_CLASS_INSTANCE_SIZE: usize = 8;
const METACLASS_INSTANCE_SIZE: usize = 40;
/// The two marks a Swift class can carry in the low bits of its data word.
const OLD_SWIFT_MARK: usize = 1;
const SWIFT_MARK: usize = 2;
/// Where Swift's own flags of a class begin, just behind the Objective-C part.
const SWIFT_FLAGS_OFFSET: usize = size_of::<ClassObject>();
/// The Swift flag of a class made before Swift 5.
const MADE_BEFORE_SWIFT_5: u32 = 1;

/// Whether the game runs on our own build of Swift's main library.
static OUR_SWIFT: AtomicBool = AtomicBool::new(false);

/// Notes that the game runs on our own build of Swift's main library.
pub(super) fn note_our_swift() {
    OUR_SWIFT.store(true, Ordering::Release);
}

/// Gives a class made by Swift 5 for older iPhones the mark today's Swift looks for.
///
/// Such a class carries the old mark, and Apple's open-source runtime changes it while loading.
/// A game that brings its own old Swift library keeps the old mark.
pub(super) unsafe fn renew_swift_mark(class: Class) {
    let object = class as *mut ClassObject;
    let data = (*object).data;
    if OUR_SWIFT.load(Ordering::Acquire)
        && data & (OLD_SWIFT_MARK | SWIFT_MARK) == OLD_SWIFT_MARK
        && read::<u32>(class + SWIFT_FLAGS_OFFSET) & MADE_BEFORE_SWIFT_5 == 0
    {
        (*object).data = data ^ (OLD_SWIFT_MARK | SWIFT_MARK);
    }
}

/// The Swift class `name`, whatever part of the program (Swift calls them modules) it is in; 0 for none.
pub fn swift_class_named(name: &str) -> Class {
    let ending = format!("{}{name}", name.len());
    let runtime = lock();
    let found = runtime.by_name.iter().find(|(full, _)| {
        let module = full.strip_prefix("_TtC").and_then(|rest| rest.strip_suffix(&ending));
        module.is_some_and(|module| {
            let own = module.trim_start_matches(|letter: char| letter.is_ascii_digit());
            module[..module.len() - own.len()].parse() == Ok(own.len())
        })
    });
    found.map_or(0, |(_, &class)| class)
}

/// Realizes a Swift-defined Objective-C class and any unrealized Swift superclasses into the
/// runtime tables, merging methods and protocols from `previously` when replacing a stub class.
pub fn realize_swift_class(class: Class, previously: Class) -> Class {
    if class == 0 {
        return 0;
    }
    let mut runtime = lock();
    if let Err(error) = realize_swift_inner(&mut runtime, class, previously, 0) {
        crate::log!("_objc_realizeClassFromSwift: {error}");
    }
    class
}

/// Classes of loaded files that Swift still has to lay out, each with the function that does.
static WAITING: Mutex<Option<HashMap<Class, usize>>> = Mutex::new(None);

/// Classes each thread is laying out now: Swift's function comes back here for them.
static BEING_SET_UP: Lasting<RefCell<Vec<Class>>> = Lasting::new();

fn waiting() -> MutexGuard<'static, Option<HashMap<Class, usize>>> {
    WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Notes a class of a loaded file whose fields Swift lays out at its first use.
///
/// That is so when a field's size is only known while running, as with a type of another library.
pub(super) unsafe fn note_swift_set_up(class: Class, read_only: usize) {
    if read::<u32>(read_only) & CLASS_RO_HAS_SWIFT_SET_UP == 0 {
        return;
    }
    let function = read::<usize>(read_only + CLASS_RO_SWIFT_SET_UP_OFFSET);
    if function != 0 {
        waiting().get_or_insert_with(HashMap::default).insert(class, function);
    }
}

/// Has Swift lay out a class and its parents, parents first, if that is still to be done.
///
/// Until then the places of its fields read 0, and the first field written would overwrite the
/// object's own class. Must be called without the runtime's lock, as Swift's function comes back to it.
pub(in crate::apple_objects) fn set_up_swift_class(class: Class) {
    if class == 0 || waiting().as_ref().is_none_or(HashMap::is_empty) {
        return;
    }
    let mut chain = Vec::new();
    {
        let runtime = lock();
        let mut current = class;
        while let Some(record) = runtime.classes.get(&current) {
            chain.push(current);
            current = record.superclass;
        }
    }
    for entry in chain.into_iter().rev() {
        let function = waiting().as_ref().and_then(|classes| classes.get(&entry).copied());
        let Some(function) = function else { continue };
        if BEING_SET_UP.with(|classes| classes.borrow().contains(&entry)) {
            continue;
        }
        BEING_SET_UP.with(|classes| classes.borrow_mut().push(entry));
        // SAFETY: `Class (*)(Class, void *)`, the shape the class's file promises with the flag.
        let set_up: extern "C" fn(Class, usize) -> Class = unsafe { std::mem::transmute(function) };
        set_up(entry, 0);
        BEING_SET_UP.with(|classes| classes.borrow_mut().retain(|&class| class != entry));
        // Only now: another thread that comes meanwhile asks Swift too, which makes it wait.
        if let Some(classes) = waiting().as_mut() {
            classes.remove(&entry);
        }
    }
}

/// Registers the class behind `receiver` (a class, or an object of one) at its first message.
///
/// Swift's compiler makes some classes that no list of a file names, such as the ready-made
/// copies of a generic class. Says whether there was such a class.
pub(super) fn realize_at_first_message(receiver: usize) -> bool {
    let in_some_file = |address: usize| {
        let last = address.saturating_add(size_of::<ClassObject>() - 1);
        address.is_multiple_of(align_of::<usize>())
            && images::image_containing(address).is_some_and(|file| last < file.end)
    };
    let mut runtime = lock();
    let isa = runtime.class_of(receiver);
    if runtime.classes.contains_key(&isa) || !in_some_file(isa) {
        return false;
    }
    let read_only = unsafe { (*(isa as *const ClassObject)).data } & CLASS_DATA_MASK;
    if !in_some_file(read_only) {
        return false;
    }
    let is_meta = unsafe { read::<u32>(read_only) } & CLASS_RO_META != 0;
    let class = if is_meta { receiver } else { isa };
    in_some_file(class) && realize_swift_inner(&mut runtime, class, 0, 0).is_ok() && runtime.classes.contains_key(&isa)
}

fn realize_swift_inner(runtime: &mut Runtime, class: Class, previously: Class, depth: usize) -> Result<(), String> {
    if depth >= MAX_SUPERCLASS_DEPTH {
        return Err(format!("class at {class:#x} exceeded superclass depth"));
    }
    unsafe {
        renew_swift_mark(class);
        let object = &*(class as *const ClassObject);
        let superclass = object.superclass;
        let meta = object.isa;
        let read_only = object.data & CLASS_DATA_MASK;
        if meta == 0 || read_only == 0 {
            return Err(format!("swift class at {class:#x} is missing metaclass or metadata"));
        }
        if superclass != 0 && !runtime.classes.contains_key(&superclass) {
            realize_swift_inner(runtime, superclass, 0, depth + 1)?;
        }
        let meta_read_only = (*(meta as *const ClassObject)).data & CLASS_DATA_MASK;
        let name_pointer = read::<usize>(read_only + CLASS_RO_NAME_OFFSET);
        let name = if name_pointer != 0 {
            cstr(name_pointer)
        } else {
            String::new()
        };
        let instance_start = read::<u32>(read_only + CLASS_RO_INSTANCE_START_OFFSET) as usize;
        let mut instance_size = read::<u32>(read_only + CLASS_RO_INSTANCE_SIZE_OFFSET) as usize;
        let already_realized = runtime.classes.contains_key(&class);
        let super_size = runtime
            .classes
            .get(&superclass)
            .map(|record| record.instance_size)
            .unwrap_or(0);
        if !already_realized {
            note_swift_set_up(class, read_only);
        }
        if !already_realized && superclass != 0 && super_size > instance_start && !begins_with_swift_count(read_only) {
            instance_size += slide_ivars(read_only, super_size - instance_start);
        }
        instance_size = instance_size.max(MIN_CLASS_INSTANCE_SIZE);
        let methods: Vec<(Sel, Imp)> = method_list(runtime, read::<usize>(read_only + CLASS_RO_METHODS_OFFSET))
            .into_iter()
            .map(|(selector, implementation, _)| (selector, implementation))
            .collect();
        let class_methods: Vec<(Sel, Imp)> = if meta_read_only != 0 {
            method_list(runtime, read::<usize>(meta_read_only + CLASS_RO_METHODS_OFFSET))
                .into_iter()
                .map(|(selector, implementation, _)| (selector, implementation))
                .collect()
        } else {
            Vec::new()
        };
        let protocols = protocol_list(read::<usize>(read_only + CLASS_RO_PROTOCOLS_OFFSET));
        let meta_super = resolve_meta_super(runtime, class, meta, superclass);
        if already_realized {
            update_existing_class(
                runtime,
                class,
                meta,
                superclass,
                meta_super,
                name,
                instance_size,
                methods,
                class_methods,
                protocols,
            );
            return Ok(());
        }
        insert_new_class(
            runtime,
            class,
            meta,
            previously,
            superclass,
            meta_super,
            name,
            instance_size,
            methods,
            class_methods,
            protocols,
        );
    }
    Ok(())
}

unsafe fn resolve_meta_super(runtime: &Runtime, class: Class, meta: Class, superclass: Class) -> Class {
    let raw_meta_super = (*(meta as *const ClassObject)).superclass;
    if raw_meta_super != 0 {
        raw_meta_super
    } else if superclass == 0 {
        class
    } else {
        runtime
            .classes
            .get(&superclass)
            .map(|record| record.partner)
            .unwrap_or(0)
    }
}

#[allow(clippy::too_many_arguments)]
fn update_existing_class(
    runtime: &mut Runtime,
    class: Class,
    meta: Class,
    superclass: Class,
    meta_super: Class,
    name: String,
    instance_size: usize,
    methods: Vec<(Sel, Imp)>,
    class_methods: Vec<(Sel, Imp)>,
    protocols: Vec<usize>,
) {
    if let Some(record) = runtime.classes.get_mut(&class) {
        if record.superclass == 0 && superclass != 0 {
            record.superclass = superclass;
        }
        if record.name.is_empty() && !name.is_empty() {
            record.name = name.clone();
        }
        record.instance_size = record.instance_size.max(instance_size);
        for (selector, implementation) in methods {
            record.methods.entry(selector).or_insert(implementation);
        }
        for protocol in protocols {
            if protocol != 0 && !record.protocols.contains(&protocol) {
                record.protocols.push(protocol);
            }
        }
    }
    if let Some(meta_record) = runtime.classes.get_mut(&meta) {
        if meta_record.superclass == 0 && meta_super != 0 {
            meta_record.superclass = meta_super;
        }
        if meta_record.name.is_empty() && !name.is_empty() {
            meta_record.name = name.clone();
        }
        for (selector, implementation) in class_methods {
            meta_record.methods.entry(selector).or_insert(implementation);
        }
    }
    if !name.is_empty() && !runtime.by_name.contains_key(&name) {
        runtime.by_name.insert(name, class);
    }
    runtime.note_counting(class);
    runtime.note_counting(meta);
    runtime.invalidate_caches(class, meta);
}

#[allow(clippy::too_many_arguments)]
fn insert_new_class(
    runtime: &mut Runtime,
    class: Class,
    meta: Class,
    previously: Class,
    superclass: Class,
    meta_super: Class,
    name: String,
    instance_size: usize,
    methods: Vec<(Sel, Imp)>,
    class_methods: Vec<(Sel, Imp)>,
    protocols: Vec<usize>,
) {
    let mut method_map: HashMap<Sel, Imp> = methods.into_iter().collect();
    let mut class_method_map: HashMap<Sel, Imp> = class_methods.into_iter().collect();
    let mut combined_protocols = protocols;
    if previously != 0 && previously != class {
        if let Some(previous_record) = runtime.classes.get(&previously) {
            let previous_meta = previous_record.partner;
            for (&selector, &implementation) in &previous_record.methods {
                method_map.insert(selector, implementation);
            }
            for &protocol in &previous_record.protocols {
                if protocol != 0 && !combined_protocols.contains(&protocol) {
                    combined_protocols.push(protocol);
                }
            }
            if let Some(previous_meta_record) = runtime.classes.get(&previous_meta) {
                for (&selector, &implementation) in &previous_meta_record.methods {
                    class_method_map.insert(selector, implementation);
                }
            }
        }
    }
    runtime.classes.insert(
        class,
        ClassRec {
            name: name.clone(),
            superclass,
            meta: false,
            partner: meta,
            methods: method_map,
            instance_size,
            protocols: combined_protocols,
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
            methods: class_method_map,
            instance_size: METACLASS_INSTANCE_SIZE,
            protocols: Vec::new(),
            from_game: true,
            placeholder: false,
            init: Init::No,
            constructs: None,
        },
    );
    if !name.is_empty() {
        let taken = runtime
            .by_name
            .get(&name)
            .filter(|&&existing| existing != previously)
            .and_then(|existing| runtime.classes.get(existing))
            .is_some_and(|record| record.from_game);
        if !taken {
            runtime.by_name.insert(name, class);
        }
    }
    runtime.note_counting(class);
    runtime.note_counting(meta);
    runtime.invalidate_caches(class, meta);
    record_image_class(class);
}

impl Runtime {
    /// Moves `class` and its metaclass under `parent`; gives the parent it had.
    pub(in crate::apple_objects) fn set_parent(&mut self, class: Class, parent: Class) -> Class {
        let Some(meta) = self.classes.get(&class).map(|record| record.partner) else {
            return 0;
        };
        if self.is_subclass(parent, class) {
            crate::log!("a class can't be put under itself; its parent stays");
            return self.classes.get(&class).map_or(0, |record| record.superclass);
        }
        let parent_meta = self.classes.get(&parent).map_or(0, |record| record.partner);
        let mut before = 0;
        for (moved, under) in [(meta, parent_meta), (class, parent)] {
            if let Some(record) = self.classes.get_mut(&moved) {
                before = std::mem::replace(&mut record.superclass, under);
                unsafe { (*(moved as *mut ClassObject)).superclass = under };
            }
        }
        self.invalidate_caches(class, meta);
        // The classes below it have new ancestors too: nearest first, since each asks its parent.
        self.chain_done.clear();
        self.resolutions_refused.clear();
        self.refresh_counting(class);
        self.refresh_counting(meta);
        before
    }
}
