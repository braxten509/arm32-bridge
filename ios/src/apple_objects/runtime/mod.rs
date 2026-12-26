//! Core Objective-C runtime tables for classes, selectors, methods, and object allocation.
//!
//! Used by the loader, reflection, forwarding, framework stand-ins, and the 32-bit bridge so
//! the game's compiled classes and our stand-in Apple classes live side by side. Uses
//! `crate::loader::symbols`, `crate::apple::shared::self_counted` and `crate::apple_system::heap`
//! (every object's memory), and re-exports `dispatch`, `diagnostics`, `loading`, and `members`.
//!
//! Main parts, in order: submodules and re-exports, layout constants, public ABI types and
//! `Runtime` tables, `Runtime` class/selector/method operations, lock and subclass helpers,
//! class lookup/placeholders, object-finished listeners, and instance allocation.

mod ad_services;
mod class_protocols;
mod diagnostics;
mod dispatch;
mod loading;
mod members;
mod method_lists;
mod swift_classes;

#[cfg(test)]
mod runtime_tests;

use std::ffi::CStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, RwLock};

// FxHash: the bridge's tables are keyed by addresses and short names
// looked up on every message; the default (DoS-proof) hash cost several
// times more there.
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use crate::apple::shared::{game_objects, self_counted};
use crate::apple_system::heap;
use crate::loader::symbols::{leak, leak_cstr};

pub(crate) use ad_services::AdServices;
pub(crate) use diagnostics::{message_trace_on, traced_message_text};
pub use diagnostics::{missing_methods, note_missing_method};
pub(crate) use dispatch::{ensure_initialized, find_method};
pub use dispatch::{imp_for, ios_objc_msgSend, ios_objc_msgSendSuper, ios_objc_msgSendSuper2, responds, send};
pub use loading::{
    add_protocols, conforms, conforms_itself, game_method_names, image_classes, load_images, protocol_matches,
    protocol_named, read_class_pair, register_protocol, run_load_methods,
};
pub use members::{construct_members, destruct_members};
pub(crate) use method_lists::compiled_methods;
pub use swift_classes::{realize_swift_class, swift_class_named};

const MAX_SUPERCLASS_DEPTH: usize = 256;
const CLASS_DATA_MASK: usize = !7;
const CLASS_RO_METHODS_OFFSET: usize = 32;
const CLASS_FLAG_META: u32 = 1;
const CLASS_FLAG_ROOT: u32 = 2;
const MIN_CLASS_INSTANCE_SIZE: usize = 8;
const MIN_METACLASS_INSTANCE_SIZE: usize = 40;
const MIN_ALLOC_INSTANCE_SIZE: usize = 16;
const WORD_ALIGN_ROUND: usize = 7;
const WORD_ALIGN_MASK: usize = !7;

static FINISHED_LISTENERS: Mutex<Vec<fn(Id)>> = Mutex::new(Vec::new());

pub type Id = usize;
pub type Sel = usize;
pub type Class = usize;
pub type Imp = usize;

/// Apple's class object: isa, superclass, cache, vtable, data.
#[repr(C)]
pub struct ClassObject {
    pub isa: usize,
    pub superclass: usize,
    pub cache: usize,
    pub vtable: usize,
    pub data: usize,
}

#[repr(C)]
struct ClassRo {
    flags: u32,
    instance_start: u32,
    instance_size: u32,
    reserved: u32,
    ivar_layout: usize,
    name: usize,
    base_methods: usize,
    base_protocols: usize,
    ivars: usize,
    weak_ivar_layout: usize,
    base_properties: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Init {
    No,
    /// +initialize is running on this thread.
    Running(u64),
    Done,
}

pub struct ClassRec {
    pub name: String,
    pub superclass: Class,
    pub meta: bool,
    /// The class for a metaclass, the metaclass for a class.
    pub partner: Class,
    pub methods: HashMap<Sel, Imp>,
    pub instance_size: usize,
    pub protocols: Vec<usize>,
    pub from_game: bool,
    pub placeholder: bool,
    pub(super) init: Init,
    /// Whether it or a superclass has a C++ constructor (None until first asked).
    pub(super) constructs: Option<bool>,
}

#[derive(Default)]
pub struct Runtime {
    pub classes: HashMap<Class, ClassRec>,
    pub by_name: HashMap<String, Class>,
    pub(super) selectors: HashMap<String, Sel>,
    selector_names: HashMap<Sel, String>,
    cache: HashMap<(Class, Sel), Imp>,
    /// Classes whose +initialize has finished all the way up their chain
    /// (it never goes back, and a class's superclass never changes).
    pub(super) chain_done: HashSet<Class>,
    /// (lookup class, selector) whose resolver was called and added nothing:
    /// it is not asked again until the class's method table changes.
    resolutions_refused: HashSet<(Class, Sel)>,
    pub(super) protocols: HashMap<String, usize>,
    pub(super) missing_methods: HashMap<String, u64>,
    /// Method handles given out, one per (defining class, selector).
    method_objects: HashMap<(Class, Sel), usize>,
    method_owner: HashMap<usize, (Class, Sel)>,
    /// The type strings of methods that categories added or replaced.
    category_types: HashMap<(Class, Sel), usize>,
    /// Game-installed reference counting on runtime or framework classes.
    counting_overrides: HashSet<(Class, Sel)>,
    /// Bytes added to loaded classes' compiled ivar offsets.
    pub(crate) ivar_slides: HashMap<Class, usize>,
}

/// Apple's method_t { SEL name; const char *types; IMP imp; }: the Method
/// handle the game gets from class_getInstanceMethod.
#[repr(C)]
pub struct MethodObject {
    pub name: Sel,
    pub types: usize,
    pub imp: Imp,
}

impl Runtime {
    pub fn sel(&mut self, name: &str) -> Sel {
        if let Some(&selector) = self.selectors.get(name) {
            return selector;
        }
        let selector = leak_cstr(name);
        self.selectors.insert(name.to_string(), selector);
        self.selector_names.insert(selector, name.to_string());
        selector
    }

    /// The selector named `name`, if any code registered it.
    pub fn selector(&self, name: &str) -> Option<Sel> {
        self.selectors.get(name).copied()
    }

    pub fn sel_name(&self, selector: Sel) -> String {
        self.selector_names
            .get(&selector)
            .cloned()
            .unwrap_or_else(|| unsafe { cstr(selector) })
    }

    pub fn lookup(&mut self, class: Class, selector: Sel) -> Option<Imp> {
        if let Some(&implementation) = self.cache.get(&(class, selector)) {
            return Some(implementation);
        }
        let implementation = self.find(class, selector)?;
        self.cache.insert((class, selector), implementation);
        Some(implementation)
    }

    pub fn add_method(&mut self, class: Class, selector: Sel, implementation: Imp) {
        if let Some(record) = self.classes.get_mut(&class) {
            record.methods.insert(selector, implementation);
        }
        if let Some(&method) = self.method_objects.get(&(class, selector)) {
            unsafe { (*(method as *mut MethodObject)).imp = implementation };
        }
        self.cache.clear();
        dispatch::METHODS_CHANGED.fetch_add(1, Ordering::Release);
        // A new C++ constructor changes the answer for the class and every class below it.
        if self.selector(members::CONSTRUCTOR_NAME) == Some(selector) {
            for record in self.classes.values_mut() {
                record.constructs = None;
            }
        }
        // A class that gains a method may now answer selectors whose resolver
        // said no: forget its refusals with its methods (Apple clears the
        // class's method cache, refusals included).
        if ["resolveInstanceMethod:", "resolveClassMethod:"]
            .iter()
            .any(|name| self.selector(name) == Some(selector))
        {
            self.resolutions_refused.clear();
        } else {
            self.resolutions_refused.retain(|&(owner, _)| owner != class);
        }
    }

    /// Installs an implementation supplied by a game or a loaded category.
    pub fn add_game_method(&mut self, class: Class, selector: Sel, implementation: Imp) {
        self.add_method(class, selector, implementation);
        if ["retain", "release", "retainWeakReference", "autorelease"]
            .iter()
            .any(|name| self.selector(name) == Some(selector))
        {
            self.counting_overrides.insert((class, selector));
            self.refresh_counting(class);
        }
    }

    /// Whether `class`'s resolver already said no for `selector` and added nothing.
    pub fn resolution_refused(&self, class: Class, selector: Sel) -> bool {
        self.resolutions_refused.contains(&(class, selector))
    }

    /// Remembers that `class`'s resolver said no for `selector`.
    pub fn refuse_resolution(&mut self, class: Class, selector: Sel) {
        self.resolutions_refused.insert((class, selector));
    }

    /// The class in `class`'s parent chain that defines `selector` itself.
    pub fn owner_of(&self, mut class: Class, selector: Sel) -> Option<Class> {
        let mut guard = 0;
        while class != 0 && guard < MAX_SUPERCLASS_DEPTH {
            let record = self.classes.get(&class)?;
            if record.methods.contains_key(&selector) {
                return Some(class);
            }
            class = record.superclass;
            guard += 1;
        }
        None
    }

    /// The Method handle for `selector` as `class` itself defines it.
    pub fn method_object(&mut self, class: Class, selector: Sel, types: usize) -> usize {
        if let Some(&method) = self.method_objects.get(&(class, selector)) {
            return method;
        }
        let implementation = self
            .classes
            .get(&class)
            .and_then(|record| record.methods.get(&selector))
            .copied()
            .unwrap_or(0);
        let types = if types != 0 {
            types
        } else {
            self.declared_types(class, selector)
        };
        let method = leak(MethodObject {
            name: selector,
            types,
            imp: implementation,
        });
        self.method_objects.insert((class, selector), method);
        self.method_owner.insert(method, (class, selector));
        method
    }

    /// method_setImplementation: the class's method table changes with it.
    pub fn set_method_imp(&mut self, method: usize, implementation: Imp) -> Imp {
        let old = unsafe { (*(method as *const MethodObject)).imp };
        match self.method_owner.get(&method).copied() {
            Some((class, selector)) => self.add_game_method(class, selector, implementation),
            None => unsafe { (*(method as *mut MethodObject)).imp = implementation },
        }
        old
    }

    /// Swaps the implementations of two `MethodObject` handles and updates their owning classes.
    pub fn exchange_methods(&mut self, first: usize, second: usize) {
        if first == 0 || second == 0 || first == second {
            return;
        }
        let first_imp = unsafe { (*(first as *const MethodObject)).imp };
        let second_imp = unsafe { (*(second as *const MethodObject)).imp };
        self.set_method_imp(first, second_imp);
        self.set_method_imp(second, first_imp);
    }

    /// Remembers the type string a category declares for a method of `class`.
    pub fn declare_category_types(&mut self, class: Class, selector: Sel, types: usize) {
        self.category_types.insert((class, selector), types);
    }

    /// The class and selector a Method handle stands for.
    pub fn method_owner_of(&self, method: usize) -> Option<(Class, Sel)> {
        self.method_owner.get(&method).copied()
    }

    /// The type string kept in the Method handle of a method `class` defines, if one was given out with types.
    pub fn method_handle_types(&self, class: Class, selector: Sel) -> Option<String> {
        let method = *self.method_objects.get(&(class, selector))?;
        let types = unsafe { (*(method as *const MethodObject)).types };
        (types != 0).then(|| unsafe { cstr(types) })
    }

    /// Returns all protocol pointers known to the runtime.
    pub fn protocol_pointers(&self) -> Vec<usize> {
        self.protocols.values().copied().collect()
    }

    /// Tells `counted` how a class counts references, once it and its parent are recorded.
    pub(super) fn note_counting(&mut self, class: Class) {
        let [retain, release, retain_weakly, autorelease] =
            ["retain", "release", "retainWeakReference", "autorelease"].map(|name| self.sel(name));
        self_counted::note_selectors(retain, release, retain_weakly, autorelease);
        let Some(record) = self.classes.get(&class) else {
            return;
        };
        let own = |selector: Sel| {
            if record.from_game || self.counting_overrides.contains(&(class, selector)) {
                record.methods.get(&selector).copied().unwrap_or(0)
            } else {
                0
            }
        };
        let methods = self_counted::OwnMethods {
            retain: own(retain),
            release: own(release),
            retain_weakly: own(retain_weakly),
            autorelease: own(autorelease),
        };
        self_counted::note_class(class, record.superclass, methods);
        game_objects::note_class(class, record.superclass, record.from_game, record.meta);
    }

    /// Clears message dispatch and subclass caches after a class's tables change at run time.
    pub(super) fn invalidate_caches(&mut self, class: Class, meta: Class) {
        self.cache.clear();
        self.chain_done.remove(&class);
        self.chain_done.remove(&meta);
        self.resolutions_refused
            .retain(|&(owner, _)| owner != class && owner != meta);
        // A class given its parent late also changes the answers cached for its subclasses.
        subclass_cache()
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        dispatch::METHODS_CHANGED.fetch_add(1, Ordering::Release);
    }

    /// Removes a runtime-allocated class pair (`class` and its metaclass partner) from all tables.
    pub fn dispose_class_pair(&mut self, class: Class) {
        let Some(record) = self.classes.remove(&class) else {
            return;
        };
        if self.by_name.get(&record.name) == Some(&class) {
            self.by_name.remove(&record.name);
        }
        let meta = record.partner;
        self.classes.remove(&meta);
        for disposed in [class, meta] {
            self_counted::note_class(disposed, 0, self_counted::OwnMethods::default());
        }
        self.ivar_slides.remove(&class);
        self.counting_overrides
            .retain(|&(owner, _)| owner != class && owner != meta);
        self.method_objects
            .retain(|&(owner, _), _| owner != class && owner != meta);
        self.method_owner
            .retain(|_, &mut (owner, _)| owner != class && owner != meta);
        self.cache.clear();
        self.chain_done.remove(&class);
        self.chain_done.remove(&meta);
        subclass_cache()
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|&(sub, sup), _| sub != class && sub != meta && sup != class && sup != meta);
        dispatch::METHODS_CHANGED.fetch_add(1, Ordering::Release);
    }

    pub fn class_name(&self, class: Class) -> String {
        self.classes
            .get(&class)
            .map(|record| record.name.clone())
            .unwrap_or_else(|| format!("<unknown class {class:#x}>"))
    }

    pub fn is_subclass(&self, class: Class, of: Class) -> bool {
        if of == 0 {
            return false;
        }
        if let Some(hit) = cached_subclass(class, of) {
            return hit;
        }
        let mut current = class;
        // `known` means the walk reached a definite answer: it found `of`, or
        // it hit a real root (superclass 0). A walk that stops at a class we
        // have not registered yet is not definite — that class's chain may
        // still grow — so its result is not cached.
        let (result, known) = loop {
            if current == of {
                break (true, true);
            }
            match self.classes.get(&current) {
                Some(record) if record.superclass == 0 => break (false, true),
                Some(record) => current = record.superclass,
                None => break (false, false),
            }
        };
        if known {
            subclass_cache()
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert((class, of), result);
        }
        result
    }

    /// Makes a class and its metaclass; the class pointer is returned.
    pub fn define_class(&mut self, name: &str, superclass: Class, instance_size: usize) -> Class {
        if let Some(&existing) = self.by_name.get(name) {
            return existing;
        }
        let empty = || {
            leak(ClassObject {
                isa: 0,
                superclass: 0,
                cache: 0,
                vtable: 0,
                data: 0,
            })
        };
        let (class, meta) = (empty(), empty());
        self.build_class_pair(class, meta, name, superclass, instance_size);
        self.by_name.insert(name.to_string(), class);
        class
    }

    /// Fills in a class and its metaclass in caller-supplied memory and records them.
    ///
    /// Each pointer must hold at least a `ClassObject`; the class name is not findable yet.
    /// As on Apple's runtime, fields start where the parent's end (a root class has just its
    /// isa), and a metaclass's isa is its hierarchy's root metaclass.
    pub fn build_class_pair(&mut self, class: Class, meta: Class, name: &str, superclass: Class, instance_size: usize) {
        let name_pointer = leak_cstr(name);
        let super_meta = self.classes.get(&superclass).map(|record| record.partner).unwrap_or(0);
        let start = self
            .classes
            .get(&superclass)
            .map(|record| record.instance_size)
            .unwrap_or(0);
        let size = instance_size.max(start).max(MIN_CLASS_INSTANCE_SIZE);
        // A metaclass has no fields of its own yet: it starts and ends where
        // the parent metaclass ends (a root metaclass is one class object).
        let meta_size = self
            .classes
            .get(&super_meta)
            .map(|record| record.instance_size)
            .unwrap_or(MIN_METACLASS_INSTANCE_SIZE)
            .max(MIN_METACLASS_INSTANCE_SIZE);
        let make_read_only = |is_meta: bool, field_start: usize, field_size: usize| {
            let meta_flag = if is_meta { CLASS_FLAG_META } else { 0 };
            let root_flag = if superclass == 0 { CLASS_FLAG_ROOT } else { 0 };
            leak(ClassRo {
                flags: meta_flag | root_flag,
                instance_start: field_start as u32,
                instance_size: field_size as u32,
                reserved: 0,
                ivar_layout: 0,
                name: name_pointer,
                base_methods: 0,
                base_protocols: 0,
                ivars: 0,
                weak_ivar_layout: 0,
                base_properties: 0,
            })
        };
        unsafe {
            std::ptr::write(
                class as *mut ClassObject,
                ClassObject {
                    isa: 0,
                    superclass,
                    cache: 0,
                    vtable: 0,
                    data: make_read_only(false, start, size),
                },
            );
            std::ptr::write(
                meta as *mut ClassObject,
                ClassObject {
                    isa: 0,
                    superclass: 0,
                    cache: 0,
                    vtable: 0,
                    data: make_read_only(true, meta_size, meta_size),
                },
            );
        }
        let (meta_isa, meta_super) = if superclass == 0 {
            (meta, class)
        } else if super_meta != 0 {
            (unsafe { (*(super_meta as *const ClassObject)).isa }, super_meta)
        } else {
            (meta, 0)
        };
        unsafe {
            (*(class as *mut ClassObject)).isa = meta;
            (*(meta as *mut ClassObject)).isa = meta_isa;
            (*(meta as *mut ClassObject)).superclass = meta_super;
        }
        self.classes.insert(
            class,
            ClassRec {
                name: name.to_string(),
                superclass,
                meta: false,
                partner: meta,
                methods: HashMap::default(),
                instance_size: size,
                protocols: Vec::new(),
                from_game: false,
                placeholder: false,
                init: Init::No,
                constructs: None,
            },
        );
        self.classes.insert(
            meta,
            ClassRec {
                name: name.to_string(),
                superclass: meta_super,
                meta: true,
                partner: class,
                methods: HashMap::default(),
                instance_size: meta_size,
                protocols: Vec::new(),
                from_game: false,
                placeholder: false,
                init: Init::No,
                constructs: None,
            },
        );
        self.note_counting(class);
        self.note_counting(meta);
    }

    pub fn class_of(&self, object: Id) -> Class {
        if object == 0 {
            return 0;
        }
        // Atomic: object_setClass may be changing it on another thread.
        unsafe { (*(object as *const AtomicUsize)).load(Ordering::Relaxed) }
    }

    pub fn is_class_object(&self, object: Id) -> bool {
        let isa = self.class_of(object);
        self.classes.get(&isa).map(|record| record.meta).unwrap_or(false)
    }

    fn find(&self, mut class: Class, selector: Sel) -> Option<Imp> {
        let mut guard = 0;
        while class != 0 && guard < MAX_SUPERCLASS_DEPTH {
            let record = self.classes.get(&class)?;
            if let Some(&implementation) = record.methods.get(&selector) {
                return Some(implementation);
            }
            class = record.superclass;
            guard += 1;
        }
        None
    }

    /// The type string a category declares for the method, else the one in the class's own
    /// compiled method list.
    fn declared_types(&self, class: Class, selector: Sel) -> usize {
        if let Some(&types) = self.category_types.get(&(class, selector)) {
            return types;
        }
        if !self.classes.contains_key(&class) {
            return 0;
        }
        let name = self.sel_name(selector);
        unsafe {
            let read_only = (*(class as *const ClassObject)).data & CLASS_DATA_MASK;
            let list = read::<usize>(read_only + CLASS_RO_METHODS_OFFSET);
            compiled_methods(list)
                .into_iter()
                .find(|method| cstr(method.name) == name)
                .map_or(0, |method| method.types)
        }
    }
}

pub fn lock() -> MutexGuard<'static, Runtime> {
    runtime().lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub unsafe fn cstr(address: usize) -> String {
    if address == 0 {
        return String::new();
    }
    CStr::from_ptr(address as *const libc::c_char)
        .to_string_lossy()
        .into_owned()
}

/// Whether `object` is an instance of `of` (or one of its subclasses), read
/// without taking the runtime lock when the answer is already cached. Used on
/// the picture hot path so repeated checks of the same class stay cheap.
pub fn is_kind_of(object: Id, of: Class) -> bool {
    if object == 0 || of == 0 {
        return false;
    }
    // The object's isa is a plain word: reading it needs no lock.
    let class = unsafe { *(object as *const usize) };
    if class == of {
        return true;
    }
    if let Some(hit) = cached_subclass(class, of) {
        return hit;
    }
    lock().is_subclass(class, of)
}

pub fn sel(name: &str) -> Sel {
    lock().sel(name)
}

pub fn class_named(name: &str) -> Class {
    lock().by_name.get(name).copied().unwrap_or(0)
}

/// One of our real (not placeholder) classes, or its metaclass.
pub fn existing_class(name: &str, want_meta: bool) -> Option<Class> {
    let runtime = lock();
    let class = *runtime.by_name.get(name)?;
    let record = runtime.classes.get(&class)?;
    if record.placeholder {
        return None;
    }
    Some(if want_meta { record.partner } else { class })
}

/// Makes a stand-in for an Apple class we have not written yet; any message
/// to it is reported as missing.
pub fn placeholder_class(name: &str, want_meta: bool) -> usize {
    let mut runtime = lock();
    let class = match runtime.by_name.get(name) {
        Some(&class) => class,
        None => {
            let root = runtime.by_name.get("NSObject").copied().unwrap_or(0);
            let class = runtime.define_class(name, root, MIN_CLASS_INSTANCE_SIZE);
            if let Some(record) = runtime.classes.get_mut(&class) {
                record.placeholder = true;
            }
            let meta = runtime.classes[&class].partner;
            if let Some(record) = runtime.classes.get_mut(&meta) {
                record.placeholder = true;
            }
            class
        }
    };
    if want_meta {
        runtime.classes[&class].partner
    } else {
        class
    }
}

/// Asks to hear of objects their owner is done with (see object_finished).
pub fn on_object_finished(listener: fn(Id)) {
    let mut listeners = FINISHED_LISTENERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !listeners.iter().any(|&existing| existing as usize == listener as usize) {
        listeners.push(listener);
    }
}

/// Tells the listeners that `object` is done with, so what they keep for it
/// can go (the 32-bit bridge frees the guest copies of its data).
pub fn object_finished(object: Id) {
    let listeners = FINISHED_LISTENERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    for listener in listeners {
        listener(object);
    }
}

pub fn alloc_instance(class: Class) -> Id {
    allocate_instance(class, 0)
}

/// The root allocator: a zeroed instance with `extra` bytes after its fields.
///
/// Its C++ instance variables are constructed; 0 if there is no memory or a constructor gave up.
///
/// From the game's heap, as on Apple: games keep object addresses where only low ones fit (SDL names
/// a touch by its `UITouch`, and LuaJIT refuses such a name at 2^47 or above).
pub fn allocate_instance(class: Class, extra: usize) -> Id {
    let (size, constructs) = {
        let mut runtime = lock();
        let size = runtime
            .classes
            .get(&class)
            .map(|record| record.instance_size)
            .unwrap_or(MIN_ALLOC_INSTANCE_SIZE);
        (size, members::needs_construction(&mut runtime, class))
    };
    // As Apple sizes it: the extra bytes start at a whole word (object_getIndexedIvars),
    // and an impossible size saturates, so that calloc refuses it.
    let size = ((size + WORD_ALIGN_ROUND) & WORD_ALIGN_MASK)
        .saturating_add(extra)
        .max(MIN_ALLOC_INSTANCE_SIZE);
    let object = heap::calloc(1, size) as usize;
    if object == 0 {
        return 0;
    }
    unsafe { *(object as *mut usize) = class };
    game_objects::begin_object(object, class);
    // As on Apple, every allocation runs the constructors of the C++ instance variables.
    if constructs && !construct_members(class, object) {
        heap::free(object as *mut libc::c_void);
        return 0;
    }
    object
}

pub(super) fn runtime() -> &'static Mutex<Runtime> {
    static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();
    RUNTIME.get_or_init(|| Mutex::new(Runtime::default()))
}

pub(super) unsafe fn read<T: Copy>(address: usize) -> T {
    std::ptr::read_unaligned(address as *const T)
}

/// Cached `(class, of)` subclass results.
///
/// A class's superclass chain is fixed once the class is registered (see `realize` and
/// `build_class_pair`), so an entry never goes stale. It is keyed by class pointer so runtime
/// classes get their own entry, and unregistered classes are never cached.
fn subclass_cache() -> &'static RwLock<HashMap<(Class, Class), bool>> {
    static CACHE: OnceLock<RwLock<HashMap<(Class, Class), bool>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::default()))
}

fn cached_subclass(class: Class, of: Class) -> Option<bool> {
    subclass_cache()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(class, of))
        .copied()
}
