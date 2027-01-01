//! Tests for 32-bit OpenGL ES 1 and ES 2/3 rendering and frame presentation.
//!
//! Verifies ES 1 OES framebuffer lookup, client-side vertex/color/texcoord arrays, framebuffer
//! discard targets, ES 1 window presentation with state preservation, and rotated ES 3 layer
//! presentation with full state restoration.
//!
//! Uses `super::test_support`, `arm32_bridge::engine::runtime::mem`, `crate::apple_objects::runtime`,
//! `crate::apple::graphics::{eagl, geometry, opengl}`, `crate::apple::screens::views`, and
//! `crate::apple::shared::object`.
//!
//! Main parts, in order: GL enum constants, ES 1 and ES 3 rendering/presentation tests, and
//! local framebuffer/pixel readback helpers.

use arm32_bridge::engine::runtime::mem;

use crate::apple::graphics::geometry::{Rect, Transform};
use crate::apple::graphics::{eagl, opengl};
use crate::apple::screens::views;
use crate::apple::shared::object;
use crate::apple_objects::runtime as objc_runtime;

use super::test_support::{alloc, call, eagl_context, float_bits, floats, make_current, setup, words};

const GL_FRAMEBUFFER_OES: u32 = 0x8D40;
const GL_RENDERBUFFER_OES: u32 = 0x8D41;
/// `GL_TEXTURE_2D`.
const GL_TEXTURE_TARGET: u32 = 0x0DE1;
const GL_FLOAT: u32 = 0x1406;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_RGBA: u32 = 0x1908;
const GL_MODELVIEW: u32 = 0x1700;
const GL_PROJECTION: u32 = 0x1701;
const GL_VERTEX_ARRAY: u32 = 0x8074;
const GL_COLOR_ARRAY: u32 = 0x8076;
const GL_TEXTURE_COORD_ARRAY: u32 = 0x8078;
const GL_TEXTURE_ENV: u32 = 0x2300;
const GL_TEXTURE_ENV_MODE: u32 = 0x2200;

// OpenGL ES 2/3 state touched and restored by the rotated present path.
const GL_FRAMEBUFFER: u32 = 0x8D40;
const GL_RENDERBUFFER: u32 = 0x8D41;
const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
const GL_SCISSOR_TEST: u32 = 0x0C11;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;
const GL_BLEND: u32 = 0x0BE2;
const GL_DEPTH_TEST: u32 = 0x0B71;
const GL_CULL_FACE: u32 = 0x0B44;
const GL_DITHER: u32 = 0x0BD0;
const GL_POLYGON_OFFSET_FILL: u32 = 0x8037;
const GL_TEXTURE0: u32 = 0x84C0;
const GL_TEXTURE2: u32 = 0x84C2;
const GL_CURRENT_PROGRAM: u32 = 0x8B8D;
const GL_VERTEX_ARRAY_BINDING: u32 = 0x85B5;
const GL_ACTIVE_TEXTURE: u32 = 0x84E0;
/// `GL_TEXTURE_BINDING_2D`.
const GL_TEXTURE_BINDING_TARGET: u32 = 0x8069;
const GL_SAMPLER_BINDING: u32 = 0x8919;
const GL_COLOR_CLEAR_VALUE: u32 = 0x0C22;
const GL_COLOR_WRITEMASK: u32 = 0x0C23;
const GL_VIEWPORT: u32 = 0x0BA2;
const GL_SCISSOR_BOX: u32 = 0x0C10;

#[own_test]
fn es1_contexts_get_the_systems_oes_framebuffer_functions() {
    // The Pixel's PowerVR driver has no glGenFramebuffers in an OpenGL ES 1
    // context (the call jumped to address 0), so SpellCraft stopped at Play.
    // ES 1 contexts must reach the system's OES functions instead.
    setup();
    es1_context();
    for name in [
        "glGenFramebuffers",
        "glBindFramebuffer",
        "glGenRenderbuffers",
        "glRenderbufferStorage",
        "glCheckFramebufferStatus",
    ] {
        let oes = opengl::required(&format!("{name}OES"));
        assert_eq!(opengl::framebuffer_function(name), oes, "{name} in an ES 1 context");
    }
}

#[own_test]
fn es1_contexts_draw_textured_coloured_client_arrays() {
    setup();
    es1_context();
    es1_framebuffer(8, 8);
    call("glViewport", [0, 0, 8, 8], &[]);
    call(
        "glClearColor",
        [float_bits(0.0), float_bits(0.0), float_bits(0.0), float_bits(1.0)],
        &[],
    );
    call("glClear", [0x4000, 0, 0, 0], &[]);
    // A 2x1 texture: white, then red.
    let name = alloc(4);
    call("glGenTextures", [1, name, 0, 0], &[]);
    call("glBindTexture", [GL_TEXTURE_TARGET, mem().read_u32(name), 0, 0], &[]);
    call("glTexParameteri", [GL_TEXTURE_TARGET, 0x2801, 0x2600, 0], &[]);
    call("glTexParameteri", [GL_TEXTURE_TARGET, 0x2800, 0x2600, 0], &[]);
    let texels = words(&[0xFFFF_FFFF, 0xFF00_00FF]);
    call(
        "glTexImage2D",
        [GL_TEXTURE_TARGET, 0, GL_RGBA, 2],
        &[1, 0, GL_RGBA, GL_UNSIGNED_BYTE, texels],
    );
    call("glEnable", [GL_TEXTURE_TARGET, 0, 0, 0], &[]);
    call("glTexEnvi", [GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, 0x2100, 0], &[]);
    // Fixed-function matrices: glOrthof's six floats run from r0-r3 onto the stack.
    call("glMatrixMode", [GL_PROJECTION, 0, 0, 0], &[]);
    call("glLoadIdentity", [0; 4], &[]);
    call(
        "glOrthof",
        [float_bits(0.0), float_bits(8.0), float_bits(0.0), float_bits(8.0)],
        &[float_bits(-1.0), float_bits(1.0)],
    );
    call("glMatrixMode", [GL_MODELVIEW, 0, 0, 0], &[]);
    call("glLoadIdentity", [0; 4], &[]);
    call("glScalef", [float_bits(2.0), float_bits(2.0), float_bits(1.0), 0], &[]);
    // Client-side arrays (no buffer bound): read by the driver at draw time.
    let vertices = words(&[0.0, 0.0, 4.0, 0.0, 0.0, 4.0, 4.0, 4.0].map(f32::to_bits));
    let coords = words(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0].map(f32::to_bits));
    let colours = words(&[0xFF00_FFFF; 4]); // yellow
    let indices = words(&[0x0001_0000, 0x0001_0002, 0x0003_0002]);
    call("glEnableClientState", [GL_VERTEX_ARRAY, 0, 0, 0], &[]);
    call("glEnableClientState", [GL_TEXTURE_COORD_ARRAY, 0, 0, 0], &[]);
    call("glEnableClientState", [GL_COLOR_ARRAY, 0, 0, 0], &[]);
    call("glVertexPointer", [2, GL_FLOAT, 0, vertices], &[]);
    call("glTexCoordPointer", [2, GL_FLOAT, 0, coords], &[]);
    call("glColorPointer", [4, GL_UNSIGNED_BYTE, 0, colours], &[]);
    call("glDrawElements", [4, 6, 0x1403, indices], &[]);
    // The game can ask where its arrays are: its own guest pointer back.
    let out = alloc(4);
    call("glGetPointerv", [0x808E, out, 0, 0], &[]);
    assert_eq!(
        mem().read_u32(out),
        vertices,
        "GL_VERTEX_ARRAY_POINTER is the game's pointer"
    );
    let pixels = read_pixels(8, 8);
    assert_eq!(call("glGetError", [0; 4], &[]).0, 0, "no GL error");
    assert_eq!(pixel(&pixels, 8, 1, 4), [255, 255, 0, 255], "white texel times yellow");
    assert_eq!(pixel(&pixels, 8, 6, 4), [255, 0, 0, 255], "red texel times yellow");
    make_current(0);
}

/// Discarding Apple's read and draw framebuffer names succeeds with no GL error in ES 1.
#[own_test]
fn es1_discarding_the_read_or_draw_framebuffer_is_no_error() {
    setup();
    es1_context();
    es1_framebuffer(8, 8);
    let attachments = words(&[0x8CE0]);
    for target in [0x8CA8, 0x8CA9, GL_FRAMEBUFFER_OES] {
        call("glDiscardFramebufferEXT", [target, 1, attachments, 0], &[]);
        assert_eq!(
            call("glGetError", [0; 4], &[]).0,
            0,
            "no GL error discarding target {target:#x}"
        );
    }
    make_current(0);
}

#[own_test]
fn es1_frames_reach_the_window_and_the_game_state_stays() {
    setup();
    let context = es1_context();
    let (framebuffer, _) = es1_framebuffer(16, 24);
    eagl::set_drawable_size(context, 16, 24);
    // The game drew red, then left all kinds of state set.
    call(
        "glClearColor",
        [float_bits(1.0), float_bits(0.0), float_bits(0.0), float_bits(1.0)],
        &[],
    );
    call("glClear", [0x4000, 0, 0, 0], &[]);
    call(
        "glClearColor",
        [float_bits(0.25), float_bits(0.5), float_bits(0.75), float_bits(1.0)],
        &[],
    );
    call("glColorMask", [1, 0, 1, 1], &[]);
    call("glViewport", [1, 2, 3, 4], &[]);
    call("glEnable", [0x0C11, 0, 0, 0], &[]); // scissor
    call("glScissor", [0, 0, 1, 1], &[]);
    call("glEnable", [0x0BE2, 0, 0, 0], &[]); // blend
    call("glMatrixMode", [GL_MODELVIEW, 0, 0, 0], &[]);
    call("glLoadIdentity", [0; 4], &[]);
    call(
        "glTranslatef",
        [float_bits(5.0), float_bits(0.0), float_bits(0.0), 0],
        &[],
    );
    call("glMatrixMode", [GL_PROJECTION, 0, 0, 0], &[]);
    call("glLoadIdentity", [0; 4], &[]);
    call(
        "glOrthof",
        [float_bits(0.0), float_bits(16.0), float_bits(0.0), float_bits(16.0)],
        &[float_bits(-1.0), float_bits(1.0)],
    );
    let name = alloc(4);
    call("glGenTextures", [1, name, 0, 0], &[]);
    let texture = mem().read_u32(name);
    call("glBindTexture", [GL_TEXTURE_TARGET, texture, 0, 0], &[]);
    call("glTexEnvi", [GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, 0x0104, 0], &[]); // GL_ADD
    let vertices = words(&[0; 8]);
    call("glEnableClientState", [GL_VERTEX_ARRAY, 0, 0, 0], &[]);
    call("glVertexPointer", [3, GL_FLOAT, 12, vertices], &[]);
    let before = (gl_floats(0x0BA6, 16), gl_floats(0x0BA7, 16)); // modelview, projection

    let (window_width, window_height) = (64u32, 48u32);
    let test_window = eagl::use_test_window(window_width as i32, window_height as i32);
    assert_ne!(
        objc_runtime::send(context, "presentRenderbuffer:", &[GL_RENDERBUFFER_OES as usize]),
        0,
        "the frame was shown"
    );
    assert_eq!(call("glGetError", [0; 4], &[]).0, 0, "no GL error");

    // Everything the game set is as it was.
    assert_eq!(gl_ints(0x8CA6, 1), [framebuffer], "framebuffer binding");
    assert_eq!(gl_ints(0x0BA2, 4), [1, 2, 3, 4], "viewport");
    assert_eq!(gl_floats(0x0C22, 4), [0.25, 0.5, 0.75, 1.0], "clear colour");
    assert_eq!(gl_ints(0x0C23, 4), [1, 0, 1, 1], "colour mask");
    assert_eq!(call("glIsEnabled", [0x0C11, 0, 0, 0], &[]).0 & 0xff, 1, "scissor test");
    assert_eq!(gl_ints(0x0C10, 4), [0, 0, 1, 1], "scissor box");
    assert_eq!(call("glIsEnabled", [0x0BE2, 0, 0, 0], &[]).0 & 0xff, 1, "blending");
    assert_eq!(
        call("glIsEnabled", [GL_TEXTURE_TARGET, 0, 0, 0], &[]).0 & 0xff,
        0,
        "2D textures stay off"
    );
    assert_eq!(gl_ints(0x0BA0, 1), [GL_PROJECTION], "matrix mode");
    assert_eq!((gl_floats(0x0BA6, 16), gl_floats(0x0BA7, 16)), before, "matrices");
    assert_eq!(gl_ints(0x8069, 1), [texture], "texture binding");
    assert_eq!(gl_ints(0x84E0, 1), [0x84C0], "active texture");
    let mode = alloc(4);
    call("glGetTexEnviv", [GL_TEXTURE_ENV, GL_TEXTURE_ENV_MODE, mode, 0], &[]);
    assert_eq!(mem().read_u32(mode), 0x0104, "texture environment");
    assert_eq!(
        call("glIsEnabled", [GL_VERTEX_ARRAY, 0, 0, 0], &[]).0 & 0xff,
        1,
        "vertex array on"
    );
    assert_eq!(
        call("glIsEnabled", [GL_TEXTURE_COORD_ARRAY, 0, 0, 0], &[]).0 & 0xff,
        0,
        "texture coordinates off"
    );
    assert_eq!(
        [gl_ints(0x807A, 1)[0], gl_ints(0x807B, 1)[0], gl_ints(0x807C, 1)[0]],
        [3, GL_FLOAT, 12],
        "vertex array size, type, stride"
    );
    let out = alloc(4);
    call("glGetPointerv", [0x808E, out, 0, 0], &[]);
    assert_eq!(mem().read_u32(out), vertices, "vertex array pointer");

    // The window shows the game's red picture in its area, black around it.
    call("glBindFramebufferOES", [GL_FRAMEBUFFER_OES, 0, 0, 0], &[]);
    call("glColorMask", [1, 1, 1, 1], &[]);
    let pixels = read_pixels(window_width, window_height);
    call("glBindFramebufferOES", [GL_FRAMEBUFFER_OES, framebuffer, 0, 0], &[]);
    let (x0, y0, x1, y1) = eagl::picture_area(window_width as i32, window_height as i32);
    let (center_x, center_y) = (((x0 + x1) / 2) as u32, ((y0 + y1) / 2) as u32);
    assert_eq!(
        pixel(&pixels, window_width, center_x, center_y),
        [255, 0, 0, 255],
        "the picture reached the window"
    );
    assert_eq!(
        pixel(&pixels, window_width, x0 as u32 + 1, y0 as u32 + 1),
        [255, 0, 0, 255],
        "all of it"
    );
    if x0 > 0 || y0 > 0 {
        assert_eq!(
            pixel(&pixels, window_width, 0, 0),
            [0, 0, 0, 255],
            "black around the picture"
        );
    }
    drop(test_window);
    make_current(0);
}

/// Verifies rotated presentation driven by a `CAEAGLLayer` view transform without clobbering GL state.
#[own_test]
fn es3_frames_are_turned_with_the_layers_view_and_game_state_stays() {
    setup();
    let context = eagl_context(0);
    make_current(context);

    extern "C" fn gl_layer_class(_: objc_runtime::Class, _: objc_runtime::Sel) -> objc_runtime::Class {
        objc_runtime::class_named("CAEAGLLayer")
    }
    let gl_view_class = object::define_class("GLPresentView", "UIView", 8);
    object::class_methods(gl_view_class, &[("layerClass", gl_layer_class as usize)]);
    let window = objc_runtime::send(objc_runtime::class_named("UIWindow"), "alloc", &[]);
    views::send_rect(window, "initWithFrame:", Rect::new(0.0, 0.0, 568.0, 320.0));
    let view = objc_runtime::send(gl_view_class, "alloc", &[]);
    views::send_rect(view, "initWithFrame:", Rect::new(0.0, 0.0, 4.0, 4.0));
    views::view_state_mut(view).transform = Transform {
        a: 0.0,
        b: -1.0,
        c: 1.0,
        d: 0.0,
        tx: 0.0,
        ty: 0.0,
    };
    objc_runtime::send(window, "addSubview:", &[view]);
    let layer = objc_runtime::send(view, "layer", &[]);

    // A 4x4 renderbuffer in a framebuffer, its storage given by the layer.
    let names = alloc(8);
    call("glGenFramebuffers", [1, names, 0, 0], &[]);
    call("glGenRenderbuffers", [1, names + 4, 0, 0], &[]);
    let (framebuffer, renderbuffer) = (mem().read_u32(names), mem().read_u32(names + 4));
    call("glBindFramebuffer", [GL_FRAMEBUFFER, framebuffer, 0, 0], &[]);
    call("glBindRenderbuffer", [GL_RENDERBUFFER, renderbuffer, 0, 0], &[]);
    assert_ne!(
        objc_runtime::send(
            context,
            "renderbufferStorage:fromDrawable:",
            &[GL_RENDERBUFFER as usize, layer]
        ),
        0,
        "the layer gave the renderbuffer its storage"
    );
    call(
        "glFramebufferRenderbuffer",
        [GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_RENDERBUFFER, renderbuffer],
        &[],
    );
    assert_eq!(
        call("glCheckFramebufferStatus", [GL_FRAMEBUFFER, 0, 0, 0], &[]).0,
        0x8CD5,
        "the framebuffer is complete"
    );

    // A distinct colour in each quadrant (framebuffer coordinates, y up).
    call("glEnable", [GL_SCISSOR_TEST, 0, 0, 0], &[]);
    for (x, y, colour) in [
        (0u32, 0u32, [1.0f32, 0.0, 0.0]),
        (2, 0, [0.0, 1.0, 0.0]),
        (0, 2, [0.0, 0.0, 1.0]),
        (2, 2, [1.0, 1.0, 0.0]),
    ] {
        call("glScissor", [x, y, 2, 2], &[]);
        call(
            "glClearColor",
            [
                float_bits(colour[0]),
                float_bits(colour[1]),
                float_bits(colour[2]),
                float_bits(1.0),
            ],
            &[],
        );
        call("glClear", [GL_COLOR_BUFFER_BIT, 0, 0, 0], &[]);
    }

    // The game left all kinds of GL state set; presenting must not change it.
    call("glViewport", [1, 2, 3, 4], &[]);
    call(
        "glClearColor",
        [float_bits(0.25), float_bits(0.5), float_bits(0.75), float_bits(1.0)],
        &[],
    );
    call("glColorMask", [1, 0, 1, 1], &[]);
    for capability in [GL_BLEND, GL_DEPTH_TEST, GL_CULL_FACE, GL_DITHER, GL_POLYGON_OFFSET_FILL] {
        call("glEnable", [capability, 0, 0, 0], &[]);
    }
    call("glScissor", [0, 0, 1, 1], &[]);
    let vao_names = alloc(4);
    call("glGenVertexArrays", [1, vao_names, 0, 0], &[]);
    let vao = mem().read_u32(vao_names);
    call("glBindVertexArray", [vao, 0, 0, 0], &[]);
    call("glGenTextures", [1, names, 0, 0], &[]);
    let texture = mem().read_u32(names);
    call("glActiveTexture", [GL_TEXTURE0, 0, 0, 0], &[]);
    call("glBindTexture", [GL_TEXTURE_TARGET, texture, 0, 0], &[]);
    call("glGenSamplers", [1, names, 0, 0], &[]);
    let sampler = mem().read_u32(names);
    call("glBindSampler", [0, sampler, 0, 0], &[]);
    call("glActiveTexture", [GL_TEXTURE2, 0, 0, 0], &[]);

    let (window_width, window_height) = (64u32, 48u32);
    let test_window = eagl::use_test_window(window_width as i32, window_height as i32);
    assert_ne!(
        objc_runtime::send(context, "presentRenderbuffer:", &[GL_RENDERBUFFER as usize]),
        0,
        "the frame was shown"
    );
    assert_eq!(call("glGetError", [0; 4], &[]).0, 0, "no GL error");

    // Everything the game set is as it was.
    assert_eq!(gl_ints(GL_CURRENT_PROGRAM, 1), [0], "current program");
    assert_eq!(gl_ints(GL_VERTEX_ARRAY_BINDING, 1), [vao], "vertex array binding");
    assert_eq!(gl_ints(GL_ACTIVE_TEXTURE, 1), [GL_TEXTURE2], "active texture");
    call("glActiveTexture", [GL_TEXTURE0, 0, 0, 0], &[]);
    let unit0 = (
        gl_ints(GL_TEXTURE_BINDING_TARGET, 1)[0],
        gl_ints(GL_SAMPLER_BINDING, 1)[0],
    );
    call("glActiveTexture", [GL_TEXTURE2, 0, 0, 0], &[]);
    assert_eq!(unit0, (texture, sampler), "unit 0's texture and sampler");
    assert_eq!(gl_ints(GL_VIEWPORT, 4), [1, 2, 3, 4], "viewport");
    assert_eq!(
        gl_floats(GL_COLOR_CLEAR_VALUE, 4),
        [0.25, 0.5, 0.75, 1.0],
        "clear colour"
    );
    assert_eq!(gl_ints(GL_COLOR_WRITEMASK, 4), [1, 0, 1, 1], "colour mask");
    for (capability, name) in [
        (GL_BLEND, "blend"),
        (GL_DEPTH_TEST, "depth"),
        (GL_CULL_FACE, "cull"),
        (GL_DITHER, "dither"),
        (GL_POLYGON_OFFSET_FILL, "polygon offset"),
        (GL_SCISSOR_TEST, "scissor"),
    ] {
        assert_eq!(call("glIsEnabled", [capability, 0, 0, 0], &[]).0 & 0xff, 1, "{name}");
    }
    assert_eq!(gl_ints(GL_SCISSOR_BOX, 4), [0, 0, 1, 1], "scissor box");

    // The window shows the picture turned a quarter turn: the buffer's
    // top-left is the window's bottom-left, and so on around.
    call("glBindFramebuffer", [GL_FRAMEBUFFER, 0, 0, 0], &[]);
    call("glColorMask", [1, 1, 1, 1], &[]);
    let pixels = read_pixels(window_width, window_height);
    call("glBindFramebuffer", [GL_FRAMEBUFFER, framebuffer, 0, 0], &[]);
    let (x0, y0, x1, y1) = eagl::picture_area(window_width as i32, window_height as i32);
    assert_eq!(
        pixel(&pixels, window_width, x0 as u32 + 1, y0 as u32 + 1),
        [0, 0, 255, 255],
        "top-left lands bottom-left"
    );
    assert_eq!(
        pixel(&pixels, window_width, x1 as u32 - 1, y0 as u32 + 1),
        [255, 0, 0, 255],
        "bottom-left lands bottom-right"
    );
    assert_eq!(
        pixel(&pixels, window_width, x0 as u32 + 1, y1 as u32 - 1),
        [255, 255, 0, 255],
        "top-right lands top-left"
    );
    assert_eq!(
        pixel(&pixels, window_width, x1 as u32 - 1, y1 as u32 - 1),
        [0, 255, 0, 255],
        "bottom-right lands top-right"
    );

    drop(test_window);
    make_current(0);
}

/// Allocates and activates an OpenGL ES 1 `EAGLContext`.
fn es1_context() -> usize {
    let class = objc_runtime::class_named("EAGLContext");
    let context = objc_runtime::send(objc_runtime::send(class, "alloc", &[]), "initWithAPI:", &[1]);
    assert_ne!(context, 0, "an OpenGL ES 1 context was made");
    assert_eq!(objc_runtime::send(context, "API", &[]), 1);
    make_current(context);
    context
}

/// Creates and binds an ES 1 OES framebuffer with a `width` by `height` colour renderbuffer.
fn es1_framebuffer(width: u32, height: u32) -> (u32, u32) {
    let names = alloc(8);
    call("glGenFramebuffersOES", [1, names, 0, 0], &[]);
    call("glGenRenderbuffersOES", [1, names + 4, 0, 0], &[]);
    let (framebuffer, renderbuffer) = (mem().read_u32(names), mem().read_u32(names + 4));
    call("glBindFramebufferOES", [GL_FRAMEBUFFER_OES, framebuffer, 0, 0], &[]);
    call("glBindRenderbufferOES", [GL_RENDERBUFFER_OES, renderbuffer, 0, 0], &[]);
    call(
        "glRenderbufferStorageOES",
        [GL_RENDERBUFFER_OES, 0x8058, width, height],
        &[],
    );
    call(
        "glFramebufferRenderbufferOES",
        [GL_FRAMEBUFFER_OES, 0x8CE0, GL_RENDERBUFFER_OES, renderbuffer],
        &[],
    );
    assert_eq!(
        call("glCheckFramebufferStatusOES", [GL_FRAMEBUFFER_OES, 0, 0, 0], &[]).0,
        0x8CD5,
        "the framebuffer is complete"
    );
    (framebuffer, renderbuffer)
}

fn gl_ints(name: u32, count: u32) -> Vec<u32> {
    let out = alloc(count * 4);
    call("glGetIntegerv", [name, out, 0, 0], &[]);
    (0..count).map(|i| mem().read_u32(out + i * 4)).collect()
}

fn gl_floats(name: u32, count: u32) -> Vec<f32> {
    let out = alloc(count * 4);
    call("glGetFloatv", [name, out, 0, 0], &[]);
    floats(out, count)
}

/// Reads back RGBA pixels from the currently bound framebuffer (rows bottom-to-top).
fn read_pixels(width: u32, height: u32) -> Vec<u8> {
    let out = alloc(width * height * 4);
    call("glReadPixels", [0, 0, width, height], &[GL_RGBA, GL_UNSIGNED_BYTE, out]);
    mem().bytes(out, (width * height * 4) as usize).to_vec()
}

fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    pixels[at..at + 4].try_into().unwrap()
}
