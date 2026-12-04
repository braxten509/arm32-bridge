//! Shared host classes, metadata builders, and send helpers for bridge unit tests.
//!
//! Used by all `*_tests.rs` submodules under `objects::bridge` so host fixture classes,
//! guest class records, and message-send helpers live in one place. Uses
//! `crate::apple_objects::runtime`, `guest32_image`, `super::super::testing::Fake`, and `super::*`.
//!
//! Main parts, in order: shared host callback statics and `extern "C"` methods, `host_class`,
//! `method` and `class32` metadata builders, `game`, and the `send` convenience helper.

use std::sync::Mutex;

use guest32_image::{ClassRo32, ClassTarget, Method32, ObjcClass32, ObjcMetadata32};

use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::super::testing::Fake;
use super::{install, send_from_guest, Bridge, GuestSide, SendKind};

pub(super) static HOST_ALPHA: Mutex<Vec<(Id, f64)>> = Mutex::new(Vec::new());
pub(super) static HOST_BYTES: [u8; 4] = [1, 2, 3, 4];

#[repr(C)]
pub(super) struct Rect {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) w: f64,
    pub(super) h: f64,
}

pub(super) extern "C" fn host_alloc(class: Class, _: Sel) -> Id {
    runtime::alloc_instance(class)
}

extern "C" fn host_set_alpha(this: Id, _: Sel, alpha: f64) {
    HOST_ALPHA.lock().unwrap().push((this, alpha));
}

extern "C" fn host_frame(_: Id, _: Sel) -> Rect {
    Rect {
        x: 1.0,
        y: 2.0,
        w: 30.0,
        h: 40.0,
    }
}

extern "C" fn host_object_at_index(this: Id, _: Sel, index: usize) -> Id {
    if index == 0 {
        this
    } else {
        0
    }
}

extern "C" fn host_bytes(_: Id, _: Sel) -> *const u8 {
    HOST_BYTES.as_ptr()
}

extern "C" fn host_length(_: Id, _: Sel) -> usize {
    HOST_BYTES.len()
}

pub(super) fn host_class(name: &str) -> Class {
    let mut runtime_state = runtime::lock();
    let class = runtime_state.define_class(name, 0, 16);
    let meta = runtime_state.classes[&class].partner;
    let (alloc, alpha, frame, at) = (
        runtime_state.sel("alloc"),
        runtime_state.sel("setAlpha:"),
        runtime_state.sel("frame"),
        runtime_state.sel("objectAtIndex:"),
    );
    runtime_state.add_method(meta, alloc, host_alloc as usize);
    runtime_state.add_method(class, alpha, host_set_alpha as usize);
    runtime_state.add_method(class, frame, host_frame as usize);
    runtime_state.add_method(class, at, host_object_at_index as usize);
    let (bytes, length) = (runtime_state.sel("bytes"), runtime_state.sel("length"));
    runtime_state.add_method(class, bytes, host_bytes as usize);
    runtime_state.add_method(class, length, host_length as usize);
    class
}

pub(super) fn method(name: &str, types: &str, implementation: u32) -> Method32 {
    Method32 {
        name: name.into(),
        types: types.into(),
        imp: implementation,
    }
}

/// Game class `G32Sprite : G32HostView` with `-setAlpha:` (calls super) and
/// `-tick:(int)` returning an int; metaclass with `+sprite`.
pub(super) fn game(fake: &Fake) -> (Mutex<Bridge>, u32, u32) {
    let (class, meta) = (fake.alloc_permanent(20), fake.alloc_permanent(20));
    fake.write(class, &meta.to_le_bytes());
    let metadata = ObjcMetadata32 {
        classes: vec![ObjcClass32 {
            address: class,
            name: "G32Sprite".into(),
            superclass: ClassTarget::External("G32HostView".into()),
            meta_address: meta,
            meta_isa: ClassTarget::External("G32HostView".into()),
            meta_superclass: ClassTarget::External("G32HostView".into()),
            instance: ClassRo32 {
                instance_start: 8,
                instance_size: 16,
                methods: vec![
                    method("setAlpha:", "v12@0:4f8", 0x2001),
                    method("tick:", "i12@0:4i8", 0x2011),
                ],
                ..Default::default()
            },
            meta: ClassRo32 {
                flags: 1,
                methods: vec![method("sprite", "@8@0:4", 0x2021)],
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let bridge = Mutex::new(Bridge::new(&metadata).unwrap());
    install(&bridge, fake, &metadata).unwrap();
    (bridge, class, meta)
}

pub(super) fn send(bridge: &Mutex<Bridge>, fake: &Fake, words: &[u32]) -> Result<u64, String> {
    let read_word = |i: u32| words.get(i as usize).copied().unwrap_or(0);
    send_from_guest(bridge, fake, SendKind::Normal, &read_word)
        .map(|result| u64::from(result.r0) | u64::from(result.r1) << 32)
}

/// A game class in made-up metadata: its class and metaclass structures
/// (isa words written) at fresh guest addresses.
pub(super) fn class32(
    fake: &Fake,
    name: &str,
    superclass: ClassTarget,
    root: &str,
    methods: Vec<Method32>,
) -> ObjcClass32 {
    let (class, meta) = (fake.alloc_permanent(20), fake.alloc_permanent(20));
    fake.write(class, &meta.to_le_bytes());
    let meta_superclass = match &superclass {
        ClassTarget::Local(parent) => ClassTarget::Local(fake.u32_at(*parent)),
        other => other.clone(),
    };
    ObjcClass32 {
        address: class,
        name: name.into(),
        superclass,
        meta_address: meta,
        meta_isa: ClassTarget::External(root.into()),
        meta_superclass,
        instance: ClassRo32 {
            instance_start: 8,
            instance_size: 16,
            methods,
            ..Default::default()
        },
        meta: ClassRo32 {
            flags: 1,
            ..Default::default()
        },
    }
}
