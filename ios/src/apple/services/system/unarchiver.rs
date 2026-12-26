//! Apple `NSKeyedUnarchiver` stand-in reconstructing archived object graphs.
//!
//! Used by `super::register`, `super::encoding`, and `super::archive_tests`. Rebuilds
//! property-list containers, dates, data blobs, and custom `NSCoding` classes via
//! `-initWithCoder:` and `-awakeAfterUsingCoder:` while preserving reference cycles.
//!
//! Uses `super::{encoding, guard, new_coder, set_state, take_state, state_of, MAX_DEPTH}`,
//! `super::super::extras`, `crate::apple::shared::{object, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::fw::{collections, data, plist, string}`.
//!
//! Main parts, in order: plain-class table, `ReadFrame` and `Reader` state, `register`,
//! object-graph decoding (`unarchive`, `decode_object`, `entry_*`), and Objective-C methods.

use std::collections::HashMap;
use std::sync::Mutex;

#[path = "unarchiver_classes.rs"]
mod unarchiver_classes;

use super::super::extras;
use super::encoding::{guest_memory_at, write_value};
use super::saved_classes::{maker_of, named_class, own_class};
use super::saved_entries::numbered;
use super::{guard, new_coder, set_state, state_of, take_state, MAX_DEPTH};
use crate::apple::core_data::collections;
use crate::apple::core_data::data;
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{numbers, Point, Rect, Size};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stubs;
use crate::apple::shared::{counted, game_objects};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use unarchiver_classes::{decode_custom, mapped_class, validate_class};

/// Classes reconstructed from their archive layout rather than `-initWithCoder:`.
const PLAIN_CLASSES: [&str; 15] = [
    "NSDictionary",
    "NSMutableDictionary",
    "NSArray",
    "NSMutableArray",
    "NSSet",
    "NSMutableSet",
    "NSOrderedSet",
    "NSMutableOrderedSet",
    "NSString",
    "NSMutableString",
    "NSDate",
    "NSData",
    "NSMutableData",
    "NSNull",
    "NSObject",
];

struct ReadFrame {
    /// The object whose keys are read; `None` for `$top`.
    object: Option<u64>,
    unkeyed: usize,
}

struct Reader {
    objects: Vec<Value>,
    top: Value,
    made: HashMap<u64, Id>,
    frames: Vec<ReadFrame>,
    /// How many objects are being read inside one another.
    depth: usize,
    /// Plain containers being filled, and whether a member pointed back at one.
    open: HashMap<u64, bool>,
    failed: bool,
    report_exceptions: bool,
    returning_error: usize,
    error: Id,
    allowed_classes: Vec<Vec<Class>>,
    delegate: Id,
    class_map: HashMap<String, Class>,
    kept_bytes: Vec<Id>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        for holder in self.kept_bytes.drain(..) {
            if holder != 0 {
                counted::release(holder);
            }
        }
    }
}

static GLOBAL_CLASS_MAP: Mutex<Option<HashMap<String, Class>>> = Mutex::new(None);

/// Registers `NSKeyedUnarchiver` class and instance methods.
pub(super) fn register() {
    let unarchiver = define_class("NSKeyedUnarchiver", "NSCoder", 16);
    class_methods(
        unarchiver,
        &[
            ("unarchiveObjectWithFile:", unarchive_object_with_file as usize),
            ("unarchiveObjectWithData:", unarchive_object_with_data as usize),
            ("setClass:forClassName:", class_set_class as usize),
            ("classForClassName:", class_get_class as usize),
        ],
    );
    methods(
        unarchiver,
        &[
            ("initForReadingWithData:", reader_init as usize),
            ("delegate", unarchiver_delegate as usize),
            ("setDelegate:", unarchiver_set_delegate as usize),
            ("setClass:forClassName:", instance_set_class as usize),
            ("classForClassName:", instance_get_class as usize),
            ("decodeObjectForKey:", decode_object_for_key as usize),
            ("decodeCGPointForKey:", decode_point_for_key as usize),
            ("decodeCGSizeForKey:", decode_size_for_key as usize),
            ("decodeCGRectForKey:", decode_rect_for_key as usize),
            ("decodeObjectOfClass:forKey:", decode_object_of_class_for_key as usize),
            ("decodeObjectOfClasses:forKey:", decode_object_of_classes_for_key as usize),
            ("allowedClasses", allowed_classes as usize),
            ("decodeObject", decode_object_unkeyed as usize),
            ("containsValueForKey:", contains_value_for_key as usize),
            ("decodeBoolForKey:", decode_bool as usize),
            ("decodeIntForKey:", decode_int32 as usize),
            ("decodeInt32ForKey:", decode_int32 as usize),
            ("decodeIntegerForKey:", decode_int64 as usize),
            ("decodeInt64ForKey:", decode_int64 as usize),
            ("decodeFloatForKey:", decode_float as usize),
            ("decodeDoubleForKey:", decode_double as usize),
            ("decodeBytesForKey:returnedLength:", decode_bytes_for_key as usize),
            ("decodeValueOfObjCType:at:", decode_value_of_type as usize),
            ("finishDecoding", finish_decoding as usize),
            ("dealloc", reader_dealloc as usize),
            ("allowsKeyedCoding", stubs::return_true as usize),
        ],
    );
}

/// Unarchives the root object of a keyed archive, or `None` on invalid or runaway input.
pub(super) fn unarchive(value: &Value) -> Option<Id> {
    let reader = reader_for(value.clone())?;
    let root = reader.top.get("root").or_else(|| match &reader.top {
        Value::Dict(entries) => entries.first().map(|(_, entry_value)| entry_value),
        _ => None,
    })?;
    let root = root.as_uid()?;
    let coder = new_coder("NSKeyedUnarchiver");
    set_state(coder, reader);
    let object = decode_object(coder, root);
    let failed = reader_of(coder).is_some_and(|state| guard(state).failed);
    finish_decoding(coder, 0);
    (!failed && (object != 0 || root == 0)).then_some(object)
}

/// A coder at the outermost entries of an archive, where `classes` stand in for the classes of these names.
pub(super) fn open_reader(value: Value, classes: &[(&str, Class)]) -> Option<Id> {
    let mut reader = reader_for(value)?;
    let named = classes.iter().map(|&(name, class)| (name.to_string(), class));
    reader.class_map.extend(named);
    let coder = new_coder("NSKeyedUnarchiver");
    set_state(coder, reader);
    Some(coder)
}

/// Lets go of an archive that `open_reader` opened.
pub(super) fn close_reader(coder: Id) {
    drop(take_state::<Reader>(coder));
}

/// What an entry stands for: a reference is looked up. `None` for nil.
pub(super) fn followed(coder: Id, entry: Value) -> Option<Value> {
    let Some(number) = entry.as_uid() else {
        return Some(entry);
    };
    let reader = guard(reader_of(coder)?);
    let value = reader.objects.get(number as usize)?;
    let is_nil = number == 0 && matches!(value, Value::String(text) if text == "$null");
    (!is_nil).then(|| value.clone())
}

pub(super) fn outermost_entries(coder: Id) -> Option<Value> {
    Some(guard(reader_of(coder)?).top.clone())
}

/// The class of a saved object, or of the one that is read now.
pub(super) fn saved_class_name(coder: Id, object: Option<&Value>) -> Option<String> {
    let reader = guard(reader_of(coder)?);
    let object = match object {
        Some(object) => object,
        None => reader.objects.get(reader.frames.last()?.object? as usize)?,
    };
    let class = reader.objects.get(object.get("$class")?.as_uid()? as usize)?;
    match class.get("$classname")? {
        Value::String(name) => Some(name.clone()),
        _ => None,
    }
}

pub(super) fn entry_object(coder: Id, value: Option<Value>) -> Id {
    match value {
        Some(value) => match value.as_uid() {
            Some(number) => decode_object(coder, number),
            None if super::secure_archives::requires_secure_coding(coder) => {
                fail_read(coder, "The encoded value is not an object reference.")
            }
            None => 0,
        },
        None => 0,
    }
}

pub(super) fn entry_integer(value: Option<Value>) -> i64 {
    match value {
        Some(Value::Integer(number)) => number,
        Some(Value::Unsigned(number)) => number as i64,
        Some(Value::Real(real)) => real as i64,
        Some(Value::Bool(flag)) => flag as i64,
        _ => 0,
    }
}

pub(super) fn entry_real(value: Option<Value>) -> f64 {
    match value {
        Some(Value::Integer(number)) => number as f64,
        Some(Value::Unsigned(number)) => number as f64,
        Some(Value::Real(real)) => real,
        Some(Value::Bool(flag)) => flag as i64 as f64,
        _ => 0.0,
    }
}

fn reader_of(coder: Id) -> Option<&'static Mutex<Reader>> {
    if coder == 0 {
        return None;
    }
    let state = state_of(coder);
    if state.is_none() {
        crate::log!("NSKeyedUnarchiver: read before -initForReadingWithData:; nothing");
    }
    state
}

/// Builds a `Reader` for a keyed archive property list, or `None` if it is not one.
fn reader_for(value: Value) -> Option<Reader> {
    let Some(Value::Array(objects)) = value.get("$objects") else {
        crate::log!("NSKeyedUnarchiver: not a keyed archive");
        return None;
    };
    let top = value.get("$top")?.clone();
    Some(Reader {
        objects: objects.clone(),
        top,
        made: HashMap::new(),
        frames: vec![ReadFrame {
            object: None,
            unkeyed: 0,
        }],
        depth: 0,
        open: HashMap::new(),
        failed: false,
        report_exceptions: false,
        returning_error: 0,
        error: 0,
        allowed_classes: Vec::new(),
        delegate: 0,
        class_map: HashMap::new(),
        kept_bytes: Vec::new(),
    })
}

pub(super) fn failed(coder: Id) -> bool {
    reader_of(coder).is_some_and(|state| guard(state).failed)
}

pub(super) fn decoding_error(coder: Id) -> Id {
    reader_of(coder).map_or(0, |state| guard(state).error)
}

pub(super) fn returning_error(coder: Id, decode: impl FnOnce() -> Id) -> Id {
    let Some(state) = reader_of(coder) else { return 0 };
    guard(state).returning_error += 1;
    let made = decode();
    guard(state).returning_error -= 1;
    made
}

pub(super) fn remember_error(coder: Id, error: Id, reason: &str) -> Id {
    let Some(state) = reader_of(coder) else { return 0 };
    let report_exceptions = {
        let mut reader = guard(state);
        if reader.failed {
            return 0;
        }
        reader.failed = true;
        reader.error = error;
        reader.report_exceptions && reader.returning_error == 0
    };
    if report_exceptions && runtime::send(coder, "decodingFailurePolicy", &[]) == 0 {
        collections::raise_named("NSInvalidUnarchiveOperationException", reason.into());
    }
    0
}

fn fail_read(coder: Id, reason: &str) -> Id {
    if failed(coder) {
        return 0;
    }
    let error = extras::error("NSCocoaErrorDomain", super::secure_archives::READ_CORRUPT_ERROR, reason);
    remember_error(coder, error, reason)
}

/// Decodes object `number` from `coder`'s archive once, returning `0` on nil or error.
fn decode_object(coder: Id, number: u64) -> Id {
    let Some(state) = reader_of(coder) else { return 0 };
    let (value, class, cached) = {
        let reader = guard(state);
        if reader.failed {
            return 0;
        }
        let Some(value) = reader.objects.get(number as usize).cloned() else {
            drop(reader);
            return fail_read(coder, "The archive contains an invalid object reference.");
        };
        // As in encode_object: plain strings and numbers don't count.
        let cached = reader.made.get(&number).copied();
        if cached.is_none() && matches!(value, Value::Dict(_)) && reader.depth >= MAX_DEPTH {
            drop(reader);
            return fail_read(coder, "The archive contains objects nested too deeply.");
        }
        let class = value
            .get("$class")
            .and_then(Value::as_uid)
            .and_then(|class_uid| reader.objects.get(class_uid as usize).cloned());
        (value, class, cached)
    };
    if let Some(made) = cached {
        let class = if made == 0 { 0 } else { runtime::lock().class_of(made) };
        if made != 0 && !validate_class(coder, class, false) {
            return 0;
        }
        if let Some(looped) = guard(state).open.get_mut(&number) {
            *looped = true;
        }
        return made;
    }
    let remember = |object: Id| {
        guard(state).made.insert(number, object);
        object
    };
    let made = match &value {
        Value::String(text) if number == 0 && text == "$null" => 0,
        Value::String(text) => string::make(text),
        Value::Integer(integer) => collections::number_int(*integer),
        Value::Unsigned(integer) => collections::number_unsigned(*integer),
        Value::Real(real) => collections::number_float(*real),
        Value::Bool(flag) => collections::number_bool(*flag),
        Value::Data(bytes) => data::make(bytes),
        Value::Date(seconds) => extras::date(*seconds),
        Value::Dict(_) => {
            let Some(class) = class else { return fail_read(coder, "The object's class reference is missing.") };
            let Some(Value::String(name)) = class.get("$classname") else {
                return fail_read(coder, "The object's class name is missing.");
            };
            if mapped_class(state, name) != 0 || !PLAIN_CLASSES.contains(&name.as_str()) {
                return decode_custom(coder, state, number, &class, name);
            }
            if !validate_class(coder, runtime::class_named(name), true) {
                return 0;
            }
            let mutable = name.starts_with("NSMutable");
            let made = match name.trim_start_matches("NSMutable").trim_start_matches("NS") {
                kind @ ("Dictionary" | "Array" | "Set" | "OrderedSet") => {
                    return decode_container(coder, state, number, &value, kind, mutable);
                }
                "String" => match value.get("NS.string").cloned().and_then(|entry| followed(coder, entry)) {
                    Some(Value::String(text)) => string::make(&text),
                    _ => string::make(""),
                },
                "Date" => match value.get("NS.time") {
                    Some(Value::Real(seconds)) => extras::date(*seconds),
                    Some(Value::Integer(seconds)) => extras::date(*seconds as f64),
                    _ => extras::date(0.0),
                },
                "Data" => match value.get("NS.data").or_else(|| value.get("NS.bytes")).cloned().and_then(|entry| followed(coder, entry)) {
                    Some(Value::Data(bytes)) => data::make(&bytes),
                    _ => data::make(&[]),
                },
                "Null" => runtime::send(runtime::class_named("NSNull"), "null", &[]),
                _ => return decode_custom(coder, state, number, &class, name),
            };
            if mutable {
                runtime::send(made, "mutableCopy", &[])
            } else {
                made
            }
        }
        _ => return fail_read(coder, "The archive contains an invalid object."),
    };
    if made != 0 && !matches!(&value, Value::Dict(_)) {
        let class = runtime::lock().class_of(made);
        if !validate_class(coder, class, false) {
            return 0;
        }
    }
    remember(made)
}

/// Decodes a dictionary, array, or set while registering it early to support self-cycles.
fn decode_container(coder: Id, state: &Mutex<Reader>, number: u64, value: &Value, kind: &str, mutable: bool) -> Id {
    let class = match kind {
        "Dictionary" => "NSMutableDictionary",
        "Array" => "NSMutableArray",
        "OrderedSet" => "NSMutableOrderedSet",
        _ => "NSMutableSet",
    };
    let made = runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    {
        let mut reader = guard(state);
        reader.made.insert(number, made);
        reader.open.insert(number, false);
        reader.depth += 1;
    }
    // Some writers put every member into an entry of its own.
    let list = |key: &str| -> Vec<Id> {
        let items = match value.get(key) {
            Some(Value::Array(items)) => items.clone(),
            _ => numbered(value, key.trim_end_matches('s')),
        };
        let objects = items.iter().map(|item| item.as_uid());
        objects
            .map(|number| number.map_or(0, |number| decode_object(coder, number)))
            .collect()
    };
    if kind == "Dictionary" {
        for (key, item) in list("NS.keys").into_iter().zip(list("NS.objects")) {
            if key != 0 && item != 0 {
                runtime::send(made, "setObject:forKey:", &[item, key]);
            }
        }
    } else {
        for item in list("NS.objects").into_iter().filter(|&item| item != 0) {
            runtime::send(made, "addObject:", &[item]);
        }
    }
    let looped = {
        let mut reader = guard(state);
        reader.depth -= 1;
        reader.open.remove(&number).unwrap_or(false)
    };
    // An immutable one comes back immutable, unless a member holds it (the
    // member has this very object).
    if failed(coder) {
        return 0;
    }
    if mutable || looped {
        return made;
    }
    let copy = runtime::send(made, "copy", &[]);
    guard(state).made.insert(number, copy);
    copy
}


/// Reads the entry for `key` (or the next sequential `$n` when `None`) in the active frame.
pub(super) fn read_entry(coder: Id, key: Option<String>) -> Option<Value> {
    let state = reader_of(coder)?;
    let mut reader = guard(state);
    if reader.failed {
        return None;
    }
    let (key, object) = {
        let frame = reader.frames.last_mut()?;
        let key = key.unwrap_or_else(|| {
            frame.unkeyed += 1;
            format!("${}", frame.unkeyed - 1)
        });
        (key, frame.object)
    };
    let holder = match object {
        Some(number) => reader.objects.get(number as usize)?,
        None => &reader.top,
    };
    holder.get(&key).cloned()
}

fn key_entry(this: Id, key: Id) -> Option<Value> {
    read_entry(this, Some(string::get(key)))
}

extern "C" fn reader_init(this: Id, _: Sel, source_data: Id) -> Id {
    match plist::parse(&data::bytes(source_data)).and_then(reader_for) {
        Some(mut reader) => {
            reader.report_exceptions = true;
            set_state(this, reader);
            this
        }
        // Apple raises NSInvalidArgumentException for data that isn't an archive.
        None => 0,
    }
}

extern "C" fn decode_object_for_key(this: Id, _: Sel, key: Id) -> Id {
    entry_object(this, key_entry(this, key))
}

extern "C" fn decode_point_for_key(this: Id, selector: Sel, key: Id) -> Point {
    let [x, y] = numbers(&string::get(decode_object_for_key(this, selector, key)));
    Point { x, y }
}

extern "C" fn decode_size_for_key(this: Id, selector: Sel, key: Id) -> Size {
    let [width, height] = numbers(&string::get(decode_object_for_key(this, selector, key)));
    Size { width, height }
}

extern "C" fn decode_rect_for_key(this: Id, selector: Sel, key: Id) -> Rect {
    let [x, y, width, height] = numbers(&string::get(decode_object_for_key(this, selector, key)));
    Rect::new(x, y, width, height)
}

extern "C" fn decode_object_of_class_for_key(this: Id, _: Sel, class: Id, key: Id) -> Id {
    decode_with_classes(this, vec![class], key)
}

extern "C" fn decode_object_of_classes_for_key(this: Id, _: Sel, classes: Id, key: Id) -> Id {
    decode_with_classes(this, super::secure_archives::class_list(this, classes), key)
}

pub(super) fn decode_with_classes(this: Id, classes: Vec<Class>, key: Id) -> Id {
    let Some(state) = reader_of(this) else { return 0 };
    if !super::secure_archives::requires_secure_coding(this) {
        return entry_object(this, key_entry(this, key));
    }
    guard(state).allowed_classes.push(classes);
    let made = entry_object(this, key_entry(this, key));
    guard(state).allowed_classes.pop();
    made
}

extern "C" fn allowed_classes(this: Id, _: Sel) -> Id {
    let classes = reader_of(this).and_then(|state| guard(state).allowed_classes.last().cloned());
    classes.map_or(0, |classes| {
        runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[collections::array_from(&classes)])
    })
}

extern "C" fn decode_object_unkeyed(this: Id, _: Sel) -> Id {
    entry_object(this, read_entry(this, None))
}

extern "C" fn contains_value_for_key(this: Id, _: Sel, key: Id) -> bool {
    key_entry(this, key).is_some()
}

extern "C" fn decode_bool(this: Id, _: Sel, key: Id) -> bool {
    entry_integer(key_entry(this, key)) != 0
}

extern "C" fn decode_int32(this: Id, _: Sel, key: Id) -> i32 {
    entry_integer(key_entry(this, key)) as i32
}

extern "C" fn decode_int64(this: Id, _: Sel, key: Id) -> i64 {
    entry_integer(key_entry(this, key))
}

extern "C" fn decode_float(this: Id, _: Sel, key: Id) -> f32 {
    entry_real(key_entry(this, key)) as f32
}

extern "C" fn decode_double(this: Id, _: Sel, key: Id) -> f64 {
    entry_real(key_entry(this, key))
}

extern "C" fn decode_bytes_for_key(this: Id, _: Sel, key: Id, returned_length: *mut usize) -> *const u8 {
    match key_entry(this, key).and_then(|entry| followed(this, entry)) {
        Some(Value::Data(bytes)) => {
            if !returned_length.is_null() {
                unsafe { *returned_length = bytes.len() };
            }
            if bytes.is_empty() {
                return std::ptr::null();
            }
            let holder = data::make(&bytes);
            if let Some(state) = state_of::<Reader>(this) {
                guard(state).kept_bytes.push(holder);
            } else {
                counted::autorelease(holder);
            }
            runtime::send(holder, "bytes", &[]) as *const u8
        }
        _ => {
            if !returned_length.is_null() {
                unsafe { *returned_length = 0 };
            }
            std::ptr::null()
        }
    }
}

/// The holders of bytes the game got pointers to.
fn take_kept_bytes(coder: Id) -> impl Iterator<Item = Id> {
    let kept = state_of::<Reader>(coder).map(|state| std::mem::take(&mut guard(state).kept_bytes));
    kept.unwrap_or_default().into_iter().filter(|&holder| holder != 0)
}

extern "C" fn finish_decoding(this: Id, _: Sel) {
    for holder in take_kept_bytes(this) {
        counted::autorelease(holder);
    }
}

extern "C" fn reader_dealloc(this: Id, _: Sel) {
    take_kept_bytes(this).for_each(counted::release);
}

extern "C" fn unarchiver_delegate(this: Id, _: Sel) -> Id {
    state_of::<Reader>(this).map_or(0, |state| guard(state).delegate)
}

extern "C" fn unarchiver_set_delegate(this: Id, _: Sel, delegate: Id) {
    game_objects::note_named(delegate);
    if let Some(state) = reader_of(this) {
        guard(state).delegate = delegate;
    }
}

extern "C" fn class_set_class(_: Class, _: Sel, target_class: Class, coded_name: Id) {
    if coded_name == 0 {
        return;
    }
    let name = string::get(coded_name);
    let mut table = guard(&GLOBAL_CLASS_MAP);
    let map = table.get_or_insert_with(HashMap::new);
    if target_class == 0 {
        map.remove(&name);
    } else {
        map.insert(name, target_class);
    }
}

extern "C" fn class_get_class(_: Class, _: Sel, coded_name: Id) -> Class {
    if coded_name == 0 {
        return 0;
    }
    let name = string::get(coded_name);
    guard(&GLOBAL_CLASS_MAP)
        .as_ref()
        .and_then(|map| map.get(&name).copied())
        .unwrap_or(0)
}

extern "C" fn instance_set_class(this: Id, _: Sel, target_class: Class, coded_name: Id) {
    if coded_name == 0 {
        return;
    }
    if let Some(state) = reader_of(this) {
        let name = string::get(coded_name);
        let mut reader = guard(state);
        if target_class == 0 {
            reader.class_map.remove(&name);
        } else {
            reader.class_map.insert(name, target_class);
        }
    }
}

extern "C" fn instance_get_class(this: Id, _: Sel, coded_name: Id) -> Class {
    if coded_name == 0 {
        return 0;
    }
    let name = string::get(coded_name);
    state_of::<Reader>(this)
        .and_then(|state| guard(state).class_map.get(&name).copied())
        .unwrap_or(0)
}

extern "C" fn decode_value_of_type(this: Id, _: Sel, kind: *const libc::c_char, at: usize) {
    if kind.is_null() || at == 0 {
        return;
    }
    let code = unsafe { std::ffi::CStr::from_ptr(kind) }.to_string_lossy().into_owned();
    let value = read_entry(this, None);
    write_value(this, &code, at, value.as_ref(), guest_memory_at(at));
}

extern "C" fn unarchive_object_with_file(_: Class, _: Sel, path: Id) -> Id {
    let path = string::get(path);
    std::fs::read(&path)
        .ok()
        .and_then(|bytes| plist::parse(&bytes))
        .and_then(|value| unarchive(&value))
        .unwrap_or(0)
}

extern "C" fn unarchive_object_with_data(_: Class, _: Sel, source_data: Id) -> Id {
    plist::parse(&data::bytes(source_data))
        .and_then(|value| unarchive(&value))
        .unwrap_or(0)
}
