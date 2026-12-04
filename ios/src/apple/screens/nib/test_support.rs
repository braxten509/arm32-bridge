//! Shared `NIBArchive` test builder, recording Objective-C test classes, and instantiation helpers.
//!
//! Used by `super::archive_tests`, `super::decoder_tests`, `super::loading_tests`, and
//! `super::bridge_tests` to synthesize binary `NIBArchive` blobs and inspect decoded values,
//! outlet connections, actions, and `-awakeFromNib` ordering.
//!
//! Uses `super::archive`, `super::decoder`, `crate::apple::core_data::{collections, data, string}`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::loader::{run, symbols}`.
//!
//! Main parts, in order: `Put` and `Builder` archive serializer, shared recording statics and
//! `Record`, test-class registration (`test_classes`), and helper functions.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once};

use super::archive::{parse, Archive, Value};
use super::decoder::new_coder;
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::object;
use crate::apple_objects::runtime::{self, Class, ClassObject, Id, Sel};
use crate::loader::run;
use crate::loader::symbols::{leak, leak_cstr};

const ARCHIVE_HEADER_OFFSET: usize = 50;
const ARCHIVE_FORMAT_VERSION: usize = 1;
const ARCHIVE_CODER_VERSION: usize = 9;
const RO_DATA_MASK: usize = !7;
const RO_IVARS_OFFSET: usize = 48;

pub(super) static MADE: Mutex<Vec<(Id, &'static str)>> = Mutex::new(Vec::new());

static RECORDS: Mutex<Option<HashMap<Id, Record>>> = Mutex::new(None);
static AWAKE_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Archive value entry serialized by `Builder` into a binary `NIBArchive` stream.
#[derive(Clone)]
pub(super) enum Put {
    I8(i8),
    I16(i16),
    I32(i32),
    I64(i64),
    False,
    True,
    F32(f32),
    F64(f64),
    Data(Vec<u8>),
    Nil,
    Ref(usize),
}

/// Builds a binary `NIBArchive` matching Xcode's layout, with object 0 as the root.
pub(super) struct Builder {
    pub(super) objects: Vec<(String, Vec<String>, Vec<(String, Put)>)>,
}

impl Builder {
    pub(super) fn new() -> Builder {
        Builder {
            objects: vec![("NSObject".into(), Vec::new(), Vec::new())],
        }
    }

    pub(super) fn object(&mut self, class: &str, values: Vec<(&str, Put)>) -> usize {
        self.object_with_fallbacks(class, &[], values)
    }

    pub(super) fn object_with_fallbacks(&mut self, class: &str, fallbacks: &[&str], values: Vec<(&str, Put)>) -> usize {
        let values = values
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect();
        self.objects.push((
            class.into(),
            fallbacks.iter().map(|fallback| fallback.to_string()).collect(),
            values,
        ));
        self.objects.len() - 1
    }

    pub(super) fn root(&mut self, values: Vec<(&str, Put)>) {
        self.objects[0].2 = values
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect();
    }

    pub(super) fn string(&mut self, text: &str) -> usize {
        self.object("NSString", vec![("NS.bytes", Put::Data(text.as_bytes().to_vec()))])
    }

    pub(super) fn list(&mut self, class: &str, entries: &[usize]) -> usize {
        let mut values = vec![("NSInlinedValue", Put::True)];
        values.extend(entries.iter().map(|&entry| ("UINibEncoderEmptyKey", Put::Ref(entry))));
        self.object(class, values)
    }

    pub(super) fn proxy(&mut self, identifier: &str) -> usize {
        let name = self.string(identifier);
        self.object("UIProxyObject", vec![("UIProxiedObjectIdentifier", Put::Ref(name))])
    }

    /// Populates object 0 with standard nib root keys (`objects`, `top`, `connections`, empty windows).
    pub(super) fn standard_root(&mut self, objects: &[usize], top: &[usize], connections: &[usize]) {
        let objects = self.list("NSArray", objects);
        let top = self.list("NSArray", top);
        let connections = self.list("NSArray", connections);
        let empty = self.list("NSArray", &[]);
        self.root(vec![
            ("UINibTopLevelObjectsKey", Put::Ref(top)),
            ("UINibObjectsKey", Put::Ref(objects)),
            ("UINibConnectionsKey", Put::Ref(connections)),
            ("UINibVisibleWindowsKey", Put::Ref(empty)),
        ]);
    }

    pub(super) fn bytes(&self) -> Vec<u8> {
        let mut class_names: Vec<(String, Vec<String>)> = Vec::new();
        let mut keys: Vec<String> = Vec::new();
        let class_index = |names: &mut Vec<(String, Vec<String>)>, name: &str, fallbacks: &[String]| match names
            .iter()
            .position(|(existing, _)| existing == name)
        {
            Some(index) => index,
            None => {
                names.push((name.to_string(), fallbacks.to_vec()));
                names.len() - 1
            }
        };
        for (class, fallbacks, _) in &self.objects {
            for fallback in fallbacks {
                class_index(&mut class_names, fallback, &[]);
            }
            class_index(&mut class_names, class, fallbacks);
        }
        let (mut objects, mut values) = (Vec::new(), Vec::new());
        let mut value_count = 0;
        for (class, fallbacks, list) in &self.objects {
            push_varint(&mut objects, class_index(&mut class_names, class, fallbacks));
            push_varint(&mut objects, value_count);
            push_varint(&mut objects, list.len());
            for (key, put) in list {
                let key_index = keys.iter().position(|existing| existing == key).unwrap_or_else(|| {
                    keys.push(key.clone());
                    keys.len() - 1
                });
                push_varint(&mut values, key_index);
                push_put(&mut values, put);
                value_count += 1;
            }
        }
        let mut key_bytes = Vec::new();
        for key in &keys {
            push_varint(&mut key_bytes, key.len());
            key_bytes.extend(key.as_bytes());
        }
        let mut class_bytes = Vec::new();
        for (name, fallbacks) in &class_names {
            push_varint(&mut class_bytes, name.len() + 1);
            push_varint(&mut class_bytes, fallbacks.len());
            for fallback in fallbacks {
                let index = class_names
                    .iter()
                    .position(|(existing, _)| existing == fallback)
                    .unwrap() as u32;
                class_bytes.extend(index.to_le_bytes());
            }
            class_bytes.extend(name.as_bytes());
            class_bytes.push(0);
        }
        let object_offset = ARCHIVE_HEADER_OFFSET;
        let key_offset = object_offset + objects.len();
        let value_offset = key_offset + key_bytes.len();
        let class_offset = value_offset + values.len();
        let mut out = b"NIBArchive".to_vec();
        for word in [
            ARCHIVE_FORMAT_VERSION,
            ARCHIVE_CODER_VERSION,
            self.objects.len(),
            object_offset,
            keys.len(),
            key_offset,
            value_count,
            value_offset,
            class_names.len(),
            class_offset,
        ] {
            out.extend((word as u32).to_le_bytes());
        }
        out.extend(objects);
        out.extend(key_bytes);
        out.extend(values);
        out.extend(class_bytes);
        out
    }
}

/// Values and events captured by `NibTestRecorder` and related test classes.
#[derive(Default, Clone)]
pub(super) struct Record {
    pub(super) count: i64,
    pub(super) int32: i32,
    pub(super) flag: bool,
    pub(super) alpha: f32,
    pub(super) size: f64,
    pub(super) center: Point,
    pub(super) precise: Point,
    pub(super) bounds: Rect,
    pub(super) offset: Size,
    pub(super) title: String,
    pub(super) items: Vec<i64>,
    pub(super) table: Vec<(String, String)>,
    pub(super) shared: Id,
    pub(super) image: Id,
    pub(super) has_count: bool,
    pub(super) has_missing: bool,
    pub(super) bytes: Vec<u8>,
    pub(super) partner: Id,
    pub(super) thing: Id,
    /// Order of `-awakeFromNib` among all objects (0 means never woken).
    pub(super) awake_order: usize,
    /// The coder passed to `-initWithCoder:`.
    pub(super) coder: Id,
    pub(super) partner_when_woken: Id,
    pub(super) targets: Vec<(Id, String, usize)>,
}

pub(super) fn floats(prefix: u8, list: &[f32]) -> Vec<u8> {
    let mut out = vec![prefix];
    for value in list {
        out.extend(value.to_le_bytes());
    }
    out
}

pub(super) fn text_of(archive: &Archive, value: Option<&Value>) -> String {
    let Some(&Value::Object(index)) = value else {
        panic!("not an object: {value:?}")
    };
    let Some(Value::Data(bytes)) = archive.value(index, "NS.bytes") else {
        panic!("not a string")
    };
    String::from_utf8(bytes.clone()).unwrap()
}

pub(super) fn record(object: Id) -> Record {
    RECORDS
        .lock()
        .unwrap()
        .get_or_insert_with(HashMap::new)
        .get(&object)
        .cloned()
        .unwrap_or_default()
}

pub(super) fn ask<ResultType>(coder: Id, selector: &str, key: &str) -> ResultType {
    let implementation =
        runtime::imp_for(coder, runtime::sel(selector)).unwrap_or_else(|| panic!("the coder can't answer {selector}"));
    let method: extern "C" fn(Id, Sel, Id) -> ResultType = unsafe { std::mem::transmute_copy(&implementation) };
    method(coder, runtime::sel(selector), string::make(key))
}

pub(super) fn test_classes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        run::setup();
        let recorder = object::define_class("NibTestRecorder", "NSObject", 16);
        object::methods(
            recorder,
            &[
                ("initWithCoder:", recorder_init_with_coder as usize),
                ("setPartner:", recorder_set_partner as usize),
                ("setThing:", recorder_set_thing as usize),
                ("awakeFromNib", recorder_awake as usize),
                ("addTarget:action:forControlEvents:", recorder_add_target as usize),
            ],
        );
        object::define_class("NibTestRecorderChild", "NibTestRecorder", 16);
        // The app object a main nib is loaded with: its delegate is the partner.
        let app = object::define_class("NibTestApp", "NSObject", 16);
        object::methods(app, &[("setDelegate:", recorder_set_partner as usize)]);
        // The scene nib's controller class, made here as a recorder.
        object::define_class("NibTestSceneController", "NibTestRecorder", 16);
        let owner = object::define_class("NibTestOwner", "NSObject", 16);
        object::methods(
            owner,
            &[
                ("setThing:", recorder_set_thing as usize),
                ("setSceneViewController:", recorder_set_partner as usize),
            ],
        );
        object::methods(
            runtime::class_named("NibTestSceneController"),
            &[("setStoryboard:", recorder_set_thing as usize)],
        );
        let ordered = object::define_class("NibTestOrdered", "NSObject", 16);
        object::methods(
            ordered,
            &[
                ("initWithCoder:", ordered_init_with_coder as usize),
                ("init", ordered_init as usize),
                ("setPartner:", recorder_set_partner as usize),
            ],
        );
        fielded_class();
    });
}

pub(super) fn new_object(class: &str) -> Id {
    let object = runtime::send(runtime::class_named(class), "alloc", &[]);
    runtime::send(object, "init", &[])
}

pub(super) fn class_of(object: Id) -> String {
    let runtime_lock = runtime::lock();
    runtime_lock.class_name(runtime_lock.class_of(object))
}

pub(super) fn nib_from(bytes: &[u8]) -> Id {
    let nib = runtime::send(
        runtime::class_named("UINib"),
        "nibWithData:bundle:",
        &[data::make(bytes), 0],
    );
    assert_ne!(nib, 0, "+[UINib nibWithData:bundle:] gives a nib");
    nib
}

pub(super) fn small_nib(count: i8) -> Vec<u8> {
    let mut builder = Builder::new();
    let thing = builder.object("NibTestRecorder", vec![("count", Put::I8(count))]);
    builder.standard_root(&[thing], &[thing], &[]);
    builder.bytes()
}

/// Creates a live `UINibDecoder` positioned at the root object of `builder`.
pub(super) fn coder_for(builder: &Builder) -> Id {
    test_classes();
    new_coder(Arc::new(parse(&builder.bytes()).unwrap()), 0, 0, 0)
}

pub(super) extern "C" fn recorder_set_thing(this: Id, _: Sel, thing: Id) {
    change(this, |recorded| recorded.thing = thing);
}

fn push_varint(out: &mut Vec<u8>, mut value: usize) {
    loop {
        let low = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(low | 0x80);
            return;
        }
        out.push(low);
    }
}

fn push_put(values: &mut Vec<u8>, put: &Put) {
    match put {
        Put::I8(value) => values.extend([0, *value as u8]),
        Put::I16(value) => {
            values.push(1);
            values.extend(value.to_le_bytes());
        }
        Put::I32(value) => {
            values.push(2);
            values.extend(value.to_le_bytes());
        }
        Put::I64(value) => {
            values.push(3);
            values.extend(value.to_le_bytes());
        }
        Put::False => values.push(4),
        Put::True => values.push(5),
        Put::F32(value) => {
            values.push(6);
            values.extend(value.to_le_bytes());
        }
        Put::F64(value) => {
            values.push(7);
            values.extend(value.to_le_bytes());
        }
        Put::Data(bytes) => {
            values.push(8);
            push_varint(values, bytes.len());
            values.extend(bytes);
        }
        Put::Nil => values.push(9),
        Put::Ref(index) => {
            values.push(10);
            values.extend((*index as u32).to_le_bytes());
        }
    }
}

fn change(object: Id, update: impl FnOnce(&mut Record)) {
    update(
        RECORDS
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .entry(object)
            .or_default(),
    )
}

extern "C" fn recorder_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let mut recorded = record(this);
    recorded.count = ask::<i64>(coder, "decodeIntegerForKey:", "count");
    recorded.int32 = ask::<i32>(coder, "decodeInt32ForKey:", "count");
    recorded.flag = ask::<bool>(coder, "decodeBoolForKey:", "flag");
    recorded.alpha = ask::<f32>(coder, "decodeFloatForKey:", "alpha");
    recorded.size = ask::<f64>(coder, "decodeDoubleForKey:", "size");
    recorded.center = ask::<Point>(coder, "decodeCGPointForKey:", "UICenter");
    recorded.precise = ask::<Point>(coder, "decodeCGPointForKey:", "precise");
    recorded.bounds = ask::<Rect>(coder, "decodeCGRectForKey:", "UIBounds");
    recorded.offset = ask::<Size>(coder, "decodeCGSizeForKey:", "UIShadowOffset");
    let title = ask::<Id>(coder, "decodeObjectForKey:", "title");
    recorded.title = if title == 0 { String::new() } else { string::get(title) };
    recorded.items = collections::array_items(ask::<Id>(coder, "decodeObjectForKey:", "items"))
        .into_iter()
        .map(collections::number_as_i64)
        .collect();
    let table = ask::<Id>(coder, "decodeObjectForKey:", "table");
    recorded.table = collections::dictionary_pairs(table)
        .into_iter()
        .map(|(key, value)| (string::get(key), string::get(value)))
        .collect();
    recorded.shared = ask::<Id>(coder, "decodeObjectForKey:", "shared");
    recorded.image = ask::<Id>(coder, "decodeObjectForKey:", "image");
    recorded.coder = coder;
    recorded.has_count = ask::<bool>(coder, "containsValueForKey:", "count");
    recorded.has_missing = ask::<bool>(coder, "containsValueForKey:", "missing");
    let blob = ask::<Id>(coder, "decodeObjectForKey:", "missing");
    assert_eq!(blob, 0);
    let implementation = runtime::imp_for(coder, runtime::sel("decodeBytesForKey:returnedLength:"))
        .expect("decodeBytesForKey:returnedLength:");
    let decode_method: extern "C" fn(Id, Sel, Id, *mut usize) -> *const u8 =
        unsafe { std::mem::transmute(implementation) };
    let mut length = 0usize;
    let pointer = decode_method(
        coder,
        runtime::sel("decodeBytesForKey:returnedLength:"),
        string::make("blob"),
        &mut length,
    );
    recorded.bytes = if pointer.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec()
    };
    change(this, |old| {
        *old = Record {
            awake_order: old.awake_order,
            ..recorded
        }
    });
    this
}

extern "C" fn recorder_set_partner(this: Id, _: Sel, partner: Id) {
    change(this, |recorded| recorded.partner = partner);
}

extern "C" fn recorder_awake(this: Id, _: Sel) {
    let order = AWAKE_COUNTER.fetch_add(1, Ordering::SeqCst) + 1;
    change(this, |recorded| {
        recorded.awake_order = order;
        recorded.partner_when_woken = recorded.partner;
    });
}

extern "C" fn recorder_add_target(this: Id, _: Sel, target: Id, action: Sel, events: usize) {
    let name = runtime::lock().sel_name(action);
    change(this, |recorded| recorded.targets.push((target, name, events)));
}

extern "C" fn ordered_init_with_coder(this: Id, _: Sel, _coder: Id) -> Id {
    MADE.lock().unwrap().push((this, "initWithCoder:"));
    this
}

extern "C" fn ordered_init(this: Id, _: Sel) -> Id {
    MADE.lock().unwrap().push((this, "init"));
    this
}

/// Defines a test class with an `_extra` ivar at offset 16 and no setter.
fn fielded_class() -> Class {
    let class = object::define_class("NibTestFielded", "NSObject", 24);
    unsafe {
        let read_only = (*(class as *const ClassObject)).data & RO_DATA_MASK;
        if *((read_only + RO_IVARS_OFFSET) as *const usize) == 0 {
            // ivar_list_t { entsize 32, count 1 } + ivar_t { offset*, name, type, alignment 3, size 8 }
            let ivars = leak([
                32 | (1usize << 32),
                leak(16i32),
                leak_cstr("_extra"),
                leak_cstr("@"),
                3 | (8usize << 32),
            ]);
            *((read_only + RO_IVARS_OFFSET) as *mut usize) = ivars;
        }
    }
    class
}
