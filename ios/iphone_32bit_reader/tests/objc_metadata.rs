//! Integration tests for the 32-bit Objective-C 2 metadata reader.
//!
//! Builds small in-memory Objective-C class, protocol, category, reference, and constant-string
//! tables using a fake [`Memory32`] buffer and verifies [`read_objc`] on valid and broken inputs.
//!
//! Run by `cargo test` and `tools/run-checks.sh`; depends on `guest32_image` and
//! `std::collections::HashMap`.
//!
//! Main parts, in order: base-address constant, `FakeMemory`, fixture builders (`method_list`,
//! `two_classes`), and integration test cases.

use guest32_image::*;
use std::collections::HashMap;

const BASE: u32 = 0x1000;

/// Guest memory built by hand: one flat region starting at `BASE`, plus the
/// pointer slots dyld would fill from a library (binds).
struct FakeMemory {
    bytes: Vec<u8>,
    binds: HashMap<u32, String>,
}

impl FakeMemory {
    fn new() -> Self {
        FakeMemory {
            bytes: vec![0; 0x40],
            binds: HashMap::new(),
        }
    }

    fn here(&self) -> u32 {
        BASE + self.bytes.len() as u32
    }

    fn words(&mut self, values: &[u32]) -> u32 {
        while !self.bytes.len().is_multiple_of(4) {
            self.bytes.push(0);
        }
        let at = self.here();
        for value in values {
            self.bytes.extend_from_slice(&value.to_le_bytes());
        }
        at
    }

    fn text(&mut self, content: &str) -> u32 {
        let at = self.here();
        self.bytes.extend_from_slice(content.as_bytes());
        self.bytes.push(0);
        at
    }

    fn bind(&mut self, slot: u32, symbol: &str) {
        self.binds.insert(slot, symbol.to_string());
    }

    fn patch(&mut self, at: u32, value: u32) {
        let i = (at - BASE) as usize;
        self.bytes[i..i + 4].copy_from_slice(&value.to_le_bytes());
    }
}

impl Memory32 for FakeMemory {
    fn bytes(&self, address: u32, length: u32) -> Option<&[u8]> {
        let start = address.checked_sub(BASE)? as usize;
        self.bytes.get(start..start.checked_add(length as usize)?)
    }

    fn bound_symbol(&self, slot: u32) -> Option<&str> {
        self.binds.get(&slot).map(|symbol| symbol.as_str())
    }
}

fn method_list(memory: &mut FakeMemory, methods: &[(&str, &str, u32)]) -> u32 {
    let entries: Vec<(u32, u32, u32)> = methods
        .iter()
        .map(|(name, types, implementation)| (memory.text(name), memory.text(types), *implementation))
        .collect();
    let mut words = vec![12, entries.len() as u32];
    for (name, types, implementation) in entries {
        words.extend([name, types, implementation]);
    }
    memory.words(&words)
}

/// A game class `Hero : UIResponder <Brave>` with one ivar, one property, an
/// instance method and a class method, plus a local subclass `SuperHero`.
fn two_classes() -> (FakeMemory, ObjcSections, u32, u32, u32) {
    let mut memory = FakeMemory::new();
    let ivar_offset = memory.words(&[4]);
    let protocol_name = memory.text("Brave");
    let protocol_methods = method_list(&mut memory, &[("fight", "v8@0:4", 0)]);
    let protocol = memory.words(&[0, protocol_name, 0, protocol_methods, 0, 0, 0, 0, 44, 0]);
    let protocols = memory.words(&[1, protocol]);
    let name = memory.text("Hero");
    let methods = method_list(&mut memory, &[("fight", "v8@0:4", 0x2001), ("speed", "f8@0:4", 0x2011)]);
    let class_methods = method_list(&mut memory, &[("hero", "@8@0:4", 0x2021)]);
    let (ivar_name, ivar_type) = (memory.text("_power"), memory.text("i"));
    let ivars = memory.words(&[20, 1, ivar_offset, ivar_name, ivar_type, 2, 4]);
    let (property_name, property_attributes) = (memory.text("power"), memory.text("Ti,N,V_power"));
    let properties = memory.words(&[8, 1, property_name, property_attributes]);
    let read_only = memory.words(&[0x184, 4, 8, 0, name, methods, protocols, ivars, 0, properties]);
    let meta_read_only = memory.words(&[0x185, 20, 20, 0, name, class_methods, protocols, 0, 0, 0]);
    let meta = memory.words(&[0, 0, 0, 0, meta_read_only]);
    // data's low bits carry runtime flags and must be masked off.
    let hero = memory.words(&[meta, 0, 0, 0, read_only | 1]);
    memory.bind(meta, "_OBJC_METACLASS_$_NSObject");
    memory.bind(meta + 4, "_OBJC_METACLASS_$_UIResponder");
    memory.bind(hero + 4, "_OBJC_CLASS_$_UIResponder");

    let subclass_name = memory.text("SuperHero");
    let subclass_read_only = memory.words(&[0x0, 8, 8, 0, subclass_name, 0, 0, 0, 0, 0]);
    let subclass_meta_read_only = memory.words(&[0x1, 20, 20, 0, subclass_name, 0, 0, 0, 0, 0]);
    let subclass_meta = memory.words(&[0, meta, 0, 0, subclass_meta_read_only]);
    memory.bind(subclass_meta, "_OBJC_METACLASS_$_NSObject");
    let subclass = memory.words(&[subclass_meta, hero, 0, 0, subclass_read_only]);

    let classlist = memory.words(&[hero, subclass]);
    let sections = ObjcSections {
        classlist: Some((classlist, 8)),
        ..Default::default()
    };
    (memory, sections, hero, meta, ivar_offset)
}

#[test]
fn classes_read_with_methods_ivars_properties_protocols_and_bound_superclasses() {
    let (memory, sections, hero, meta, ivar_offset) = two_classes();
    let objc = read_objc(&memory, &sections).unwrap();
    assert_eq!(objc.classes.len(), 2);
    let class = &objc.classes[0];
    assert_eq!(
        (class.address, class.name.as_str(), class.meta_address),
        (hero, "Hero", meta)
    );
    assert_eq!(class.superclass, ClassTarget::External("UIResponder".into()));
    assert_eq!(class.meta_isa, ClassTarget::External("NSObject".into()));
    assert_eq!(class.meta_superclass, ClassTarget::External("UIResponder".into()));
    assert_eq!(
        (
            class.instance.instance_start,
            class.instance.instance_size,
            class.instance.flags
        ),
        (4, 8, 0x184)
    );
    let names: Vec<_> = class
        .instance
        .methods
        .iter()
        .map(|method| (method.name.as_str(), method.types.as_str(), method.imp))
        .collect();
    assert_eq!(names, [("fight", "v8@0:4", 0x2001), ("speed", "f8@0:4", 0x2011)]);
    assert_eq!(class.meta.methods[0].name, "hero");
    assert!(class.meta.is_meta());
    let ivar = &class.instance.ivars[0];
    assert_eq!(
        (
            ivar.offset_address,
            ivar.offset,
            ivar.name.as_str(),
            ivar.type_encoding.as_str(),
            ivar.alignment,
            ivar.size
        ),
        (ivar_offset, 4, "_power", "i", 2, 4)
    );
    assert_eq!(class.instance.properties[0].attributes, "Ti,N,V_power");
    assert_eq!(class.instance.protocols.len(), 1);
    let protocol = &objc.protocols_by_address[&class.instance.protocols[0]];
    assert_eq!(
        (protocol.name.as_str(), protocol.instance_methods[0].name.as_str()),
        ("Brave", "fight")
    );

    let subclass = &objc.classes[1];
    assert_eq!(subclass.superclass, ClassTarget::Local(hero));
    assert_eq!(subclass.meta_superclass, ClassTarget::Local(meta));
    assert_eq!(
        objc.class_named("SuperHero").map(|entry| entry.address),
        Some(subclass.address)
    );
}

#[test]
fn references_categories_and_constant_strings() {
    let (mut memory, mut sections, hero, _, _) = two_classes();
    let (selector_fight, selector_init) = (memory.text("fight"), memory.text("initWithFrame:"));
    let selrefs = memory.words(&[selector_fight, selector_init, selector_fight]);
    let classrefs = memory.words(&[hero, 0]);
    memory.bind(classrefs + 4, "_OBJC_CLASS_$_NSString");
    let superrefs = memory.words(&[hero]);
    let category_name = memory.text("Extras");
    let category_methods = method_list(&mut memory, &[("description", "@8@0:4", 0x3001)]);
    let category_address = memory.words(&[category_name, 0, category_methods, 0, 0, 0]);
    memory.bind(category_address + 4, "_OBJC_CLASS_$_NSObject");
    let catlist = memory.words(&[category_address]);
    let chars = memory.text("Hello");
    let cfstring = memory.words(&[0, 0x7c8, chars, 5]);
    memory.bind(cfstring, "___CFConstantStringClassReference");
    let image_info = memory.words(&[0, 0x20]);
    sections.selrefs = Some((selrefs, 12));
    sections.classrefs = Some((classrefs, 8));
    sections.superrefs = Some((superrefs, 4));
    sections.catlist = Some((catlist, 4));
    sections.cfstrings = Some((cfstring, 16));
    sections.image_info = Some((image_info, 8));

    let objc = read_objc(&memory, &sections).unwrap();
    let selectors: Vec<_> = objc
        .selector_refs
        .iter()
        .map(|reference| (reference.slot, reference.name.as_str()))
        .collect();
    assert_eq!(
        selectors,
        [
            (selrefs, "fight"),
            (selrefs + 4, "initWithFrame:"),
            (selrefs + 8, "fight")
        ]
    );
    assert_eq!(objc.selector_names(), ["fight", "initWithFrame:"]);
    assert_eq!(objc.class_refs[0].target, ClassTarget::Local(hero));
    assert_eq!(objc.class_refs[1].target, ClassTarget::External("NSString".into()));
    assert_eq!(objc.super_refs[0].slot, superrefs);
    let category = &objc.categories[0];
    assert_eq!(
        (category.name.as_str(), &category.class),
        ("Extras", &ClassTarget::External("NSObject".into()))
    );
    assert_eq!(category.instance_methods[0].imp, 0x3001);
    let constant_string = &objc.cfstrings[0];
    assert_eq!(
        (
            constant_string.address,
            constant_string.flags,
            constant_string.text.as_deref()
        ),
        (cfstring, 0x7c8, Some("Hello"))
    );
    assert_eq!(objc.image_info, Some((0, 0x20)));
}

#[test]
fn utf16_constant_strings_decode() {
    let mut memory = FakeMemory::new();
    let units = memory.words(&[u32::from_le_bytes([b'h', 0, 0xE9, 0]), 0]);
    let cfstring = memory.words(&[0, 0x7d0, units, 2]);
    let sections = ObjcSections {
        cfstrings: Some((cfstring, 16)),
        ..Default::default()
    };
    let objc = read_objc(&memory, &sections).unwrap();
    assert_eq!(objc.cfstrings[0].text.as_deref(), Some("hé"));
    assert!(objc.cfstrings[0].is_utf16());
}

#[test]
fn bad_pointers_and_entry_sizes_are_errors_not_panics() {
    let (mut memory, sections, hero, _, _) = two_classes();
    // data pointer far outside memory
    let saved = memory.bytes[(hero - BASE + 16) as usize..(hero - BASE + 20) as usize].to_vec();
    memory.patch(hero + 16, 0x00F0_0000);
    assert!(read_objc(&memory, &sections).is_err());
    memory.patch(hero + 16, u32::from_le_bytes(saved.try_into().unwrap()));
    assert!(read_objc(&memory, &sections).is_ok());
    // a method list whose entry size is too small
    let objc = read_objc(&memory, &sections).unwrap();
    let list = objc.classes[0].instance.methods_list_address;
    memory.patch(list, 4);
    let error = read_objc(&memory, &sections).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Malformed);
    // a class list whose size is not whole pointers
    let (memory, mut sections, ..) = two_classes();
    sections.classlist = sections.classlist.map(|(address, _)| (address, 6));
    assert!(read_objc(&memory, &sections).is_err());
}
