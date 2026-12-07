//! `GLKit` framework stand-ins (`GLKView`, `GLKViewController`, `GLKTextureLoader`, `GLKBaseEffect`).
//!
//! Registered by `crate::apple::register` after `eagl`, `opengl`, and `screens::controls`. Does
//! not re-register `GLKTextureLoader*` string constants already generated from `sdk_constants.tsv`.
//!
//! Uses `super::glkit_math`, `crate::apple::graphics::geometry`, `crate::apple::screens::{controls,
//! views}`, `crate::apple::shared::{counted, object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: layout constants, `register`, view and controller registration, texture
//! and effect registration, Objective-C properties, and method implementations.

use std::collections::HashMap;
use std::sync::Mutex;

use super::drawing;
use super::eagl;
use super::glkit_math::{matrix3_invert_and_transpose, register_math_symbols, Matrix3, Matrix4, IDENTITY_4};
use super::opengl::{
    glBindTexture, glGenTextures, glGetIntegerv, glTexImage2D, glTexParameteri, CLAMP_TO_EDGE, LINEAR, RGBA,
    TEXTURE_BINDING_TWO_DIMENSIONAL, TEXTURE_MAG_FILTER, TEXTURE_MIN_FILTER, TEXTURE_WRAP_HORIZONTAL,
    TEXTURE_WRAP_VERTICAL, UNSIGNED_BYTE,
};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views::{screen_points, view_state};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

const VIEW_INSTANCE_SIZE: usize = 16;
const OBJECT_INSTANCE_SIZE: usize = 8;
const TEXTURE_TARGET_TWO_DIMENSIONAL: u32 = 0x0DE1;
const TEXTURE_LOADER_ERROR_DOMAIN: &str = "GLKTextureLoaderErrorDomain";
const TEXTURE_LOADER_NO_CONTEXT_ERROR: isize = 12;

static TRANSFORM_MATRICES: Mutex<Option<HashMap<(Id, &'static str), Matrix4>>> = Mutex::new(None);

/// Registers `GLKit` Objective-C classes and C math symbols.
pub fn register(registry: &mut Registry) {
    register_view_and_controller();
    register_textures_and_effects();
    register_math_symbols(registry);
}

fn register_view_and_controller() {
    let view = define_class("GLKView", "UIView", VIEW_INSTANCE_SIZE);
    class_methods(view, &[("layerClass", glk_view_layer_class as usize)]);
    methods(
        view,
        &[
            ("initWithFrame:context:", glk_view_init_context as usize),
            ("delegate", glk_delegate as usize),
            ("setDelegate:", glk_set_delegate as usize),
            ("context", glk_context as usize),
            ("setContext:", glk_set_context as usize),
            ("drawableWidth", glk_drawable_width as usize),
            ("drawableHeight", glk_drawable_height as usize),
            ("drawableColorFormat", glk_color_format as usize),
            ("setDrawableColorFormat:", glk_set_color_format as usize),
            ("drawableDepthFormat", glk_depth_format as usize),
            ("setDrawableDepthFormat:", glk_set_depth_format as usize),
            ("drawableStencilFormat", glk_stencil_format as usize),
            ("setDrawableStencilFormat:", glk_set_stencil_format as usize),
            ("drawableMultisample", glk_multisample as usize),
            ("setDrawableMultisample:", glk_set_multisample as usize),
            ("enableSetNeedsDisplay", glk_enable_needs_display as usize),
            ("setEnableSetNeedsDisplay:", glk_set_enable_needs_display as usize),
            ("bindDrawable", stubs::return_nothing as usize),
            ("deleteDrawable", stubs::return_nothing as usize),
            ("display", glk_view_display as usize),
            ("snapshot", stubs::return_nil as usize),
        ],
    );

    let controller = define_class("GLKViewController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        controller,
        &[
            ("loadView", glk_controller_load_view as usize),
            ("delegate", glk_delegate as usize),
            ("setDelegate:", glk_set_delegate as usize),
            ("preferredFramesPerSecond", glk_preferred_frames_per_second as usize),
            (
                "setPreferredFramesPerSecond:",
                glk_set_preferred_frames_per_second as usize,
            ),
            ("framesPerSecond", glk_preferred_frames_per_second as usize),
            ("isPaused", glk_paused as usize),
            ("setPaused:", glk_set_paused as usize),
            ("framesDisplayed", glk_frames_displayed as usize),
            ("timeSinceFirstResume", zero_seconds as usize),
            ("timeSinceLastResume", zero_seconds as usize),
            ("timeSinceLastUpdate", zero_seconds as usize),
            ("timeSinceLastDraw", zero_seconds as usize),
            ("pauseOnWillResignActive", glk_pause_resign as usize),
            ("setPauseOnWillResignActive:", glk_set_pause_resign as usize),
            ("resumeOnDidBecomeActive", glk_resume_active as usize),
            ("setResumeOnDidBecomeActive:", glk_set_resume_active as usize),
            ("glkView:drawInRect:", glk_controller_draw as usize),
        ],
    );
    let _ = glk_set_frames_unused;
}

fn register_textures_and_effects() {
    let info = define_class("GLKTextureInfo", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        info,
        &[
            ("name", texture_name as usize),
            ("target", texture_target as usize),
            ("width", texture_width as usize),
            ("height", texture_height as usize),
            ("alphaState", texture_alpha_state as usize),
            ("textureOrigin", texture_origin as usize),
            ("containsMipmaps", texture_mipmaps as usize),
        ],
    );

    let loader = define_class("GLKTextureLoader", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        loader,
        &[
            ("textureWithContentsOfFile:options:error:", loader_from_file as usize),
            ("textureWithContentsOfURL:options:error:", loader_from_url as usize),
            ("textureWithData:options:error:", loader_from_data as usize),
            ("textureWithCGImage:options:error:", loader_from_cg_image as usize),
        ],
    );
    methods(
        loader,
        &[
            ("initWithSharegroup:", loader_init_sharegroup as usize),
            (
                "textureWithContentsOfFile:options:queue:completionHandler:",
                loader_async_file as usize,
            ),
            (
                "textureWithContentsOfURL:options:queue:completionHandler:",
                loader_async_url as usize,
            ),
            (
                "textureWithData:options:queue:completionHandler:",
                loader_async_data as usize,
            ),
            (
                "textureWithCGImage:options:queue:completionHandler:",
                loader_async_cg_image as usize,
            ),
        ],
    );

    let property = define_class("GLKEffectProperty", "NSObject", OBJECT_INSTANCE_SIZE);
    let _ = property;
    let transform = define_class("GLKEffectPropertyTransform", "GLKEffectProperty", OBJECT_INSTANCE_SIZE);
    methods(
        transform,
        &[
            ("modelviewMatrix", transform_modelview as usize),
            ("setModelviewMatrix:", transform_set_modelview as usize),
            ("projectionMatrix", transform_projection as usize),
            ("setProjectionMatrix:", transform_set_projection as usize),
            ("normalMatrix", transform_normal as usize),
            ("dealloc", transform_dealloc as usize),
        ],
    );
    let _ = define_class("GLKEffectPropertyMaterial", "GLKEffectProperty", OBJECT_INSTANCE_SIZE);
    let light = define_class("GLKEffectPropertyLight", "GLKEffectProperty", OBJECT_INSTANCE_SIZE);
    methods(
        light,
        &[
            ("enabled", effect_enabled as usize),
            ("setEnabled:", effect_set_enabled as usize),
        ],
    );
    let texture = define_class("GLKEffectPropertyTexture", "GLKEffectProperty", OBJECT_INSTANCE_SIZE);
    methods(
        texture,
        &[
            ("enabled", effect_enabled as usize),
            ("setEnabled:", effect_set_enabled as usize),
            ("name", texture_name as usize),
            ("setName:", texture_set_name as usize),
            ("target", texture_target as usize),
            ("setTarget:", texture_set_target as usize),
            ("envMode", effect_environment_mode as usize),
            ("setEnvMode:", effect_set_environment_mode as usize),
        ],
    );
    let fog = define_class("GLKEffectPropertyFog", "GLKEffectProperty", OBJECT_INSTANCE_SIZE);
    methods(
        fog,
        &[
            ("enabled", effect_enabled as usize),
            ("setEnabled:", effect_set_enabled as usize),
        ],
    );

    let effect = define_class("GLKBaseEffect", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        effect,
        &[
            ("transform", effect_transform as usize),
            ("light0", effect_light_zero as usize),
            ("light1", effect_light_one as usize),
            ("light2", effect_light_two as usize),
            ("material", effect_material as usize),
            ("texture2d0", effect_texture_zero as usize),
            ("texture2d1", effect_texture_one as usize),
            ("fog", effect_fog as usize),
            ("lightingType", effect_lighting_type as usize),
            ("setLightingType:", effect_set_lighting_type as usize),
            ("lightModelTwoSided", effect_two_sided as usize),
            ("setLightModelTwoSided:", effect_set_two_sided as usize),
            ("useConstantColor", effect_use_constant_color as usize),
            ("setUseConstantColor:", effect_set_use_constant_color as usize),
            ("colorMaterialEnabled", effect_color_material as usize),
            ("setColorMaterialEnabled:", effect_set_color_material as usize),
            ("textureOrder", effect_texture_order as usize),
            ("setTextureOrder:", effect_set_texture_order as usize),
            ("label", effect_label as usize),
            ("setLabel:", effect_set_label as usize),
            ("prepareToDraw", stubs::return_nothing as usize),
        ],
    );
}

define_property!(glk_delegate, glk_set_delegate, "delegate", assign, 0);
define_property!(glk_context, glk_set_context, "context", id, 0);
define_property!(glk_color_format, glk_set_color_format, "drawableColorFormat", isize, 0);
define_property!(glk_depth_format, glk_set_depth_format, "drawableDepthFormat", isize, 0);
define_property!(
    glk_stencil_format,
    glk_set_stencil_format,
    "drawableStencilFormat",
    isize,
    0
);
define_property!(glk_multisample, glk_set_multisample, "drawableMultisample", isize, 0);
define_property!(
    glk_enable_needs_display,
    glk_set_enable_needs_display,
    "enableSetNeedsDisplay",
    bool,
    true
);
define_property!(
    glk_preferred_frames_per_second,
    glk_set_preferred_frames_per_second,
    "preferredFramesPerSecond",
    isize,
    30
);
define_property!(glk_paused, glk_set_paused, "paused", bool, false);
define_property!(glk_frames_displayed, glk_set_frames_unused, "framesDisplayed", isize, 0);
define_property!(glk_pause_resign, glk_set_pause_resign, "pauseOnResign", bool, true);
define_property!(glk_resume_active, glk_set_resume_active, "resumeOnActive", bool, true);
define_property!(effect_enabled, effect_set_enabled, "enabled", bool, false);
define_property!(
    effect_environment_mode,
    effect_set_environment_mode,
    "envMode",
    isize,
    1
);
define_property!(effect_lighting_type, effect_set_lighting_type, "lightingType", isize, 0);
define_property!(
    effect_two_sided,
    effect_set_two_sided,
    "lightModelTwoSided",
    bool,
    false
);
define_property!(
    effect_use_constant_color,
    effect_set_use_constant_color,
    "useConstantColor",
    bool,
    true
);
define_property!(
    effect_color_material,
    effect_set_color_material,
    "colorMaterialEnabled",
    bool,
    false
);
define_property!(effect_texture_order, effect_set_texture_order, "textureOrder", copy, 0);
define_property!(effect_label, effect_set_label, "label", copy, 0);

extern "C" fn zero_seconds(_: Id, _: Sel) -> f64 {
    0.0
}

extern "C" fn glk_view_layer_class(_: Class, _: Sel) -> Class {
    runtime::class_named("CAEAGLLayer")
}

extern "C" fn glk_view_init_context(this: Id, _: Sel, frame: Rect, context: Id) -> Id {
    let selector = runtime::sel("initWithFrame:");
    let parent = runtime::class_named("UIView");
    let imp = runtime::lock().lookup(parent, selector).expect("UIView initWithFrame:");
    let function: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(imp) };
    let view = function(this, selector, frame);
    if view != 0 {
        property_set_object(view, "context", context);
    }
    view
}

extern "C" fn glk_drawable_width(this: Id, _: Sel) -> isize {
    let (_, _, scale) = screen_points();
    (view_state(this).frame.size.width * scale).round() as isize
}

extern "C" fn glk_drawable_height(this: Id, _: Sel) -> isize {
    let (_, _, scale) = screen_points();
    (view_state(this).frame.size.height * scale).round() as isize
}

extern "C" fn glk_view_display(this: Id, _: Sel) {
    let bounds = Rect::new(
        0.0,
        0.0,
        view_state(this).frame.size.width,
        view_state(this).frame.size.height,
    );
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, "glkView:drawInRect:") {
        let selector = runtime::sel("glkView:drawInRect:");
        if let Some(imp) = runtime::imp_for(delegate, selector) {
            let function: extern "C" fn(Id, Sel, Id, Rect) = unsafe { std::mem::transmute(imp) };
            function(delegate, selector, this, bounds);
        }
    }
}

extern "C" fn glk_controller_load_view(this: Id, _: Sel) {
    let (w, h, _) = screen_points();
    let allocated = runtime::send(runtime::class_named("GLKView"), "alloc", &[]);
    let view = glk_view_init_context(allocated, 0, Rect::new(0.0, 0.0, w, h), 0);
    property_set(view, "delegate", this as u64);
    runtime::send(this, "setView:", &[view]);
    counted::release(view);
}

extern "C" fn glk_controller_draw(_this: Id, _: Sel, _view: Id, _rect: Rect) {}

fn write_loader_error(error_out: *mut Id, message: &str) {
    if !error_out.is_null() {
        let error = extras::error(TEXTURE_LOADER_ERROR_DOMAIN, TEXTURE_LOADER_NO_CONTEXT_ERROR, message);
        unsafe { *error_out = error };
    }
}

fn upload_bitmap_texture(bitmap: &drawing::Bitmap) -> Option<u32> {
    if eagl::current_egl_context() == 0 || bitmap.width == 0 || bitmap.height == 0 || bitmap.bits_per_pixel != 32 {
        return None;
    }
    let row_bytes = bitmap.width * 4;
    if bitmap.bytes_per_row < row_bytes || bitmap.data.len() < bitmap.bytes_per_row * bitmap.height {
        return None;
    }
    let packed: Vec<u8>;
    let pixel_pointer = if bitmap.bytes_per_row == row_bytes {
        bitmap.data.as_ptr()
    } else {
        packed = (0..bitmap.height)
            .flat_map(|row| {
                let start = row * bitmap.bytes_per_row;
                &bitmap.data[start..start + row_bytes]
            })
            .copied()
            .collect();
        packed.as_ptr()
    };
    let mut previous = 0i32;
    let mut created = 0u32;
    unsafe {
        glGetIntegerv(TEXTURE_BINDING_TWO_DIMENSIONAL, &mut previous);
        glGenTextures(1, &mut created);
        if created == 0 {
            return None;
        }
        glBindTexture(TEXTURE_TARGET_TWO_DIMENSIONAL, created);
        glTexParameteri(TEXTURE_TARGET_TWO_DIMENSIONAL, TEXTURE_MIN_FILTER, LINEAR as i32);
        glTexParameteri(TEXTURE_TARGET_TWO_DIMENSIONAL, TEXTURE_MAG_FILTER, LINEAR as i32);
        glTexParameteri(
            TEXTURE_TARGET_TWO_DIMENSIONAL,
            TEXTURE_WRAP_HORIZONTAL,
            CLAMP_TO_EDGE as i32,
        );
        glTexParameteri(
            TEXTURE_TARGET_TWO_DIMENSIONAL,
            TEXTURE_WRAP_VERTICAL,
            CLAMP_TO_EDGE as i32,
        );
        glTexImage2D(
            TEXTURE_TARGET_TWO_DIMENSIONAL,
            0,
            RGBA as i32,
            bitmap.width as i32,
            bitmap.height as i32,
            0,
            RGBA,
            UNSIGNED_BYTE,
            pixel_pointer.cast(),
        );
        glBindTexture(TEXTURE_TARGET_TWO_DIMENSIONAL, previous as u32);
    }
    Some(created)
}

fn info_from_ui_image(image: Id, error_out: *mut Id) -> Id {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
    if image == 0 {
        write_loader_error(error_out, "GLKTextureLoader could not decode image");
        return 0;
    }
    let cg_image = drawing::image_cg(image);
    let Some(bitmap) = drawing::image_bitmap(cg_image) else {
        write_loader_error(error_out, "GLKTextureLoader image has no backing bitmap");
        return 0;
    };
    let Some(texture) = upload_bitmap_texture(&bitmap) else {
        write_loader_error(error_out, "GLKTextureLoader requires an active OpenGL ES context");
        return 0;
    };
    let info = runtime::alloc_instance(runtime::class_named("GLKTextureInfo"));
    property_set(info, "textureName", texture as u64);
    property_set(info, "textureTarget", TEXTURE_TARGET_TWO_DIMENSIONAL as u64);
    property_set(info, "textureWidth", bitmap.width as u64);
    property_set(info, "textureHeight", bitmap.height as u64);
    counted::autorelease(info)
}

fn deliver_texture_async(info: Id, error: Id, handler: usize) {
    if handler == 0 {
        return;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    if copied == 0 {
        return;
    }
    if info != 0 {
        counted::keep(info);
    }
    if error != 0 {
        counted::keep(error);
    }
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let header = copied as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(copied, info, error);
        block_release(copied as *mut BlockHeader);
        if info != 0 {
            counted::release(info);
        }
        if error != 0 {
            counted::release(error);
        }
    })));
}

extern "C" fn texture_name(this: Id, _: Sel) -> u32 {
    property_get(this, "textureName").unwrap_or(0) as u32
}

extern "C" fn texture_set_name(this: Id, _: Sel, value: u32) {
    property_set(this, "textureName", value as u64);
}

extern "C" fn texture_target(this: Id, _: Sel) -> u32 {
    property_get(this, "textureTarget").unwrap_or(TEXTURE_TARGET_TWO_DIMENSIONAL as u64) as u32
}

extern "C" fn texture_set_target(this: Id, _: Sel, value: u32) {
    property_set(this, "textureTarget", value as u64);
}

extern "C" fn texture_width(this: Id, _: Sel) -> u32 {
    property_get(this, "textureWidth").unwrap_or(0) as u32
}

extern "C" fn texture_height(this: Id, _: Sel) -> u32 {
    property_get(this, "textureHeight").unwrap_or(0) as u32
}

extern "C" fn texture_alpha_state(_this: Id, _: Sel) -> isize {
    0
}

extern "C" fn texture_origin(_this: Id, _: Sel) -> isize {
    1
}

extern "C" fn texture_mipmaps(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn loader_init_sharegroup(this: Id, _: Sel, _group: Id) -> Id {
    this
}

extern "C" fn loader_from_file(_: Class, _: Sel, path: Id, _options: Id, error: *mut Id) -> Id {
    let image = runtime::send(runtime::class_named("UIImage"), "imageWithContentsOfFile:", &[path]);
    info_from_ui_image(image, error)
}

extern "C" fn loader_from_url(class: Class, selector: Sel, url: Id, options: Id, error: *mut Id) -> Id {
    let path = if url == 0 { 0 } else { runtime::send(url, "path", &[]) };
    loader_from_file(class, selector, path, options, error)
}

extern "C" fn loader_from_data(_: Class, _: Sel, bytes: Id, _options: Id, error: *mut Id) -> Id {
    let image = runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[bytes]);
    info_from_ui_image(image, error)
}

extern "C" fn loader_from_cg_image(_: Class, _: Sel, cg_image: Id, _options: Id, error: *mut Id) -> Id {
    let image = runtime::send(runtime::class_named("UIImage"), "imageWithCGImage:", &[cg_image]);
    info_from_ui_image(image, error)
}

extern "C" fn loader_async_file(_this: Id, _: Sel, path: Id, options: Id, _queue: usize, handler: usize) {
    let mut error = 0;
    let info = loader_from_file(0, 0, path, options, &mut error);
    deliver_texture_async(info, error, handler);
}

extern "C" fn loader_async_url(_this: Id, _: Sel, url: Id, options: Id, _queue: usize, handler: usize) {
    let mut error = 0;
    let info = loader_from_url(0, 0, url, options, &mut error);
    deliver_texture_async(info, error, handler);
}

extern "C" fn loader_async_data(_this: Id, _: Sel, bytes: Id, options: Id, _queue: usize, handler: usize) {
    let mut error = 0;
    let info = loader_from_data(0, 0, bytes, options, &mut error);
    deliver_texture_async(info, error, handler);
}

extern "C" fn loader_async_cg_image(_this: Id, _: Sel, cg_image: Id, options: Id, _queue: usize, handler: usize) {
    let mut error = 0;
    let info = loader_from_cg_image(0, 0, cg_image, options, &mut error);
    deliver_texture_async(info, error, handler);
}

fn lazy_property(this: Id, key: &'static str, class_name: &str) -> Id {
    let existing = property_get(this, key).unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let created = runtime::alloc_instance(runtime::class_named(class_name));
    property_set_object(this, key, created);
    counted::release(created);
    created
}

extern "C" fn effect_transform(this: Id, _: Sel) -> Id {
    lazy_property(this, "transform", "GLKEffectPropertyTransform")
}

extern "C" fn effect_light_zero(this: Id, _: Sel) -> Id {
    lazy_property(this, "light0", "GLKEffectPropertyLight")
}

extern "C" fn effect_light_one(this: Id, _: Sel) -> Id {
    lazy_property(this, "light1", "GLKEffectPropertyLight")
}

extern "C" fn effect_light_two(this: Id, _: Sel) -> Id {
    lazy_property(this, "light2", "GLKEffectPropertyLight")
}

extern "C" fn effect_material(this: Id, _: Sel) -> Id {
    lazy_property(this, "material", "GLKEffectPropertyMaterial")
}

extern "C" fn effect_texture_zero(this: Id, _: Sel) -> Id {
    lazy_property(this, "texture2d0", "GLKEffectPropertyTexture")
}

extern "C" fn effect_texture_one(this: Id, _: Sel) -> Id {
    lazy_property(this, "texture2d1", "GLKEffectPropertyTexture")
}

extern "C" fn effect_fog(this: Id, _: Sel) -> Id {
    lazy_property(this, "fog", "GLKEffectPropertyFog")
}

fn read_matrix4(this: Id, key: &'static str) -> Matrix4 {
    TRANSFORM_MATRICES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&(this, key)).copied())
        .unwrap_or(IDENTITY_4)
}

fn write_matrix4(this: Id, key: &'static str, value: Matrix4) {
    TRANSFORM_MATRICES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert((this, key), value);
}

extern "C" fn transform_modelview(this: Id, _: Sel) -> Matrix4 {
    read_matrix4(this, "modelviewMatrix")
}

extern "C" fn transform_set_modelview(this: Id, _: Sel, value: Matrix4) {
    write_matrix4(this, "modelviewMatrix", value);
}

extern "C" fn transform_projection(this: Id, _: Sel) -> Matrix4 {
    read_matrix4(this, "projectionMatrix")
}

extern "C" fn transform_set_projection(this: Id, _: Sel, value: Matrix4) {
    write_matrix4(this, "projectionMatrix", value);
}

extern "C" fn transform_normal(this: Id, _: Sel) -> Matrix3 {
    let matrix = read_matrix4(this, "modelviewMatrix").values;
    let upper = Matrix3 {
        values: [
            matrix[0], matrix[1], matrix[2], matrix[4], matrix[5], matrix[6], matrix[8], matrix[9], matrix[10],
        ],
    };
    matrix3_invert_and_transpose(upper, std::ptr::null_mut())
}

extern "C" fn transform_dealloc(this: Id, _: Sel) {
    if let Some(table) = TRANSFORM_MATRICES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&(this, "modelviewMatrix"));
        table.remove(&(this, "projectionMatrix"));
    }
    let selector = runtime::sel("dealloc");
    let parent = runtime::class_named("NSObject");
    let implementation = runtime::lock().lookup(parent, selector);
    if let Some(implementation) = implementation {
        let super_dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
        super_dealloc(this, selector);
    }
}
