//! Unit tests for Phase 6 (`CALayer` extras, GLSL shader rewriting, `GLKit`) and Phase 5B/5C fixes.
//!
//! Run by Cargo tests as a companion module of `crate::apple::graphics`. Verifies `CALayer` layout,
//! hit testing, and unit defaults; `move_global_initializers` edge cases; `GLKView`, `GLKBaseEffect`,
//! and matrix/projection math; plus regressions for `UICollectionView` scrolling, `UIDocument` close
//! errors, and `NSStream` cleared explicit delegates.
//!
//! Uses `super::{geometry, glkit::math, opengl::shaders}`, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object, properties}`, `crate::apple_objects::runtime`, and
//! `crate::loader::run`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;

use super::geometry::{Point, Rect, Size};
use super::glkit::math::{math_project, math_unproject, matrix4_invert, Matrix3, Matrix4, Vector3, IDENTITY_4};
use super::opengl::move_global_initializers;
use crate::apple::core_data::string;
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

static DOCUMENT_WRITE_SUCCEEDS: AtomicBool = AtomicBool::new(false);
static CLOSE_CALLBACK_CALLED: AtomicBool = AtomicBool::new(false);
static CLOSE_CALLBACK_RESULT: AtomicBool = AtomicBool::new(true);

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

#[own_test]
fn shader_rewriter_handles_trailing_comments_commented_main_and_arrays() {
    let source = "\
uniform float uniform_alpha;
uniform float uniform_beta;
float weight = uniform_alpha; // trailing comment
float pair[2] = float[2](uniform_alpha, uniform_beta);
// void main() { fake(); }
#if 1
#if 1
float nested = uniform_beta;
#endif
#endif
void main() {
    gl_FragColor = vec4(weight, pair[0], nested, 1.0);
}
";
    let rewritten = move_global_initializers(source);
    let main_position = rewritten.find("\nvoid main()").expect("real main header");
    let after_main = &rewritten[main_position..];
    assert!(after_main.contains("weight = uniform_alpha;"), "{rewritten}");
    assert!(after_main.contains("pair[0] = uniform_alpha;"), "{rewritten}");
    assert!(after_main.contains("pair[1] = uniform_beta;"), "{rewritten}");
    assert!(after_main.contains("nested = uniform_beta;"), "{rewritten}");
    assert!(rewritten.contains("float weight;"), "{rewritten}");
    assert!(rewritten.contains("float pair[2];"), "{rewritten}");
    assert!(rewritten[..main_position].contains("// void main() { fake(); }"));

    let dual_main = "\
uniform float uniform_gamma;
float gain = uniform_gamma;
float untouched = uniform_gamma; /* starts block
comment */
#ifdef ALT
void main() { gl_FragColor = vec4(gain); }
#else
void main() { gl_FragColor = vec4(gain * 2.0); }
#endif
";
    let rewritten_dual = move_global_initializers(dual_main);
    assert_eq!(
        rewritten_dual.matches("gain = uniform_gamma;").count(),
        2,
        "{rewritten_dual}"
    );
    assert!(
        rewritten_dual.contains("/* starts block\ncomment */"),
        "{rewritten_dual}"
    );
}

#[own_test]
fn layer_extras_and_glkit_classes_and_math_behave_consistently() {
    setup();
    let layer = runtime::send(runtime::class_named("CALayer"), "layer", &[]);
    let set_frame_selector = runtime::sel("setFrame:");
    let set_frame: extern "C" fn(Id, Sel, Rect) =
        unsafe { std::mem::transmute(runtime::imp_for(layer, set_frame_selector).expect("setFrame:")) };
    set_frame(layer, set_frame_selector, Rect::new(0.0, 0.0, 100.0, 50.0));

    let contents_rect_selector = runtime::sel("contentsRect");
    let get_rect: extern "C" fn(Id, Sel) -> Rect =
        unsafe { std::mem::transmute(runtime::imp_for(layer, contents_rect_selector).expect("contentsRect")) };
    assert_eq!(get_rect(layer, contents_rect_selector), Rect::new(0.0, 0.0, 1.0, 1.0));

    let hit_selector = runtime::sel("hitTest:");
    let hit_test: extern "C" fn(Id, Sel, Point) -> Id =
        unsafe { std::mem::transmute(runtime::imp_for(layer, hit_selector).expect("hitTest:")) };
    assert_eq!(hit_test(layer, hit_selector, Point { x: 20.0, y: 20.0 }), layer);
    assert_eq!(hit_test(layer, hit_selector, Point { x: 200.0, y: 20.0 }), 0);

    let child = runtime::send(runtime::class_named("CALayer"), "layer", &[]);
    let set_bounds_selector = runtime::sel("setBounds:");
    let set_bounds: extern "C" fn(Id, Sel, Rect) =
        unsafe { std::mem::transmute(runtime::imp_for(child, set_bounds_selector).expect("setBounds:")) };
    set_frame(child, set_frame_selector, Rect::new(0.0, 0.0, 200.0, 50.0));
    set_bounds(child, set_bounds_selector, Rect::new(0.0, 0.0, 100.0, 50.0));
    runtime::send(layer, "addSublayer:", &[child]);
    assert_eq!(hit_test(layer, hit_selector, Point { x: 150.0, y: 25.0 }), child);

    runtime::send(layer, "setNeedsLayout", &[]);
    assert_eq!(runtime::send(layer, "needsLayout", &[]) & 0xFF, 1);
    runtime::send(layer, "layoutIfNeeded", &[]);
    assert_eq!(runtime::send(layer, "needsLayout", &[]) & 0xFF, 0);

    runtime::send(layer, "setNeedsDisplay", &[]);
    assert_eq!(runtime::send(layer, "needsDisplay", &[]) & 0xFF, 1);
    runtime::send(layer, "displayIfNeeded", &[]);
    assert_eq!(runtime::send(layer, "needsDisplay", &[]) & 0xFF, 0);

    assert_eq!(
        runtime::send(runtime::class_named("GLKView"), "layerClass", &[]),
        runtime::class_named("CAEAGLLayer")
    );
    let effect = runtime::send(
        runtime::send(runtime::class_named("GLKBaseEffect"), "alloc", &[]),
        "init",
        &[],
    );
    let transform = runtime::send(effect, "transform", &[]);
    assert_ne!(transform, 0);
    assert_eq!(runtime::send(effect, "transform", &[]), transform);

    let scaled = Matrix4 {
        values: [
            2.0, 0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 0.0, 5.0, 0.0, 3.0, -2.0, 1.0, 1.0,
        ],
    };
    let set_modelview_selector = runtime::sel("setModelviewMatrix:");
    let set_modelview: extern "C" fn(Id, Sel, Matrix4) = unsafe {
        std::mem::transmute(runtime::imp_for(transform, set_modelview_selector).expect("setModelviewMatrix:"))
    };
    set_modelview(transform, set_modelview_selector, scaled);
    let normal_selector = runtime::sel("normalMatrix");
    let get_normal: extern "C" fn(Id, Sel) -> Matrix3 =
        unsafe { std::mem::transmute(runtime::imp_for(transform, normal_selector).expect("normalMatrix")) };
    let normal = get_normal(transform, normal_selector).values;
    assert!((normal[0] - 0.5).abs() < 1e-5);
    assert!((normal[4] - 0.25).abs() < 1e-5);
    assert!((normal[8] - 0.2).abs() < 1e-5);

    let tiny = Matrix4 {
        values: [
            1e-5, 0.0, 0.0, 0.0, 0.0, 1e-5, 0.0, 0.0, 0.0, 0.0, 1e-5, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
    };
    set_modelview(transform, set_modelview_selector, tiny);
    let tiny_normal = get_normal(transform, normal_selector).values;
    assert!((tiny_normal[0] - 100_000.0).abs() < 1.0, "{tiny_normal:?}");

    let stretched = Matrix4 {
        values: [
            1e8, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
    };
    set_modelview(transform, set_modelview_selector, stretched);
    let stretched_normal = get_normal(transform, normal_selector).values;
    assert!((stretched_normal[0] - 1e-8).abs() < 1e-11, "{stretched_normal:?}");
    assert!((stretched_normal[4] - 1.0).abs() < 1e-5, "{stretched_normal:?}");

    let mut invertible = 0u8;
    let inverse = matrix4_invert(scaled, &mut invertible);
    assert_eq!(invertible, 1);
    assert!((inverse.values[0] - 0.5).abs() < 1e-5);
    assert!((inverse.values[12] + 1.5).abs() < 1e-5);

    let viewport = [0i32, 0, 320, 480];
    let original = Vector3 {
        values: [0.25, -0.5, 0.2],
    };
    let projected = math_project(original, scaled, IDENTITY_4, viewport.as_ptr());
    let mut unprojected_ok = 0u8;
    let recovered = math_unproject(projected, scaled, IDENTITY_4, viewport.as_ptr(), &mut unprojected_ok);
    assert_eq!(unprojected_ok, 1);
    for axis in 0..3 {
        assert!((recovered.values[axis] - original.values[axis]).abs() < 1e-4);
    }
    counted::release(effect);
}

#[own_test]
fn collection_scroll_document_close_and_stream_delegate_regressions() {
    setup();
    let layout = runtime::send(
        runtime::send(runtime::class_named("UICollectionViewFlowLayout"), "alloc", &[]),
        "init",
        &[],
    );
    let collection_alloc = runtime::send(runtime::class_named("UICollectionView"), "alloc", &[]);
    let init_selector = runtime::sel("initWithFrame:collectionViewLayout:");
    let init_collection: extern "C" fn(Id, Sel, Rect, Id) -> Id =
        unsafe { std::mem::transmute(runtime::imp_for(collection_alloc, init_selector).expect("initWithFrame:")) };
    let collection = init_collection(
        collection_alloc,
        init_selector,
        Rect::new(0.0, 0.0, 200.0, 100.0),
        layout,
    );
    let set_size_selector = runtime::sel("setContentSize:");
    let set_size: extern "C" fn(Id, Sel, Size) =
        unsafe { std::mem::transmute(runtime::imp_for(collection, set_size_selector).expect("setContentSize:")) };
    set_size(
        collection,
        set_size_selector,
        Size {
            width: 200.0,
            height: 600.0,
        },
    );
    let set_offset_selector = runtime::sel("setContentOffset:");
    let set_offset: extern "C" fn(Id, Sel, Point) =
        unsafe { std::mem::transmute(runtime::imp_for(collection, set_offset_selector).expect("setContentOffset:")) };
    set_offset(collection, set_offset_selector, Point { x: 0.0, y: 240.0 });
    assert_eq!(view_state(collection).bounds_origin.y, 240.0);
    counted::release(collection);
    counted::release(layout);

    let failing_class = define_class("PhaseSixFailingDocument", "UIDocument", 16);
    methods(
        failing_class,
        &[(
            "writeContents:toURL:forSaveOperation:originalContentsURL:error:",
            fake_write_contents as usize,
        )],
    );
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make("/tmp/phase_six_doc_test.dat")],
    );
    let document = runtime::send(runtime::send(failing_class, "alloc", &[]), "initWithFileURL:", &[url]);
    DOCUMENT_WRITE_SUCCEEDS.store(true, Ordering::SeqCst);
    runtime::send(document, "saveToURL:forSaveOperation:completionHandler:", &[url, 0, 0]);
    assert_eq!(runtime::send(document, "documentState", &[]) & 1, 0);
    runtime::send(document, "updateChangeCount:", &[0]);
    assert_eq!(runtime::send(document, "hasUnsavedChanges", &[]) & 0xFF, 1);

    DOCUMENT_WRITE_SUCCEEDS.store(false, Ordering::SeqCst);
    CLOSE_CALLBACK_CALLED.store(false, Ordering::SeqCst);
    CLOSE_CALLBACK_RESULT.store(true, Ordering::SeqCst);
    #[repr(C)]
    struct CloseBlock {
        isa: usize,
        flags: i32,
        reserved: i32,
        invoke: extern "C" fn(*const CloseBlock, usize),
    }
    extern "C" fn record_close(_: *const CloseBlock, succeeded: usize) {
        CLOSE_CALLBACK_CALLED.store(true, Ordering::SeqCst);
        CLOSE_CALLBACK_RESULT.store(succeeded & 0xFF != 0, Ordering::SeqCst);
    }
    // Leaked: the queued call may run on another test's turn, after this test has ended.
    let block: &'static CloseBlock = Box::leak(Box::new(CloseBlock {
        isa: 0,
        flags: 1 << 28,
        reserved: 0,
        invoke: record_close,
    }));
    runtime::send(
        document,
        "closeWithCompletionHandler:",
        &[block as *const CloseBlock as usize],
    );
    assert_eq!(runtime::send(document, "hasUnsavedChanges", &[]) & 0xFF, 1);
    assert_eq!(runtime::send(document, "documentState", &[]) & 1, 0);
    counted::release(document);

    let stream = runtime::send(runtime::class_named("NSOutputStream"), "outputStreamToMemory", &[]);
    assert_eq!(runtime::send(stream, "delegate", &[]), stream);
    let delegate_class = define_class("PhaseSixStreamDelegate", "NSObject", 8);
    counted::count_class(delegate_class);
    let delegate = runtime::send(runtime::send(delegate_class, "alloc", &[]), "init", &[]);
    counted::track(delegate, |_| {});
    runtime::send(stream, "setDelegate:", &[delegate]);
    let pool = counted::pool_push();
    assert_eq!(runtime::send(stream, "delegate", &[]), delegate);
    counted::pool_pop(pool);
    counted::release(delegate);
    assert_eq!(runtime::send(stream, "delegate", &[]), 0);
    runtime::send(stream, "setDelegate:", &[0]);
    assert_eq!(runtime::send(stream, "delegate", &[]), stream);
}

extern "C" fn fake_write_contents(_: Id, _: Sel, _: Id, _: Id, _: usize, _: Id, _: usize) -> bool {
    DOCUMENT_WRITE_SUCCEEDS.load(Ordering::SeqCst)
}
