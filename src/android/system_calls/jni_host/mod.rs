//! Host JVM bridge: maps 64-bit JNI objects, members, and local frames to 32-bit handles.
//!
//! Used by `super::jni`, `super::{activity, android, egl, java_cache, threads}`, and
//! `crate::android::app`. Uses `crate::engine::runtime`, `jni_sys`, and its submodules (`calls`,
//! `dispatch`).
//!
//! Java references and method/field IDs are 64-bit host pointers mapped to opaque 32-bit handles
//! in an unmapped range so accidental dereferences fault loudly. Local references created while
//! Java calls into the game are released when `Entry` drops.
//!
//! Main parts, in order: submodules (`calls`, `dispatch`), handle constants and thread-local
//! state, `Member`/`Refs`/`Entry` types, JVM attachment and handle conversion, and signature/argument
//! marshaling.

macro_rules! jcall {
    ($env:expr, $function:ident $(, $arg:expr)*) => {
        unsafe { ((**$env).$function.unwrap())($env $(, $arg)*) }
    };
}

mod calls;
mod dispatch;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering};

use jni_sys::*;

use crate::engine::runtime::{self, mem, shared, ArgSource, Args, VaList};

pub use dispatch::dispatch;

const OBJECT_BASE: u32 = 0xD000_0000;
const MEMBER_BASE: u32 = 0xD800_0000;

pub(super) static HOST_VM: AtomicPtr<JavaVM> = AtomicPtr::new(std::ptr::null_mut());

thread_local! {
    pub(super) static HOST_ENV: Cell<*mut JNIEnv> = const { Cell::new(std::ptr::null_mut()) };
    static ATTACHED_BY_US: Cell<bool> = const { Cell::new(false) };
    pub(super) static LOCAL_FRAMES: RefCell<Vec<Vec<u32>>> = const { RefCell::new(Vec::new()) };
    /// The Java method handle this thread called last (for the "[slow]" log).
    pub(super) static LAST_METHOD: Cell<u32> = const { Cell::new(0) };
}

#[derive(Clone)]
pub struct Member {
    pub host: usize,
    pub name: String,
    pub signature: String,
}

#[derive(Default)]
pub struct Refs {
    objects: Vec<usize>,
    free: Vec<u32>,
    members: Vec<Member>,
    member_index: HashMap<usize, u32>,
    /// Guest copies of strings/arrays handed out by Get*Chars/Get*Elements:
    /// guest pointer -> (host pointer, element bytes, length in elements).
    pub(super) copies: HashMap<u32, (usize, u32, u32)>,
}

/// Marks a call from Java into the game: uses its JNIEnv and frees the
/// guest handles for local references when dropped.
pub struct Entry {
    previous_env: *mut JNIEnv,
}

impl Drop for Entry {
    fn drop(&mut self) {
        let frame = LOCAL_FRAMES
            .with(|frames| frames.borrow_mut().pop())
            .unwrap_or_default();
        let mut shared = shared();
        for handle in frame {
            release_slot(&mut shared.state.jni_refs, handle);
        }
        HOST_ENV.with(|cell| cell.set(self.previous_env));
    }
}

pub(super) enum Source<'a> {
    /// `...` arguments: small ints are promoted to int, float to double.
    Variadic(&'a mut Args),
    List(VaList),
    /// A guest `jvalue[]` (8 bytes per entry).
    Array(u32),
}

pub fn set_vm(vm: *mut JavaVM) {
    HOST_VM.store(vm, Ordering::SeqCst);
}

pub fn active() -> bool {
    !HOST_VM.load(Ordering::SeqCst).is_null()
}

/// The host JNIEnv for this thread, attaching the thread to the JVM if a
/// guest thread is the first to use Java.
pub fn env() -> *mut JNIEnv {
    let current = HOST_ENV.with(|cell| cell.get());
    if !current.is_null() {
        return current;
    }
    let vm = HOST_VM.load(Ordering::SeqCst);
    let mut env: *mut c_void = std::ptr::null_mut();
    unsafe {
        if ((**vm).GetEnv.unwrap())(vm, &mut env, JNI_VERSION_1_6) != JNI_OK {
            ((**vm).AttachCurrentThread.unwrap())(vm, &mut env, std::ptr::null_mut());
            ATTACHED_BY_US.with(|flag| flag.set(true));
        }
    }
    HOST_ENV.with(|cell| cell.set(env as *mut JNIEnv));
    env as *mut JNIEnv
}

pub fn detach_current_thread() {
    if ATTACHED_BY_US.with(|flag| flag.replace(false)) {
        let vm = HOST_VM.load(Ordering::SeqCst);
        unsafe { ((**vm).DetachCurrentThread.unwrap())(vm) };
        HOST_ENV.with(|cell| cell.set(std::ptr::null_mut()));
    }
}

pub fn enter(env: *mut JNIEnv) -> Entry {
    let previous_env = HOST_ENV.with(|cell| cell.replace(env));
    LOCAL_FRAMES.with(|frames| frames.borrow_mut().push(Vec::new()));
    Entry { previous_env }
}

/// Guest handle for a host local reference (freed when the current call from Java returns).
pub fn to_guest(object: jobject) -> u32 {
    let handle = new_slot(object);
    if handle != 0 {
        LOCAL_FRAMES.with(|frames| {
            if let Some(frame) = frames.borrow_mut().last_mut() {
                frame.push(handle);
            }
        });
    }
    handle
}

/// Guest handle for a host global reference (lives until the guest deletes it).
pub fn to_guest_global(object: jobject) -> u32 {
    new_slot(object)
}

pub fn to_host(handle: u32) -> jobject {
    if handle == 0 {
        return std::ptr::null_mut();
    }
    let shared = shared();
    let refs = &shared.state.jni_refs;
    if (OBJECT_BASE..MEMBER_BASE).contains(&handle) {
        let slot = ((handle - OBJECT_BASE) / 4).wrapping_sub(1) as usize;
        return refs.objects.get(slot).copied().unwrap_or(0) as jobject;
    }
    std::ptr::null_mut()
}

/// Parameter type letters and the return type letter of a JNI signature.
pub fn parse_signature(signature: &str) -> (Vec<u8>, u8) {
    let bytes = signature.as_bytes();
    let mut parameters = Vec::new();
    let mut i = 1;
    while i < bytes.len() && bytes[i] != b')' {
        let start = bytes[i];
        while bytes[i] == b'[' {
            i += 1;
        }
        if bytes[i] == b'L' {
            while bytes[i] != b';' {
                i += 1;
            }
        }
        i += 1;
        parameters.push(if start == b'[' { b'L' } else { start });
    }
    let return_type = bytes.get(i + 1).copied().unwrap_or(b'V');
    (parameters, if return_type == b'[' { b'L' } else { return_type })
}

/// "name signature" of the Java method this thread called last.
pub fn last_method() -> String {
    member(LAST_METHOD.with(|cell| cell.get()))
        .map(|entry| format!("{}{}", entry.name, entry.signature))
        .unwrap_or_default()
}

pub(super) fn release_slot(refs: &mut Refs, handle: u32) {
    if (OBJECT_BASE..MEMBER_BASE).contains(&handle) {
        let slot = (handle - OBJECT_BASE) / 4 - 1;
        if let Some(object) = refs.objects.get_mut(slot as usize) {
            if *object != 0 {
                *object = 0;
                refs.free.push(slot);
            }
        }
    }
}

pub(super) fn forget_local(handle: u32) {
    LOCAL_FRAMES.with(|frames| {
        for frame in frames.borrow_mut().iter_mut().rev() {
            if let Some(position) = frame.iter().position(|item| *item == handle) {
                frame.swap_remove(position);
                return;
            }
        }
    });
    release_slot(&mut shared().state.jni_refs, handle);
}

pub(super) fn member_handle(host: usize, name: String, signature: String) -> u32 {
    if host == 0 {
        return 0;
    }
    let mut shared = shared();
    let refs = &mut shared.state.jni_refs;
    if let Some(&index) = refs.member_index.get(&host) {
        return MEMBER_BASE + index * 4;
    }
    refs.members.push(Member { host, name, signature });
    let index = refs.members.len() as u32 - 1;
    refs.member_index.insert(host, index);
    MEMBER_BASE + index * 4
}

pub(super) fn member(handle: u32) -> Option<Member> {
    let shared = shared();
    let index = handle.checked_sub(MEMBER_BASE)? / 4;
    shared.state.jni_refs.members.get(index as usize).cloned()
}

pub(super) fn host_arguments(parameters: &[u8], source: Source) -> Vec<jvalue> {
    let mut values = Vec::with_capacity(parameters.len());
    let read = |kind: u8, index: usize, source: &mut Source| -> jvalue {
        let (word, wide): (u32, u64) = match source {
            Source::Array(base) => {
                let at = *base + index as u32 * 8;
                (mem().read_u32(at), mem().read_u64(at))
            }
            Source::Variadic(args) => match kind as char {
                'J' | 'D' | 'F' => (0, args.u64()),
                _ => (args.u32(), 0),
            },
            Source::List(list) => match kind as char {
                'J' | 'D' | 'F' => (0, list.u64()),
                _ => (list.u32(), 0),
            },
        };
        let promoted = !matches!(source, Source::Array(_));
        match kind as char {
            'Z' => jvalue { z: word as u8 },
            'B' => jvalue { b: word as i8 },
            'C' => jvalue { c: word as u16 },
            'S' => jvalue { s: word as i16 },
            'I' => jvalue { i: word as i32 },
            'J' => jvalue { j: wide as i64 },
            'F' if promoted => jvalue {
                f: f64::from_bits(wide) as f32,
            },
            'F' => jvalue {
                f: f32::from_bits(wide as u32),
            },
            'D' => jvalue {
                d: f64::from_bits(wide),
            },
            _ => jvalue {
                l: to_host(if matches!(source, Source::Array(_)) {
                    wide as u32
                } else {
                    word
                }),
            },
        }
    };
    let mut source = source;
    for (index, kind) in parameters.iter().enumerate() {
        values.push(read(*kind, index, &mut source));
    }
    values
}

pub(super) fn guest_string(pointer: u32) -> String {
    mem().string(pointer)
}

pub(super) fn host_text(pointer: u32) -> *const std::ffi::c_char {
    mem().host_or_null(pointer) as *const std::ffi::c_char
}

/// Copies `bytes` of host memory into a new guest buffer and remembers it.
pub(super) fn guest_copy(host: *const u8, element_size: u32, length: u32, extra: u32) -> u32 {
    let bytes = element_size * length;
    let guest = runtime::heap().malloc(bytes + extra);
    unsafe { std::ptr::copy_nonoverlapping(host, mem().host(guest), bytes as usize) };
    for i in 0..extra {
        mem().write_u8(guest + bytes + i, 0);
    }
    shared()
        .state
        .jni_refs
        .copies
        .insert(guest, (host as usize, element_size, length));
    guest
}

pub(super) fn take_copy(guest: u32) -> Option<(usize, u32, u32)> {
    shared().state.jni_refs.copies.remove(&guest)
}

fn new_slot(object: jobject) -> u32 {
    if object.is_null() {
        return 0;
    }
    let mut shared = shared();
    let refs = &mut shared.state.jni_refs;
    let slot = match refs.free.pop() {
        Some(slot) => {
            refs.objects[slot as usize] = object as usize;
            slot
        }
        None => {
            refs.objects.push(object as usize);
            refs.objects.len() as u32 - 1
        }
    };
    OBJECT_BASE + (slot + 1) * 4
}
