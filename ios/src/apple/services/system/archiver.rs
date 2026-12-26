//! Apple `NSKeyedArchiver` stand-in writing binary property-list object graphs.
//!
//! Used by `super::register`, `super::encoding`, and `super::archive_tests`. Encodes
//! property-list types in Apple's `$objects`/`$top` layout and custom `NSCoding` objects
//! via `-encodeWithCoder:` while tracking identity so object cycles survive.
//!
//! Uses `super::{encoding, guard, is_kind, new_coder, set_state, state_of, MAX_DEPTH}`,
//! `super::super::extras`, `crate::apple::shared::{counted, object, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::fw::{collections, data, plist, string}`.
//!
//! Main parts, in order: archive constants, `Frame` and `Writer` state, `register`,
//! object-graph encoding (`encode_object`, `archive`), and `NSKeyedArchiver` Objective-C methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::super::extras;
use super::encoding::{guest_memory_at, read_value};
use super::{guard, is_kind, new_coder, set_state, state_of, MAX_DEPTH};
use crate::apple::core_data::collections;
use crate::apple::core_data::data;
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stubs;
use crate::apple::shared::{counted, game_objects};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const KEYED_ARCHIVE_VERSION: i64 = 100_000;
const BINARY_PLIST_FORMAT_VERSION_ONE: usize = 200;
const MAX_CLASS_CHAIN_LENGTH: usize = 64;

static GLOBAL_CLASS_NAMES: Mutex<Option<HashMap<Class, String>>> = Mutex::new(None);

#[derive(Default)]
struct Frame {
    entries: Vec<(String, Value)>,
    /// The next `$n` key for values written without an explicit key.
    unkeyed: usize,
}

struct Writer {
    objects: Vec<Value>,
    classes: HashMap<String, u64>,
    /// Object -> its object number.
    numbers: HashMap<Id, u64>,
    /// The keys of the objects being written, innermost last; the first is `$top`.
    frames: Vec<Frame>,
    data: Id,
    failed: bool,
    finished: bool,
    /// How many objects are being written inside one another.
    depth: usize,
    delegate: Id,
    class_names: HashMap<Class, String>,
}

impl Writer {
    fn new(data: Id) -> Writer {
        Writer {
            objects: vec![Value::String("$null".into())],
            classes: HashMap::new(),
            numbers: HashMap::new(),
            frames: vec![Frame::default()],
            data,
            failed: false,
            finished: false,
            depth: 0,
            delegate: 0,
            class_names: HashMap::new(),
        }
    }

    fn add(&mut self, value: Value) -> u64 {
        self.objects.push(value);
        (self.objects.len() - 1) as u64
    }

    /// Returns or creates the `$classes`/`$classname` table entry for a class chain.
    fn class(&mut self, chain: &[String]) -> u64 {
        if let Some(&number) = self.classes.get(&chain[0]) {
            return number;
        }
        let number = self.add(Value::Dict(vec![
            (
                "$classes".into(),
                Value::Array(chain.iter().map(|name| Value::String(name.clone())).collect()),
            ),
            ("$classname".into(), Value::String(chain[0].clone())),
        ]));
        self.classes.insert(chain[0].clone(), number);
        number
    }

    fn put(&mut self, key: Option<String>, value: Value) {
        let frame = self.frames.last_mut().expect("the top frame stays");
        let key = key.unwrap_or_else(|| {
            frame.unkeyed += 1;
            format!("${}", frame.unkeyed - 1)
        });
        frame.entries.retain(|(existing, _)| *existing != key);
        frame.entries.push((key, value));
    }

    fn archive(&self) -> Value {
        Value::Dict(vec![
            ("$archiver".into(), Value::String("NSKeyedArchiver".into())),
            ("$objects".into(), Value::Array(self.objects.clone())),
            ("$top".into(), Value::Dict(self.frames[0].entries.clone())),
            ("$version".into(), Value::Integer(KEYED_ARCHIVE_VERSION)),
        ])
    }
}

/// Registers `NSKeyedArchiver` class and instance methods.
pub(super) fn register() {
    let archiver = define_class("NSKeyedArchiver", "NSCoder", 16);
    class_methods(
        archiver,
        &[
            ("archiveRootObject:toFile:", archive_root_object as usize),
            ("archivedDataWithRootObject:", archived_data_with_root_object as usize),
            ("setClassName:forClass:", class_set_class_name as usize),
            ("classNameForClass:", class_get_class_name as usize),
        ],
    );
    methods(
        archiver,
        &[
            ("initForWritingWithMutableData:", writer_init as usize),
            ("delegate", archiver_delegate as usize),
            ("setDelegate:", archiver_set_delegate as usize),
            ("setClassName:forClass:", instance_set_class_name as usize),
            ("classNameForClass:", instance_get_class_name as usize),
            ("encodeObject:forKey:", encode_object_for_key as usize),
            ("encodeConditionalObject:forKey:", encode_object_for_key as usize),
            ("encodeObject:", encode_object_unkeyed as usize),
            ("encodeRootObject:", encode_object_unkeyed as usize),
            ("encodeBool:forKey:", encode_bool as usize),
            ("encodeInt:forKey:", encode_int32 as usize),
            ("encodeInt32:forKey:", encode_int32 as usize),
            ("encodeInteger:forKey:", encode_int64 as usize),
            ("encodeInt64:forKey:", encode_int64 as usize),
            ("encodeFloat:forKey:", encode_float as usize),
            ("encodeDouble:forKey:", encode_double as usize),
            ("encodeBytes:length:forKey:", encode_bytes_for_key as usize),
            ("encodeValueOfObjCType:at:", encode_value_of_type as usize),
            ("finishEncoding", finish_encoding as usize),
            ("failWithError:", fail_with_error as usize),
            ("outputFormat", output_format as usize),
            ("setOutputFormat:", stubs::ignore_integer as usize),
            ("allowsKeyedCoding", stubs::return_true as usize),
        ],
    );
}

/// Encodes `object` and its reachable graph into `coder`'s archive, returning its UID.
///
/// Returns `0` (`$null`) and marks the archive failed if an object exceeds `MAX_DEPTH`
/// or does not adopt `NSCoding`.
pub(super) fn encode_object(coder: Id, object: Id) -> u64 {
    let Some(state) = writer_of(coder) else { return 0 };
    if object == 0 {
        return 0;
    }
    {
        let writer = guard(state);
        if writer.failed || writer.finished {
            return 0;
        }
        if let Some(&number) = writer.numbers.get(&object) {
            return number;
        }
    }
    if super::secure_archives::requires_secure_coding(coder) {
        let class = runtime::lock().class_of(object);
        if !super::secure_archives::supports_secure_coding(class) {
            let explicit = {
                let mut writer = guard(state);
                writer.failed = true;
                writer.data != 0
            };
            if explicit {
                collections::raise_named(
                    "NSInvalidArchiveOperationException",
                    "An object does not support secure coding.".into(),
                );
            }
            return 0;
        }
    }
    let plain = if string::is_string(object) && !is_kind(object, "NSMutableString") {
        Some(Value::String(string::get(object)))
    } else if collections::is_number(object) && !is_kind(object, "NSDecimalNumber") {
        Some(plist::number_value(object))
    } else if data::is_data(object) && !is_kind(object, "NSMutableData") {
        Some(Value::Data(data::bytes(object)))
    } else {
        None
    };
    if let Some(value) = plain {
        let mut writer = guard(state);
        let number = writer.add(value);
        writer.numbers.insert(object, number);
        return number;
    }
    // Numbered before its parts, so a part pointing back finds it.
    let at = {
        let mut writer = guard(state);
        if writer.depth >= MAX_DEPTH {
            writer.failed = true;
            drop(writer);
            crate::log!("NSKeyedArchiver: objects nested too deep; not written");
            return 0;
        }
        writer.depth += 1;
        let at = writer.add(Value::String(String::new()));
        writer.numbers.insert(object, at);
        at
    };
    let references = |items: Vec<Id>| {
        Value::Array(
            items
                .into_iter()
                .map(|item| Value::Uid(encode_object(coder, item)))
                .collect(),
        )
    };
    let written: Option<(Vec<(String, Value)>, Vec<String>)> = if string::is_string(object) {
        Some((
            vec![("NS.string".into(), Value::String(string::get(object)))],
            chain(&["NSMutableString", "NSString", "NSObject"]),
        ))
    } else if data::is_data(object) {
        Some((
            vec![("NS.data".into(), Value::Data(data::bytes(object)))],
            chain(&["NSMutableData", "NSData", "NSObject"]),
        ))
    } else if is_kind(object, "NSDate") {
        Some((
            vec![("NS.time".into(), Value::Real(extras::date_value(object)))],
            chain(&["NSDate", "NSObject"]),
        ))
    } else if is_kind(object, "NSNull") {
        Some((Vec::new(), chain(&["NSNull", "NSObject"])))
    } else if collections::is_dictionary(object) {
        let (keys, values): (Vec<Id>, Vec<Id>) = collections::dictionary_pairs(object).into_iter().unzip();
        let names: &[&str] = if is_kind(object, "NSMutableDictionary") {
            &["NSMutableDictionary", "NSDictionary", "NSObject"]
        } else {
            &["NSDictionary", "NSObject"]
        };
        Some((
            vec![
                ("NS.keys".into(), references(keys)),
                ("NS.objects".into(), references(values)),
            ],
            chain(names),
        ))
    } else if collections::is_array(object) {
        let names: &[&str] = if is_kind(object, "NSMutableArray") {
            &["NSMutableArray", "NSArray", "NSObject"]
        } else {
            &["NSArray", "NSObject"]
        };
        Some((
            vec![("NS.objects".into(), references(collections::array_items(object)))],
            chain(names),
        ))
    } else if is_kind(object, "NSOrderedSet") {
        let names: &[&str] = if is_kind(object, "NSMutableOrderedSet") {
            &["NSMutableOrderedSet", "NSOrderedSet", "NSObject"]
        } else {
            &["NSOrderedSet", "NSObject"]
        };
        let entries = collections::array_items(runtime::send(object, "array", &[]))
            .into_iter()
            .enumerate()
            .map(|(index, member)| (format!("NS.object.{index}"), Value::Uid(encode_object(coder, member))))
            .collect();
        Some((entries, chain(names)))
    } else if is_set(object) {
        let names: &[&str] = if is_kind(object, "NSMutableSet") {
            &["NSMutableSet", "NSSet", "NSObject"]
        } else {
            &["NSSet", "NSObject"]
        };
        Some((
            vec![(
                "NS.objects".into(),
                references(collections::array_items(runtime::send(object, "allObjects", &[]))),
            )],
            chain(names),
        ))
    } else if runtime::responds(object, "encodeWithCoder:") {
        guard(state).frames.push(Frame::default());
        runtime::send(object, "encodeWithCoder:", &[coder]);
        let entries = guard(state).frames.pop().map(|frame| frame.entries).unwrap_or_default();
        Some((entries, class_chain(coder, object)))
    } else {
        // Apple raises here (the object doesn't adopt NSCoding).
        crate::log!(
            "NSKeyedArchiver: a {} can't be saved (no -encodeWithCoder:)",
            string::describe_class_of(object)
        );
        None
    };
    let mut writer = guard(state);
    writer.depth -= 1;
    match written {
        Some((mut entries, names)) => {
            let class = writer.class(&names);
            entries.push(("$class".into(), Value::Uid(class)));
            writer.objects[at as usize] = Value::Dict(entries);
            at
        }
        None => {
            writer.failed = true;
            writer.numbers.insert(object, 0);
            0
        }
    }
}

/// Builds a keyed archive property list for `object`, or `None` if encoding failed.
pub(super) fn archive(object: Id) -> Option<Value> {
    archive_with_security(object, false)
}

pub(super) fn archive_with_security(object: Id, secure: bool) -> Option<Value> {
    let coder = new_coder("NSKeyedArchiver");
    set_state(coder, Writer::new(0));
    if secure {
        runtime::send(coder, "setRequiresSecureCoding:", &[1]);
    }
    let root = encode_object(coder, object);
    let state = writer_of(coder)?;
    let mut writer = guard(state);
    writer.put(Some("root".into()), Value::Uid(root));
    (!writer.failed).then(|| writer.archive())
}

fn writer_of(coder: Id) -> Option<&'static Mutex<Writer>> {
    let state = state_of(coder);
    if state.is_none() {
        crate::log!("NSKeyedArchiver: written to before -initForWritingWithMutableData:; ignored");
    }
    state
}

fn chain(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn mapped_class_name(coder: Id, class: Class) -> Option<String> {
    if let Some(state) = state_of::<Writer>(coder) {
        if let Some(name) = guard(state).class_names.get(&class).cloned() {
            return Some(name);
        }
    }
    guard(&GLOBAL_CLASS_NAMES)
        .as_ref()
        .and_then(|table| table.get(&class).cloned())
}

/// Collects an object's archive class (via `-classForKeyedArchiver` and class-name maps) and chain.
fn class_chain(coder: Id, object: Id) -> Vec<String> {
    let mut output = Vec::new();
    let mut class = match runtime::send(object, "classForKeyedArchiver", &[]) {
        0 => runtime::lock().class_of(object),
        named => named,
    };
    while class != 0 && output.len() < MAX_CLASS_CHAIN_LENGTH {
        let name = mapped_class_name(coder, class).unwrap_or_else(|| runtime::lock().class_name(class));
        output.push(name);
        class = runtime::send(class, "superclass", &[]);
    }
    output
}

fn is_set(object: Id) -> bool {
    is_kind(object, "NSSet")
}

fn put(coder: Id, key: Id, value: Value) {
    let key = string::get(key);
    if let Some(state) = writer_of(coder) {
        guard(state).put(Some(key), value);
    }
}

extern "C" fn writer_init(this: Id, _: Sel, target_data: Id) -> Id {
    set_state(this, Writer::new(target_data));
    this
}

extern "C" fn encode_object_for_key(this: Id, _: Sel, object: Id, key: Id) {
    let number = encode_object(this, object);
    put(this, key, Value::Uid(number));
}

extern "C" fn encode_object_unkeyed(this: Id, _: Sel, object: Id) {
    let number = encode_object(this, object);
    if let Some(state) = writer_of(this) {
        guard(state).put(None, Value::Uid(number));
    }
}

extern "C" fn encode_bool(this: Id, _: Sel, value: u8, key: Id) {
    put(this, key, Value::Bool(value != 0));
}

extern "C" fn encode_int32(this: Id, _: Sel, value: i64, key: Id) {
    put(this, key, Value::Integer(value as i32 as i64));
}

extern "C" fn encode_int64(this: Id, _: Sel, value: i64, key: Id) {
    put(this, key, Value::Integer(value));
}

extern "C" fn encode_float(this: Id, _: Sel, value: f32, key: Id) {
    put(this, key, Value::Real(value as f64));
}

extern "C" fn encode_double(this: Id, _: Sel, value: f64, key: Id) {
    put(this, key, Value::Real(value));
}

extern "C" fn encode_bytes_for_key(this: Id, _: Sel, bytes: *const u8, length: usize, key: Id) {
    let slice = if bytes.is_null() || length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec()
    };
    put(this, key, Value::Data(slice));
}

extern "C" fn archiver_delegate(this: Id, _: Sel) -> Id {
    state_of::<Writer>(this).map_or(0, |state| guard(state).delegate)
}

extern "C" fn archiver_set_delegate(this: Id, _: Sel, delegate: Id) {
    game_objects::note_named(delegate);
    if let Some(state) = writer_of(this) {
        guard(state).delegate = delegate;
    }
}

extern "C" fn class_set_class_name(_: Class, _: Sel, coded_name: Id, target_class: Class) {
    if target_class == 0 {
        return;
    }
    let name = (coded_name != 0).then(|| string::get(coded_name));
    let mut table = guard(&GLOBAL_CLASS_NAMES);
    let map = table.get_or_insert_with(HashMap::new);
    match name {
        None => {
            map.remove(&target_class);
        }
        Some(name) => {
            map.insert(target_class, name);
        }
    }
}

extern "C" fn class_get_class_name(_: Class, _: Sel, target_class: Class) -> Id {
    let name = guard(&GLOBAL_CLASS_NAMES)
        .as_ref()
        .and_then(|map| map.get(&target_class).cloned());
    name.map_or(0, |name| string::make(&name))
}

extern "C" fn instance_set_class_name(this: Id, _: Sel, coded_name: Id, target_class: Class) {
    if target_class == 0 {
        return;
    }
    let name = (coded_name != 0).then(|| string::get(coded_name));
    if let Some(state) = writer_of(this) {
        let mut writer = guard(state);
        match name {
            None => {
                writer.class_names.remove(&target_class);
            }
            Some(name) => {
                writer.class_names.insert(target_class, name);
            }
        }
    }
}

extern "C" fn instance_get_class_name(this: Id, _: Sel, target_class: Class) -> Id {
    state_of::<Writer>(this)
        .and_then(|state| guard(state).class_names.get(&target_class).cloned())
        .map_or(0, |name| string::make(&name))
}

extern "C" fn encode_value_of_type(this: Id, _: Sel, kind: *const libc::c_char, at: usize) {
    if kind.is_null() || at == 0 {
        return;
    }
    let code = unsafe { std::ffi::CStr::from_ptr(kind) }.to_string_lossy().into_owned();
    let value = read_value(this, &code, at, guest_memory_at(at));
    if let Some(state) = writer_of(this) {
        guard(state).put(None, value);
    }
}

extern "C" fn finish_encoding(this: Id, _: Sel) {
    let Some(state) = writer_of(this) else { return };
    let (target_data, archive) = {
        let mut writer = guard(state);
        if writer.failed || writer.finished || writer.depth != 0 {
            return;
        }
        writer.finished = true;
        (writer.data, writer.archive())
    };
    if target_data != 0 {
        let bytes = plist::to_binary(&archive);
        runtime::send(target_data, "appendData:", &[data::make(&bytes)]);
    }
}

pub(super) fn failed(coder: Id) -> bool {
    writer_of(coder).is_some_and(|state| guard(state).failed)
}

extern "C" fn fail_with_error(coder: Id, _: Sel, error: Id) {
    if error != 0 {
        if let Some(state) = writer_of(coder) {
            guard(state).failed = true;
        }
    }
}

/// Returns `NSPropertyListBinaryFormat_v1_0`, matching the archiver's output format.
extern "C" fn output_format(_this: Id, _: Sel) -> usize {
    BINARY_PLIST_FORMAT_VERSION_ONE
}

extern "C" fn archive_root_object(_: Class, _: Sel, object: Id, path: Id) -> bool {
    let path = string::get(path);
    match archive(object) {
        Some(value) => {
            crate::apple::core_data::files::save_atomically(std::path::Path::new(&path), &plist::to_binary(&value))
                .is_ok()
        }
        None => {
            crate::log!("NSKeyedArchiver: {path} not written");
            false
        }
    }
}

extern "C" fn archived_data_with_root_object(_: Class, _: Sel, object: Id) -> Id {
    match archive(object) {
        Some(value) => counted::autorelease(data::make(&plist::to_binary(&value))),
        None => 0,
    }
}
