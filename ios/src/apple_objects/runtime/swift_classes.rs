//! Realizing Swift-defined Objective-C classes dynamically into the Objective-C runtime tables.
//!
//! Used by `apple_objects::swift_bridge` (for `_objc_realizeClassFromSwift`), re-exported from
//! `super`. Uses `super` runtime tables and `super::loading` metadata readers (`method_list`,
//! `protocol_list`, `slide_ivars`, `begins_with_swift_count`, `record_image_class`).
//!
//! Main parts, in order: Mach-O class metadata constants, public `realize_swift_class`, and the
//! recursive realization and stub-merging helpers.

use rustc_hash::FxHashMap as HashMap;

use super::loading::{begins_with_swift_count, method_list, protocol_list, record_image_class, slide_ivars};
use super::{cstr, lock, read, Class, ClassObject, ClassRec, Imp, Init, Runtime, Sel};

const MAX_SUPERCLASS_DEPTH: usize = 256;
const CLASS_DATA_MASK: usize = !7;
const CLASS_RO_INSTANCE_START_OFFSET: usize = 4;
const CLASS_RO_INSTANCE_SIZE_OFFSET: usize = 8;
const CLASS_RO_NAME_OFFSET: usize = 24;
const CLASS_RO_METHODS_OFFSET: usize = 32;
const CLASS_RO_PROTOCOLS_OFFSET: usize = 40;
const MIN_CLASS_INSTANCE_SIZE: usize = 8;
const METACLASS_INSTANCE_SIZE: usize = 40;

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

fn realize_swift_inner(runtime: &mut Runtime, class: Class, previously: Class, depth: usize) -> Result<(), String> {
    if depth >= MAX_SUPERCLASS_DEPTH {
        return Err(format!("class at {class:#x} exceeded superclass depth"));
    }
    unsafe {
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
    runtime.invalidate_caches(class, meta);
    record_image_class(class);
}
