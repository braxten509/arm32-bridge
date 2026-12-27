//! `NSInvocation` objects, argument retention, dispatch, and 32-bit guest invocation hooks.
//!
//! Used by `super::register`, `super::invocation_tests`, `crate::apple_objects::forward`, and the
//! 32-bit guest bridge. Uses `super::{call, encoding, signature}`, `crate::apple::shared::object`,
//! `crate::apple_objects::{forward, runtime}`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: buffer-size constants, `GuestInvocations` trait and `Invocation` state,
//! public host/guest invocation helpers, `register`, and `NSInvocation` Objective-C method handlers.

use std::ffi::{CStr, CString};
use std::sync::{Arc, RwLock};

use super::call::call;
use super::encoding::{bare_type, Layout, Signature, Type};
use super::signature::signature;
use super::{INSTANCE_SIZE, STATE_OFFSET};
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::forward;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const MIN_ARGUMENT_BYTES: usize = 8;
const MIN_RESULT_BYTES: usize = 16;
const ARM64_WORD_BYTES: usize = 8;
const ARMV7_WORD_BYTES: usize = 4;

static GUEST: RwLock<Option<Arc<dyn GuestInvocations>>> = RwLock::new(None);

/// Bridge callbacks for 32-bit guest `NSInvocation` objects holding guest-endian argument bytes.
pub trait GuestInvocations: Send + Sync {
    /// Sends the message in `arguments` (`self` and `_cmd` first, typed by `types`) in the guest.
    fn invoke(&self, types: &str, arguments: &[Vec<u8>]) -> Result<Vec<u8>, String>;
    fn object_to_host(&self, guest: u32) -> Id;
    fn object_to_guest(&self, host: Id) -> u32;
    fn selector_to_host(&self, guest: u32) -> Sel;
    fn selector_to_guest(&self, host: Sel) -> u32;
    /// Implements `-retainArguments` for one guest argument of kind `"@"`, `"@?"`, or `"*"`.
    fn keep(&self, kind: &str, word: u32) -> u32;
    /// Forwards a host message on 32-bit guest object `frame.x[0]` through `-forwardInvocation:`.
    fn forward_from_host(&self, frame: &mut forward::Frame, signature: Id) -> Result<(), String>;
}

// ----- NSInvocation: { isa, *mut Invocation } -----

pub(super) struct Invocation {
    pub(super) signature: Id,
    pub(super) types: Arc<Signature>,
    /// One buffer per argument, with `self` and `_cmd` at indexes 0 and 1.
    pub(super) arguments: Vec<Vec<u8>>,
    pub(super) result: Vec<u8>,
    pub(super) retained: bool,
    pub(super) result_retained: bool,
    /// C strings copied by `-retainArguments` whose pointers live inside `arguments`.
    pub(super) copies: Vec<CString>,
}

/// Installs the 32-bit guest bridge's invocation hooks once the guest runtime is initialized.
pub fn set_guest_invocations(hooks: Arc<dyn GuestInvocations>) {
    *GUEST.write().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(hooks);
}

/// Creates `[NSInvocation invocationWithMethodSignature:signature]`.
pub fn new_invocation(signature_object: Id) -> Id {
    invocation_with_signature(runtime::class_named("NSInvocation"), 0, signature_object)
}

/// Returns a copy of an invocation's argument buffers, with `self` and `_cmd` first.
pub fn invocation_arguments(this: Id) -> Option<Vec<Vec<u8>>> {
    invocation(this).map(|state| state.arguments.clone())
}

/// Writes `values` (`self` and `_cmd` first) into an invocation's argument buffers.
pub fn set_invocation_arguments(this: Id, values: &[Vec<u8>]) {
    let Some(state) = invocation(this) else { return };
    for (slot, value) in state.arguments.iter_mut().zip(values) {
        let copy_length = slot.len().min(value.len());
        slot[..copy_length].copy_from_slice(&value[..copy_length]);
    }
}

/// Returns a copy of an invocation's result bytes (at least 16 bytes long).
pub fn invocation_result(this: Id) -> Option<Vec<u8>> {
    invocation(this).map(|state| state.result.clone())
}

/// Writes an object argument (`index >= 2`), converting host IDs to 32-bit guest words for ARMv7.
pub(crate) fn invocation_set_object_argument(this: Id, index: usize, object: Id) {
    let Some(state) = invocation(this) else { return };
    if index >= state.arguments.len() {
        return;
    }
    let word = if is_armv7(state) {
        guest_invocations().map_or(0, |guest| guest.object_to_guest(object) as usize)
    } else {
        object
    };
    let old = previous_retained_argument(state, index);
    store_word(state, index, word);
    keep_argument(state, index);
    release_retained_word(old);
}

/// Reads an object or class return value, converting 32-bit guest words to host IDs for ARMv7.
pub(crate) fn invocation_return_object(this: Id) -> Id {
    let Some(state) = invocation(this) else { return 0 };
    if is_armv7(state) {
        let word = u32::from_le_bytes(state.result[..ARMV7_WORD_BYTES].try_into().unwrap());
        guest_invocations().map_or(0, |guest| guest.object_to_host(word))
    } else {
        usize::from_le_bytes(state.result[..ARM64_WORD_BYTES].try_into().unwrap())
    }
}

/// Returns whether `this` uses the 32-bit ARMv7 guest ABI layout.
pub(crate) fn invocation_is_armv7(this: Id) -> bool {
    invocation(this).as_deref().is_some_and(is_armv7)
}

/// Returns the raw return-value bytes sized to the signature along with the bare ObjC encoding.
pub(crate) fn invocation_return_bytes(this: Id) -> Option<(Vec<u8>, String)> {
    let state = invocation(this)?;
    let (raw_type, value_type) = state.types.parts.first()?;
    let size = value_type.size.min(state.result.len());
    Some((state.result[..size].to_vec(), bare_type(raw_type).to_string()))
}

pub(crate) fn guest_invocations() -> Option<Arc<dyn GuestInvocations>> {
    let hooks = GUEST.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    if hooks.is_none() {
        crate::log!("NSInvocation: a 32-bit invocation without the 32-bit bridge");
    }
    hooks
}

/// Registers the `NSInvocation` class and its methods.
pub(super) fn register() {
    let invocation_class = define_class("NSInvocation", "NSObject", INSTANCE_SIZE);
    sweeper::sweep_releasing_class(invocation_class, clean_up_invocation);
    class_methods(
        invocation_class,
        &[("invocationWithMethodSignature:", invocation_with_signature as usize)],
    );
    methods(
        invocation_class,
        &[
            ("methodSignature", invocation_signature as usize),
            ("target", invocation_target as usize),
            ("setTarget:", invocation_set_target as usize),
            ("selector", invocation_selector as usize),
            ("setSelector:", invocation_set_selector as usize),
            ("setArgument:atIndex:", invocation_set_argument as usize),
            ("getArgument:atIndex:", invocation_get_argument as usize),
            ("getReturnValue:", invocation_get_return as usize),
            ("setReturnValue:", invocation_set_return as usize),
            ("retainArguments", invocation_retain_arguments as usize),
            ("argumentsRetained", invocation_arguments_retained as usize),
            ("invoke", invocation_invoke as usize),
            ("invokeWithTarget:", invocation_invoke_with_target as usize),
        ],
    );
}

/// Retains objects, copies blocks, and duplicates C strings when `-retainArguments` is active.
pub(super) fn keep_argument(state: &mut Invocation, index: usize) {
    if !state.retained {
        return;
    }
    let Some((part, _)) = state.types.parts.get(index + 1) else {
        return;
    };
    let kind = bare_type(part);
    let word = stored_word(state, index);
    if word == 0 {
        return;
    }
    if is_armv7(state) {
        let prefix = ["@?", "@", "*"].into_iter().find(|token| kind.starts_with(token));
        if let (Some(prefix), Some(guest)) = (prefix, guest_invocations()) {
            let kept = guest.keep(prefix, word as u32) as usize;
            store_word(state, index, kept);
        }
        return;
    }
    let kept = if kind.starts_with("@?") {
        block_copy(word as *mut BlockHeader) as usize
    } else if kind.starts_with('@') {
        runtime::send(word, "retain", &[])
    } else if kind.starts_with('*') {
        let text = unsafe { CStr::from_ptr(word as *const libc::c_char) }.to_owned();
        let pointer = text.as_ptr() as usize;
        state.copies.push(text);
        pointer
    } else {
        return;
    };
    state.arguments[index][..ARM64_WORD_BYTES].copy_from_slice(&kept.to_le_bytes());
}

enum RetainedWord {
    None,
    Object(Id),
    Block(usize),
}

fn previous_retained_argument(state: &Invocation, index: usize) -> RetainedWord {
    if !state.retained || is_armv7(state) {
        return RetainedWord::None;
    }
    let Some((part, _)) = state.types.parts.get(index + 1) else {
        return RetainedWord::None;
    };
    let word = stored_word(state, index);
    if word == 0 {
        return RetainedWord::None;
    }
    let kind = bare_type(part);
    if kind.starts_with("@?") {
        RetainedWord::Block(word)
    } else if kind.starts_with('@') {
        RetainedWord::Object(word)
    } else {
        RetainedWord::None
    }
}

fn release_retained_word(word: RetainedWord) {
    match word {
        RetainedWord::None => {}
        RetainedWord::Object(object) => counted::release(object),
        RetainedWord::Block(block) => block_release(block as *mut BlockHeader),
    }
}

fn release_retained_result(state: &mut Invocation) {
    let empty = vec![0u8; state.result.len()];
    replace_result(state, empty, false);
}

/// Puts `incoming` where the result is, `held` when the invocation has its own hold on it, and only
/// then lets the old one go: the two may be one object, or the old may be all that holds the new.
fn replace_result(state: &mut Invocation, incoming: Vec<u8>, held: bool) {
    let old = std::mem::replace(&mut state.result, incoming);
    if !std::mem::replace(&mut state.result_retained, held) || is_armv7(state) {
        return;
    }
    let object = usize::from_le_bytes(old[..ARM64_WORD_BYTES].try_into().unwrap());
    if object == 0 {
        return;
    }
    let kind = bare_type(&state.types.parts[0].0);
    if kind.starts_with("@?") {
        block_release(object as *mut BlockHeader);
    } else if kind.starts_with('@') {
        counted::release(object);
    }
}

/// Takes the new result; a retained invocation first retains an object, or copies a block.
fn take_result(state: &mut Invocation, mut incoming: Vec<u8>) {
    let kind = bare_type(&state.types.parts[0].0);
    let (object_kind, block_kind) = (kind.starts_with('@'), kind.starts_with("@?"));
    let mut held = false;
    if state.retained && object_kind && !is_armv7(state) {
        let object = usize::from_le_bytes(incoming[..ARM64_WORD_BYTES].try_into().unwrap());
        if object != 0 {
            if block_kind {
                let copied = block_copy(object as *mut BlockHeader) as usize;
                incoming[..ARM64_WORD_BYTES].copy_from_slice(&copied.to_le_bytes());
            } else {
                runtime::send(object, "retain", &[]);
            }
            held = true;
        }
    }
    replace_result(state, incoming, held);
}

fn clean_up_invocation(this: Id) {
    let slot = (this + STATE_OFFSET) as *mut *mut Invocation;
    let pointer = unsafe { std::mem::replace(&mut *slot, std::ptr::null_mut()) };
    if pointer.is_null() {
        return;
    }
    let mut state = unsafe { Box::from_raw(pointer) };
    if state.retained && !is_armv7(&state) {
        for index in 0..state.arguments.len() {
            let word = previous_retained_argument(&state, index);
            release_retained_word(word);
        }
    }
    release_retained_result(&mut state);
}

fn invocation(this: Id) -> Option<&'static mut Invocation> {
    let slot = unsafe { *((this + STATE_OFFSET) as *const *mut Invocation) };
    if slot.is_null() {
        None
    } else {
        Some(unsafe { &mut *slot })
    }
}

/// Reads a pointer-sized argument from slot `index` (4 bytes for ARMv7, 8 bytes for ARM64).
fn stored_word(state: &Invocation, index: usize) -> usize {
    let Some(bytes) = state.arguments.get(index) else {
        return 0;
    };
    match state.types.layout {
        Layout::Arm64 => usize::from_le_bytes(bytes[..ARM64_WORD_BYTES].try_into().unwrap()),
        Layout::Armv7 => u32::from_le_bytes(bytes[..ARMV7_WORD_BYTES].try_into().unwrap()) as usize,
    }
}

fn store_word(state: &mut Invocation, index: usize, value: usize) {
    let layout = state.types.layout;
    let Some(bytes) = state.arguments.get_mut(index) else {
        return;
    };
    match layout {
        Layout::Arm64 => bytes[..ARM64_WORD_BYTES].copy_from_slice(&value.to_le_bytes()),
        Layout::Armv7 => bytes[..ARMV7_WORD_BYTES].copy_from_slice(&(value as u32).to_le_bytes()),
    }
}

fn is_armv7(state: &Invocation) -> bool {
    state.types.layout == Layout::Armv7
}

extern "C" fn invocation_with_signature(class: Class, _: Sel, signature_object: Id) -> Id {
    let Some(types) = signature(signature_object) else {
        crate::log!("NSInvocation invocationWithMethodSignature: nil signature (NSInvalidArgumentException on iOS)");
        return 0;
    };
    let arguments = types.parts[1..]
        .iter()
        .map(|(_, value_type)| vec![0u8; value_type.size.max(MIN_ARGUMENT_BYTES)])
        .collect();
    let result = vec![0u8; types.parts[0].1.size.max(MIN_RESULT_BYTES)];
    let object = runtime::alloc_instance(class);
    let state = Invocation {
        signature: signature_object,
        types,
        arguments,
        result,
        retained: false,
        result_retained: false,
        copies: Vec::new(),
    };
    unsafe { *((object + STATE_OFFSET) as *mut *mut Invocation) = Box::into_raw(Box::new(state)) };
    counted::autorelease(object)
}

extern "C" fn invocation_signature(this: Id, _: Sel) -> Id {
    invocation(this).map(|state| state.signature).unwrap_or(0)
}

extern "C" fn invocation_target(this: Id, _: Sel) -> Id {
    let Some(state) = invocation(this) else { return 0 };
    let word = stored_word(state, 0);
    if is_armv7(state) {
        guest_invocations().map_or(0, |guest| guest.object_to_host(word as u32))
    } else {
        word
    }
}

extern "C" fn invocation_set_target(this: Id, _: Sel, target: Id) {
    note_named(target);
    let Some(state) = invocation(this) else { return };
    let word = if is_armv7(state) {
        guest_invocations().map_or(0, |guest| guest.object_to_guest(target) as usize)
    } else {
        target
    };
    let old = previous_retained_argument(state, 0);
    store_word(state, 0, word);
    keep_argument(state, 0);
    release_retained_word(old);
}

extern "C" fn invocation_selector(this: Id, _: Sel) -> Sel {
    let Some(state) = invocation(this) else { return 0 };
    let word = stored_word(state, 1);
    if is_armv7(state) {
        guest_invocations().map_or(0, |guest| guest.selector_to_host(word as u32))
    } else {
        word
    }
}

extern "C" fn invocation_set_selector(this: Id, _: Sel, selector: Sel) {
    let Some(state) = invocation(this) else { return };
    let word = if is_armv7(state) {
        guest_invocations().map_or(0, |guest| guest.selector_to_guest(selector) as usize)
    } else {
        selector
    };
    store_word(state, 1, word);
}

extern "C" fn invocation_set_argument(this: Id, _: Sel, pointer: *const u8, index: isize) {
    let Some(state) = invocation(this) else { return };
    let Some((_, value_type)) = state.types.parts.get(index as usize + 1) else {
        crate::log!("NSInvocation setArgument:atIndex: {index} is out of range (NSInvalidArgumentException on iOS)");
        return;
    };
    let size = value_type.size;
    if pointer.is_null() || index < 0 {
        return;
    }
    let old = previous_retained_argument(state, index as usize);
    let source = unsafe { std::slice::from_raw_parts(pointer, size) };
    state.arguments[index as usize][..size].copy_from_slice(source);
    keep_argument(state, index as usize);
    release_retained_word(old);
}

extern "C" fn invocation_get_argument(this: Id, _: Sel, pointer: *mut u8, index: isize) {
    let Some(state) = invocation(this) else { return };
    let Some((_, value_type)) = state.types.parts.get(index as usize + 1) else {
        crate::log!("NSInvocation getArgument:atIndex: {index} is out of range (NSInvalidArgumentException on iOS)");
        return;
    };
    if pointer.is_null() || index < 0 {
        return;
    }
    unsafe { std::ptr::copy_nonoverlapping(state.arguments[index as usize].as_ptr(), pointer, value_type.size) };
}

extern "C" fn invocation_get_return(this: Id, _: Sel, pointer: *mut u8) {
    let Some(state) = invocation(this) else { return };
    if !pointer.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(state.result.as_ptr(), pointer, state.types.parts[0].1.size) };
    }
}

extern "C" fn invocation_set_return(this: Id, _: Sel, pointer: *const u8) {
    let Some(state) = invocation(this) else { return };
    let size = state.types.parts[0].1.size;
    if !pointer.is_null() {
        let mut incoming = state.result.clone();
        unsafe { std::ptr::copy_nonoverlapping(pointer, incoming.as_mut_ptr(), size) };
        take_result(state, incoming);
    }
}

extern "C" fn invocation_retain_arguments(this: Id, _: Sel) {
    if let Some(state) = invocation(this) {
        if state.retained {
            return;
        }
        state.retained = true;
        for index in 0..state.arguments.len() {
            keep_argument(state, index);
        }
    }
}

extern "C" fn invocation_arguments_retained(this: Id, _: Sel) -> bool {
    invocation(this).map(|state| state.retained).unwrap_or(false)
}

extern "C-unwind" fn invocation_invoke(this: Id, _: Sel) {
    let Some(state) = invocation(this) else { return };
    let result_type = state.types.parts[0].1.clone();
    let mut result = vec![0u8; result_type.size.max(MIN_RESULT_BYTES)];
    if is_armv7(state) {
        let Some(guest) = guest_invocations() else { return };
        match guest.invoke(&state.types.text, &state.arguments) {
            Ok(bytes) => {
                let copy_length = bytes.len().min(result.len());
                result[..copy_length].copy_from_slice(&bytes[..copy_length]);
            }
            Err(error) => crate::log!("NSInvocation -invoke ({}): {error}", state.types.text),
        }
    } else {
        let types: Vec<Type> = state.types.parts[1..]
            .iter()
            .map(|(_, value_type)| value_type.clone())
            .collect();
        call(
            runtime::ios_objc_msgSend as usize,
            &types,
            &state.arguments,
            &result_type,
            &mut result,
        );
    }
    // A retained invocation also keeps its object return value; an ARMv7 one through its guest.
    if state.retained && is_armv7(state) && bare_type(&state.types.parts[0].0).starts_with('@') {
        let object = u32::from_le_bytes(result[..ARMV7_WORD_BYTES].try_into().unwrap());
        if let (true, Some(guest)) = (object != 0, guest_invocations()) {
            guest.keep("@", object);
        }
    }
    take_result(state, result);
}

extern "C-unwind" fn invocation_invoke_with_target(this: Id, selector: Sel, target: Id) {
    invocation_set_target(this, selector, target);
    invocation_invoke(this, selector);
}
