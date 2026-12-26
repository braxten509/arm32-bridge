//! Shared helpers for the 32-bit Apple C framework test suites.
//!
//! Used by `graphics_tests`, `opengl_context_tests`, `opengl_present_tests`,
//! `core_foundation_tests`, `audio_tests`, `contacts_tests`, and `xml_tests`.
//!
//! Uses `arm32_bridge::engine::runtime`, `arm32_bridge::iphone_32bit`,
//! `crate::apple_objects::runtime`, and `crate::iphone_32bit::{self, tests}`.
//!
//! Main parts, in order: test initialization and guest memory helpers (`setup`, `alloc`,
//! `cstring`, `float_bits`, `words`, `floats`), registered C function invocation (`call`),
//! host/guest object wrappers, and shared `EAGLContext` setup helpers.

use arm32_bridge::engine::runtime::{self, mem, Args, GuestCpu};
use arm32_bridge::iphone_32bit;

use crate::apple_objects::runtime as objc_runtime;

pub(super) fn setup() {
    crate::iphone_32bit::tests::setup();
}

pub(super) fn alloc(size: u32) -> u32 {
    setup();
    crate::iphone_32bit::alloc(size)
}

pub(super) fn cstring(text: &str) -> u32 {
    setup();
    crate::iphone_32bit::cstring(text)
}

pub(super) fn float_bits(value: f32) -> u32 {
    value.to_bits()
}

/// Calls registered 32-bit C function `name` with `r0..=r3` and stack words, returning `(r0, r1)`.
pub(super) fn call(name: &str, registers: [u32; 4], stack: &[u32]) -> (u32, u32) {
    setup();
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let stack_pointer = alloc(64 + stack.len() as u32 * 4);
    for (i, word) in stack.iter().enumerate() {
        mem().write_u32(stack_pointer + i as u32 * 4, *word);
    }
    let handler = iphone_32bit::function(name).unwrap_or_else(|| panic!("{name} is not registered"));
    uc.get_data_mut().current_call = Box::leak(name.to_string().into_boxed_str());
    let result = handler(uc, &mut Args::new(registers, stack_pointer));
    runtime::write_result(uc, result);
    (uc.reg(0), uc.reg(1))
}

pub(super) fn floats(address: u32, count: u32) -> Vec<f32> {
    (0..count)
        .map(|i| f32::from_bits(mem().read_u32(address + i * 4)))
        .collect()
}

/// Allocates guest memory initialized with `values`.
pub(super) fn words(values: &[u32]) -> u32 {
    let address = alloc(values.len() as u32 * 4);
    for (i, value) in values.iter().enumerate() {
        mem().write_u32(address + i as u32 * 4, *value);
    }
    address
}

pub(super) fn host_of(guest: u32) -> usize {
    super::object_to_host(guest)
}

pub(super) fn guest_of(host: usize) -> u32 {
    super::object_to_guest(host)
}

/// Creates a host OpenGL ES 2 `EAGLContext` using the same messages a game sends, sharing with
/// the context `peer` (0: with none).
pub(super) fn eagl_context(peer: usize) -> usize {
    let sharegroup = objc_runtime::send(peer, "sharegroup", &[]);
    let class = objc_runtime::class_named("EAGLContext");
    assert_ne!(class, 0, "the iPhone layer defines EAGLContext");
    let context = objc_runtime::send(class, "alloc", &[]);
    let context = objc_runtime::send(context, "initWithAPI:sharegroup:", &[2, sharegroup]);
    assert_ne!(context, 0, "an OpenGL ES 2 context was made");
    context
}

/// Makes `context` the current `EAGLContext`.
pub(super) fn make_current(context: usize) {
    let class = objc_runtime::class_named("EAGLContext");
    assert_ne!(
        objc_runtime::send(class, "setCurrentContext:", &[context]),
        0,
        "the context becomes current"
    );
}
