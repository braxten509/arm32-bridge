//! Tests for 32-bit OpenGL ES registration and EAGL context tracking.
//!
//! Verifies that every advertised GL extension and indexed query is registered, that shared and
//! unshared EAGL contexts isolate bindings and share buffer mappings properly, and that Objective-C
//! retain/release counts control context lifetime and GLES tracking cleanup.
//!
//! Uses `super::test_support`, `arm32_bridge::android::system_calls::gles`,
//! `arm32_bridge::iphone_32bit`, `crate::apple::graphics::{eagl, opengl}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::iphone_32bit::objects`.
//!
//! Main parts, in order: GL buffer constants, registration and context-lifetime tests, and local
//! helpers (`filled_buffer`, `egl_context_of`).

use std::sync::Mutex;

use arm32_bridge::android::system_calls::gles;
use arm32_bridge::engine::runtime::mem;
use arm32_bridge::iphone_32bit;

use crate::apple::graphics::{eagl, opengl};
use crate::apple::shared::counted;
use crate::apple_objects::runtime as objc_runtime;
use crate::iphone_32bit::objects::bridge::Bridge;
use crate::iphone_32bit::objects::functions::{call_function, Ctx};
use crate::iphone_32bit::objects::testing::Fake;
use crate::loader::symbols;

use super::test_support::{alloc, call, eagl_context, make_current, setup};

const GL_ARRAY_BUFFER: u32 = 0x8892;
const GL_STATIC_DRAW: u32 = 0x88E4;
const GL_MAP_READ_BIT: u32 = 0x0001;
const GL_MAP_WRITE_BIT: u32 = 0x0002;

#[own_test]
fn every_advertised_gl_extension_function_is_provided() {
    setup();
    let missing: Vec<&str> = opengl::extension_names()
        .into_iter()
        .filter(|name| iphone_32bit::function(name).is_none())
        .collect();
    assert!(missing.is_empty(), "no guest handler for {missing:?}");
}

#[own_test]
fn indexed_gl_queries_reach_the_guest_registry() {
    setup();
    for name in ["glGetIntegeri_v", "glGetInteger64i_v", "glGetBooleani_v"] {
        assert!(iphone_32bit::provides_function(name), "{name} is registered");
    }
}

#[own_test]
fn shared_eagl_contexts_share_mappings_but_not_bindings() {
    setup();
    let first = eagl_context(0);
    let second = eagl_context(first);
    make_current(first);
    let (buffer, _) = filled_buffer();
    let copy = call("glMapBufferRange", [GL_ARRAY_BUFFER, 0, 8, GL_MAP_WRITE_BIT], &[]).0;
    assert_ne!(copy, 0, "the buffer mapped");
    let written = [11, 12, 13, 14, 15, 16, 17, 18];
    for (i, byte) in written.iter().enumerate() {
        mem().write_u8(copy + i as u32, *byte);
    }

    make_current(second);
    assert_eq!(
        gles::bound_buffer(GL_ARRAY_BUFFER),
        0,
        "a shared context keeps its own bindings"
    );
    call("glBindBuffer", [GL_ARRAY_BUFFER, buffer, 0, 0], &[]);
    assert_eq!(
        call("glUnmapBuffer", [GL_ARRAY_BUFFER, 0, 0, 0], &[]).0,
        1,
        "the sharegroup finds the mapping"
    );
    let read_back = call("glMapBufferRange", [GL_ARRAY_BUFFER, 0, 8, GL_MAP_READ_BIT], &[]).0;
    assert_ne!(read_back, 0);
    assert_eq!(
        mem().bytes(read_back, 8),
        written,
        "the write made in the other context reached GL"
    );
    call("glUnmapBuffer", [GL_ARRAY_BUFFER, 0, 0, 0], &[]);
    make_current(first);
}

#[own_test]
fn unshared_eagl_contexts_keep_their_bindings_and_mappings() {
    setup();
    let first = eagl_context(0);
    let second = eagl_context(0);
    make_current(first);
    let (buffer, contents) = filled_buffer();
    let copy = call("glMapBufferRange", [GL_ARRAY_BUFFER, 0, 8, GL_MAP_WRITE_BIT], &[]).0;
    assert_ne!(copy, 0, "the buffer mapped");
    for (i, byte) in contents.iter().enumerate() {
        mem().write_u8(copy + i as u32, *byte);
    }

    make_current(second);
    // A name the other context made is not bound here unless the game binds it.
    call("glBindBuffer", [GL_ARRAY_BUFFER, buffer, 0, 0], &[]);
    assert_eq!(gles::bound_buffer(GL_ARRAY_BUFFER), buffer);
    assert_eq!(
        call("glUnmapBuffer", [GL_ARRAY_BUFFER, 0, 0, 0], &[]).0,
        0,
        "a mapping from another context is not found"
    );
    make_current(first);
    assert_eq!(
        gles::bound_buffer(GL_ARRAY_BUFFER),
        buffer,
        "the first context kept its binding"
    );
}

#[own_test]
fn freed_eagl_contexts_leave_the_gles_tracking() {
    setup();
    let release = |context: usize| objc_runtime::send(context, "release", &[]);
    // A context current nowhere goes at its last release.
    let lone = eagl_context(0);
    let lone_egl = egl_context_of(lone);
    make_current(0);
    assert!(gles::context_tracked(lone_egl));
    release(lone);
    assert!(
        !gles::context_tracked(lone_egl),
        "a freed context's tracking entries go"
    );

    // A sharegroup outlives the context that started it while a partner lives.
    let first = eagl_context(0);
    let second = eagl_context(first);
    let (first_egl, second_egl) = (egl_context_of(first), egl_context_of(second));
    make_current(first);
    let (buffer, _) = filled_buffer();
    assert_ne!(
        call("glMapBufferRange", [GL_ARRAY_BUFFER, 0, 8, GL_MAP_WRITE_BIT], &[]).0,
        0,
        "the buffer mapped"
    );
    make_current(0);
    release(first);
    make_current(second);
    call("glBindBuffer", [GL_ARRAY_BUFFER, buffer, 0, 0], &[]);
    assert_eq!(
        call("glUnmapBuffer", [GL_ARRAY_BUFFER, 0, 0, 0], &[]).0,
        1,
        "the partner still finds the group's mapping"
    );
    make_current(0);
    release(second);
    assert!(
        !gles::context_tracked(first_egl) && !gles::context_tracked(second_egl),
        "the last member takes the group with it"
    );

    // As on Apple, the current context is retained: released while current,
    // it stays usable and goes once another context (or none) is made current.
    let current = eagl_context(0);
    let current_egl = egl_context_of(current);
    release(current);
    assert!(gles::context_tracked(current_egl), "a current context stays");
    let (buffer, _) = filled_buffer();
    assert_eq!(gles::bound_buffer(GL_ARRAY_BUFFER), buffer, "and keeps working");
    make_current(0);
    assert!(!gles::context_tracked(current_egl), "then goes once let go");
}

#[own_test]
fn game_retains_autoreleases_and_releases_reach_the_eagl_context_count() {
    setup();
    let guest = Fake::new();
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(
        Bridge::new(&guest32_image::ObjcMetadata32::default()).unwrap(),
    )));
    let context = Ctx { bridge, g: guest };
    let call_runtime = |name: &str, argument_words: &[u32]| {
        let word_at = |i: u32| argument_words.get(i as usize).copied().unwrap_or(0);
        call_function(&context, name, &word_at).unwrap() as u32
    };
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(guest, name);
    // [[EAGLContext alloc] initWithAPI:kEAGLRenderingAPIOpenGLES2] from game code.
    let class = bridge.lock().unwrap().framework_class(guest, "EAGLContext").0;
    let eagl = call_runtime(
        "objc_msgSend",
        &[
            call_runtime("objc_msgSend", &[class, selector("alloc")]),
            selector("initWithAPI:"),
            2,
        ],
    );
    let host = bridge.lock().unwrap().host_object(eagl).expect("a host EAGLContext");
    let count = || counted::count(host);
    assert_eq!(count(), Some(1));

    // ARC, a retain message and CFRetain (the host function the guest's reaches) all count.
    call_runtime("objc_retain", &[eagl]);
    call_runtime("objc_msgSend", &[eagl, selector("retain")]);
    let (cf_retain, _) = symbols::lookup("_CFRetain").expect("CFRetain");
    let cf_retain: extern "C" fn(usize) -> usize = unsafe { std::mem::transmute(cf_retain) };
    cf_retain(host);
    assert_eq!(count(), Some(4));
    // Autoreleases wait for their pool, then each is one release.
    let pool = call_runtime("objc_autoreleasePoolPush", &[]);
    call_runtime("objc_autorelease", &[eagl]);
    call_runtime("objc_msgSend", &[eagl, selector("autorelease")]);
    call_runtime("objc_autoreleaseReturnValue", &[eagl]);
    assert_eq!(count(), Some(4), "autoreleased, not yet released");
    call_runtime("objc_autoreleasePoolPop", &[pool]);
    assert_eq!(count(), Some(1));
    // Strong stores and retained associated objects hold it until let go.
    let slot = guest.words(&[0]);
    call_runtime("objc_storeStrong", &[slot, eagl]);
    let holder = guest.words(&[0]);
    call_runtime("objc_setAssociatedObject", &[holder, 0x77, eagl, 0x301]);
    assert_eq!(count(), Some(3));
    call_runtime("objc_storeStrong", &[slot, 0]);
    call_runtime("objc_removeAssociatedObjects", &[holder]);
    assert_eq!(count(), Some(1), "removed associated objects are released");
    call_runtime("objc_setAssociatedObject", &[holder, 0x78, eagl, 1]);
    call_runtime("objc_setAssociatedObject", &[holder, 0x78, 0, 0]);
    assert_eq!(
        count(),
        Some(1),
        "a value set back to nil is released by its own policy"
    );

    // Being current holds it: the game's last release leaves it alive and working.
    assert_eq!(
        call_runtime("objc_msgSend", &[class, selector("setCurrentContext:"), eagl]) & 0xff,
        1
    );
    let egl = eagl::current_egl_context();
    call_runtime("objc_msgSend", &[eagl, selector("release")]);
    assert_eq!(count(), Some(1), "the current context survives the game's release");
    assert!(gles::context_tracked(egl));
    assert_eq!(call_runtime("objc_msgSend", &[class, selector("currentContext")]), eagl);
    call_runtime("objc_msgSend", &[class, selector("setCurrentContext:"), 0]);
    assert_eq!(count(), None, "then goes once it is no longer current");
    assert!(!gles::context_tracked(egl), "its EGL context went with it");
}

/// Allocates and uploads an 8-byte GL array buffer, returning `(name, contents)`.
fn filled_buffer() -> (u32, [u8; 8]) {
    let names = alloc(4);
    call("glGenBuffers", [1, names, 0, 0], &[]);
    let name = mem().read_u32(names);
    assert_ne!(name, 0, "a buffer was made");
    call("glBindBuffer", [GL_ARRAY_BUFFER, name, 0, 0], &[]);
    let contents = [1, 2, 3, 4, 5, 6, 7, 8];
    let data = alloc(8);
    for (i, byte) in contents.iter().enumerate() {
        mem().write_u8(data + i as u32, *byte);
    }
    call("glBufferData", [GL_ARRAY_BUFFER, 8, data, GL_STATIC_DRAW], &[]);
    (name, contents)
}

/// Returns the host EGL context backing `context` after making it current.
fn egl_context_of(context: usize) -> usize {
    make_current(context);
    eagl::current_egl_context()
}
