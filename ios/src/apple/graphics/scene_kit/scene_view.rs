//! `SCNView` and `SCNRenderer` with display-link stepping and layer presentation.
//!
//! Used by `super::register` to expose SceneKit's interactive `UIView` subclass and offscreen
//! renderer. Steps actions, physics, and `SCNSceneRendererDelegate` callbacks on each tick and
//! has `super::frames` show the scene.
//!
//! Uses `super::action_runner`, `super::frames`, `super::held_nodes`, `super::math`, `super::physics_world`,
//! `super::scene`, `super::scene_queries`, `super::transaction`,
//! `crate::apple::core_data`, `crate::apple::graphics`,
//! `crate::apple::screens::views`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default constants, `register`, frame-stepping and display-link helpers,
//! and Objective-C methods for `SCNView` and `SCNRenderer`.

use super::action_runner::step_tree_actions;
use super::frames::{self, frame_image, overlay_scene, present_view_frame};
use super::held_nodes;
use super::line_hits::hits_under;
use super::math::ScnVector3;
use super::node_animations::presenting;
use super::particles;
use super::physics_world::step_physics_world;
use super::scene::{ensure_scene_children, scene_paused};
use super::scene_queries::{node_in_frustum, project_world_point, resolve_camera_matrices, unproject_screen_point};
use super::scene_sounds;
use super::transaction::{self, run_block_later};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::{drawing, metal, sprite_kit};
use crate::apple::screens::views::{view_state, window_of};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::doors::graphics::screen_points;

const OBJECT_INSTANCE_SIZE: usize = 8;
const VIEW_INSTANCE_SIZE: usize = 16;
const DEFAULT_PREFERRED_FPS: isize = 60;
const MAX_STEP_DELTA_SECONDS: f64 = 0.05;
/// Where a view or renderer keeps what `frames` asks for.
pub(super) const POINT_OF_VIEW: &str = "scnViewPOV";
pub(super) const AUTO_LIGHTING: &str = "scnViewAutoLighting";
pub(super) const ANTIALIASING: &str = "scnViewAA";
const FALLBACK_RENDER_SIZE: usize = 320;
const VIEWPORT: [&str; 2] = ["scnViewport.w", "scnViewport.h"];
const PARTICLE_LAST_TIME: &str = "scnParticleLastTime";
const PARTICLE_IDLE_LIMIT: f64 = 1.0;
const PARTICLE_FALLBACK_STEP: f64 = 1.0 / 60.0;

/// Registers `SCNView` and `SCNRenderer` Objective-C classes and methods.
pub(super) fn register() {
    register_scene_view();
    register_scene_renderer();
}

fn register_scene_view() {
    let view_class = define_class("SCNView", "UIView", VIEW_INSTANCE_SIZE);
    methods(
        view_class,
        &[
            ("initWithFrame:", view_init_with_frame as usize),
            ("initWithFrame:options:", view_init_with_frame_options as usize),
            ("didMoveToWindow", view_did_move_to_window as usize),
            ("scene", renderer_scene as usize),
            ("setScene:", view_set_scene as usize),
            ("pointOfView", renderer_point_of_view as usize),
            ("setPointOfView:", renderer_set_point_of_view as usize),
            ("isPlaying", renderer_is_playing as usize),
            ("setPlaying:", view_set_playing as usize),
            ("play:", view_play_action as usize),
            ("rendersContinuously", view_renders_continuously as usize),
            ("setRendersContinuously:", view_set_renders_continuously as usize),
            ("pause:", view_pause_action as usize),
            ("stop:", view_stop_action as usize),
            ("loops", renderer_loops as usize),
            ("setLoops:", renderer_set_loops as usize),
            ("autoenablesDefaultLighting", renderer_auto_lighting as usize),
            ("setAutoenablesDefaultLighting:", renderer_set_auto_lighting as usize),
            ("allowsCameraControl", view_allows_camera_control as usize),
            ("setAllowsCameraControl:", view_set_allows_camera_control as usize),
            ("showsStatistics", renderer_shows_statistics as usize),
            ("setShowsStatistics:", renderer_set_shows_statistics as usize),
            ("preferredFramesPerSecond", view_preferred_fps as usize),
            ("setPreferredFramesPerSecond:", view_set_preferred_fps as usize),
            ("delegate", renderer_delegate as usize),
            ("setDelegate:", renderer_set_delegate as usize),
            ("sceneTime", renderer_scene_time as usize),
            ("setSceneTime:", renderer_set_scene_time as usize),
            ("antialiasingMode", view_antialiasing_mode as usize),
            ("setAntialiasingMode:", view_set_antialiasing_mode as usize),
            ("hitTest:options:", renderer_hit_test as usize),
            ("projectPoint:", renderer_project_point as usize),
            ("unprojectPoint:", renderer_unproject_point as usize),
            (
                "isNodeInsideFrustum:withPointOfView:",
                renderer_node_in_frustum as usize,
            ),
            ("snapshot", view_snapshot as usize),
            (
                "presentScene:withTransition:incomingPointOfView:completionHandler:",
                renderer_present_scene as usize,
            ),
            ("_scnDisplayLinkTick:", view_display_link_tick as usize),
            ("dealloc", view_dealloc as usize),
        ],
    );
    frames::register("SCNView");
}

fn register_scene_renderer() {
    let renderer_class = define_class("SCNRenderer", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        renderer_class,
        &[
            ("rendererWithContext:options:", renderer_with_context as usize),
            ("rendererWithDevice:options:", renderer_with_device as usize),
        ],
    );
    methods(
        renderer_class,
        &[
            ("scene", renderer_scene as usize),
            ("setScene:", renderer_set_scene as usize),
            ("pointOfView", renderer_point_of_view as usize),
            ("setPointOfView:", renderer_set_point_of_view as usize),
            ("isPlaying", renderer_is_playing as usize),
            ("setPlaying:", renderer_set_playing as usize),
            ("loops", renderer_loops as usize),
            ("setLoops:", renderer_set_loops as usize),
            ("autoenablesDefaultLighting", renderer_auto_lighting as usize),
            ("setAutoenablesDefaultLighting:", renderer_set_auto_lighting as usize),
            ("showsStatistics", renderer_shows_statistics as usize),
            ("setShowsStatistics:", renderer_set_shows_statistics as usize),
            ("delegate", renderer_delegate as usize),
            ("setDelegate:", renderer_set_delegate as usize),
            ("sceneTime", renderer_scene_time as usize),
            ("setSceneTime:", renderer_set_scene_time as usize),
            ("hitTest:options:", renderer_hit_test as usize),
            ("projectPoint:", renderer_project_point as usize),
            ("unprojectPoint:", renderer_unproject_point as usize),
            (
                "isNodeInsideFrustum:withPointOfView:",
                renderer_node_in_frustum as usize,
            ),
            ("renderAtTime:", renderer_render_at_time as usize),
            (
                "snapshotAtTime:withSize:antialiasingMode:",
                renderer_snapshot_at_time as usize,
            ),
            ("dealloc", renderer_dealloc as usize),
            (
                "presentScene:withTransition:incomingPointOfView:completionHandler:",
                renderer_present_scene as usize,
            ),
        ],
    );
    frames::register("SCNRenderer");
}

pub(super) fn viewport_dimensions(object: Id) -> (f32, f32, f64) {
    if runtime::is_kind_of(object, runtime::class_named("UIView")) {
        let frame = view_state(object).frame;
        let (_, _, scale) = screen_points();
        let width = frame.size.width as f32;
        let height = frame.size.height as f32;
        if width > 0.0 && height > 0.0 {
            return (width, height, scale.max(1.0));
        }
    }
    if let Some(size) = viewport_size(object) {
        return (size.width as f32, size.height as f32, 1.0);
    }
    (FALLBACK_RENDER_SIZE as f32, FALLBACK_RENDER_SIZE as f32, 1.0)
}

/// The scene a view or renderer shows, or 0.
pub(super) fn scene_of(renderer: Id) -> Id {
    renderer_scene(renderer, 0)
}

/// The size in pixels of what a renderer last drew into, once it has.
pub(super) fn viewport_size(renderer: Id) -> Option<Size> {
    let [width, height] = VIEWPORT.map(|key| property_get(renderer, key).map(f64::from_bits));
    Some(Size {
        width: width?,
        height: height?,
    })
}

pub(super) fn set_viewport_size(renderer: Id, size: Size) {
    for (key, length) in VIEWPORT.into_iter().zip([size.width, size.height]) {
        property_set(renderer, key, length.to_bits());
    }
}

fn notify_delegate_time(delegate: Id, selector_name: &str, renderer: Id, time: f64) {
    if delegate == 0 || !runtime::responds(delegate, selector_name) {
        return;
    }
    let selector = runtime::sel(selector_name);
    if let Some(implementation) = runtime::imp_to_tell(delegate, selector) {
        let function: extern "C" fn(Id, Sel, Id, f64) = unsafe { std::mem::transmute(implementation) };
        function(delegate, selector, renderer, time);
    }
}

fn notify_delegate_scene_time(delegate: Id, selector_name: &str, renderer: Id, scene: Id, time: f64) {
    if delegate == 0 || !runtime::responds(delegate, selector_name) {
        return;
    }
    let selector = runtime::sel(selector_name);
    if let Some(implementation) = runtime::imp_to_tell(delegate, selector) {
        let function: extern "C" fn(Id, Sel, Id, Id, f64) = unsafe { std::mem::transmute(implementation) };
        function(delegate, selector, renderer, scene, time);
    }
}

/// Advances scene time, actions, and physics to `current_time`, telling the delegate as it goes.
///
/// Actions and physics run whether or not the view is `playing`, as they do in an `SCNView`. After a
/// break longer than `longest`, the scene goes on from where it was.
pub(super) fn step_scene(renderer: Id, current_time: f64, longest: f64) {
    if !current_time.is_finite() {
        return;
    }
    transaction::end_turn();
    let scene = renderer_scene(renderer, 0);
    let delegate = renderer_delegate(renderer, 0);
    let last_time = property_get(renderer, "scnLastTickTime")
        .map(f64::from_bits)
        .unwrap_or(current_time);
    let delta = (current_time - last_time).clamp(0.0, longest);
    property_set(renderer, "scnLastTickTime", current_time.to_bits());
    let particle_delta = particle_step_seconds(renderer, current_time);

    let (root_node, physics_world) = if scene != 0 {
        ensure_scene_children(scene)
    } else {
        (0, 0)
    };
    let running = root_node != 0 && !scene_paused(scene);
    if running && renderer_is_playing(renderer, 0) {
        let next_scene_time = renderer_scene_time(renderer, 0) + delta;
        renderer_set_scene_time(renderer, 0, next_scene_time);
    }
    notify_delegate_time(delegate, "renderer:updateAtTime:", renderer, current_time);
    if running {
        step_tree_actions(root_node, delta);
    }
    notify_delegate_time(delegate, "renderer:didApplyAnimationsAtTime:", renderer, current_time);
    if running && physics_world != 0 {
        step_physics_world(physics_world, root_node, delta);
    }
    if running {
        particles::step(root_node, physics_world, particle_delta);
    }
    notify_delegate_time(delegate, "renderer:didSimulatePhysicsAtTime:", renderer, current_time);
    held_nodes::step(root_node, renderer_point_of_view(renderer, 0), delta);
    super::camera_controller::step_inertia(delta);
    scene_sounds::step(root_node, renderer_point_of_view(renderer, 0));
    notify_delegate_time(delegate, "renderer:didApplyConstraintsAtTime:", renderer, current_time);
    let overlay = overlay_scene(renderer, 0);
    if overlay != 0 {
        sprite_kit::step_overlay(overlay, current_time, delta);
    }
}

pub(super) fn notify_will_render(renderer: Id, current_time: f64) {
    let (delegate, scene) = (renderer_delegate(renderer, 0), renderer_scene(renderer, 0));
    if scene != 0 {
        notify_delegate_scene_time(
            delegate,
            "renderer:willRenderScene:atTime:",
            renderer,
            scene,
            current_time,
        );
    }
}

pub(super) fn notify_did_render(renderer: Id, current_time: f64) {
    let (delegate, scene) = (renderer_delegate(renderer, 0), renderer_scene(renderer, 0));
    if scene != 0 {
        notify_delegate_scene_time(
            delegate,
            "renderer:didRenderScene:atTime:",
            renderer,
            scene,
            current_time,
        );
    }
}

/// Keeps a display link going while the view is in a window and has a scene to show.
fn sync_view_display_link(view: Id) {
    let wanted = renderer_scene(view, 0) != 0 && window_of(view) != 0;
    let existing = property_get(view, "scnDisplayLink").unwrap_or(0) as Id;
    if wanted {
        if existing == 0 {
            let link = runtime::send(
                runtime::class_named("CADisplayLink"),
                "displayLinkWithTarget:selector:",
                &[view, runtime::sel("_scnDisplayLinkTick:")],
            );
            if link != 0 {
                let fps = view_preferred_fps(view, 0);
                if fps > 0 {
                    runtime::send(link, "setPreferredFramesPerSecond:", &[fps as usize]);
                }
                let main_loop = runtime::send(runtime::class_named("NSRunLoop"), "mainRunLoop", &[]);
                let mode = string::make("kCFRunLoopCommonModes");
                runtime::send(link, "addToRunLoop:forMode:", &[main_loop, mode]);
                property_set_object(view, "scnDisplayLink", link);
            }
        } else {
            runtime::send(existing, "setPaused:", &[0]);
        }
    } else if existing != 0 {
        runtime::send(existing, "setPaused:", &[1]);
    }
}

fn stop_view_display_link(view: Id) {
    let existing = property_get(view, "scnDisplayLink").unwrap_or(0) as Id;
    if existing != 0 {
        runtime::send(existing, "invalidate", &[]);
        property_set_object(view, "scnDisplayLink", 0);
    }
}

/// Computes the renderer-owned particle step delta for `current_time`, updating the stored clock even when paused.
fn particle_step_seconds(renderer: Id, current_time: f64) -> f64 {
    let last_time = property_get(renderer, PARTICLE_LAST_TIME)
        .map(f64::from_bits)
        .unwrap_or(0.0);
    property_set(renderer, PARTICLE_LAST_TIME, current_time.to_bits());
    if last_time == 0.0 {
        return 0.0;
    }
    let elapsed = current_time - last_time;
    if elapsed <= 0.0 {
        0.0
    } else if elapsed > PARTICLE_IDLE_LIMIT {
        PARTICLE_FALLBACK_STEP
    } else {
        elapsed
    }
}

define_property!(renderer_scene, renderer_set_scene, "scnViewScene", id, 0);
define_property!(renderer_point_of_view, renderer_set_point_of_view, "scnViewPOV", id, 0);
define_property!(renderer_is_playing, renderer_set_playing, "scnViewPlaying", bool, false);
define_property!(renderer_loops, renderer_set_loops, "scnViewLoops", bool, true);
define_property!(
    renderer_auto_lighting,
    renderer_set_auto_lighting,
    "scnViewAutoLighting",
    bool,
    false
);
define_property!(
    renderer_shows_statistics,
    renderer_set_shows_statistics,
    "scnViewShowsStats",
    bool,
    false
);
define_property!(renderer_delegate, renderer_set_delegate, "scnViewDelegate", assign, 0);
define_property!(
    renderer_scene_time,
    renderer_set_scene_time,
    "scnViewSceneTime",
    f64,
    0.0
);
// Kept for the game to read back: a view here redraws on every frame either way.
define_property!(
    view_renders_continuously,
    view_set_renders_continuously,
    "scnViewContinuous",
    bool,
    false
);
define_property!(
    view_allows_camera_control,
    view_set_allows_camera_control,
    "scnViewCameraControl",
    bool,
    false
);
define_property!(
    view_preferred_fps,
    view_set_preferred_fps_raw,
    "scnViewPreferredFPS",
    isize,
    DEFAULT_PREFERRED_FPS
);
extern "C" fn view_antialiasing_mode(this: Id, _: Sel) -> usize {
    property_get(this, ANTIALIASING).unwrap_or(0) as usize
}

extern "C" fn view_set_antialiasing_mode(this: Id, _: Sel, value: usize) {
    property_set(this, ANTIALIASING, value as u64);
}

extern "C" fn view_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let selector = runtime::sel("initWithFrame:");
    let parent = runtime::class_named("UIView");
    let implementation = runtime::lock().lookup(parent, selector).expect("UIView initWithFrame:");
    let function: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
    let view = function(this, selector, frame);
    if view != 0 {
        property_set(view, "scnLastTickTime", run_loop::media_time().to_bits());
    }
    view
}

extern "C" fn view_init_with_frame_options(this: Id, selector: Sel, frame: Rect, _options: Id) -> Id {
    view_init_with_frame(this, selector, frame)
}

extern "C" fn view_did_move_to_window(this: Id, _: Sel) {
    if window_of(this) != 0 {
        present_view_frame(this);
        sync_view_display_link(this);
    } else {
        stop_view_display_link(this);
    }
}

extern "C" fn view_set_scene(this: Id, selector: Sel, scene: Id) {
    renderer_set_scene(this, selector, scene);
    if scene != 0 {
        ensure_scene_children(scene);
        // Drawn without stepping: the game may not be ready for delegate calls in `setScene:`.
        present_view_frame(this);
    }
    sync_view_display_link(this);
}

extern "C" fn view_set_playing(this: Id, selector: Sel, value: u8) {
    renderer_set_playing(this, selector, value);
    sync_view_display_link(this);
}

extern "C" fn view_play_action(this: Id, _: Sel, _sender: Id) {
    view_set_playing(this, 0, 1);
}

extern "C" fn view_pause_action(this: Id, _: Sel, _sender: Id) {
    view_set_playing(this, 0, 0);
}

extern "C" fn view_stop_action(this: Id, _: Sel, _sender: Id) {
    view_set_playing(this, 0, 0);
    renderer_set_scene_time(this, 0, 0.0);
}

extern "C" fn view_set_preferred_fps(this: Id, selector: Sel, fps: isize) {
    view_set_preferred_fps_raw(this, selector, fps);
    let link = property_get(this, "scnDisplayLink").unwrap_or(0) as Id;
    if link != 0 && fps > 0 {
        runtime::send(link, "setPreferredFramesPerSecond:", &[fps as usize]);
    }
}

extern "C" fn view_display_link_tick(this: Id, _: Sel, _display_link: Id) {
    let now = run_loop::media_time();
    step_scene(this, now, MAX_STEP_DELTA_SECONDS);
    notify_will_render(this, now);
    present_view_frame(this);
    notify_did_render(this, now);
}

extern "C" fn view_snapshot(this: Id, _: Sel) -> Id {
    let cg_image = frame_image(this, None);
    if cg_image == 0 {
        return 0;
    }
    let (_, _, scale) = viewport_dimensions(this);
    let image = drawing::uikit_image_from_cg(cg_image, scale, 0);
    counted::release(cg_image);
    counted::autorelease(image)
}

extern "C" fn view_dealloc(this: Id, _: Sel) {
    stop_view_display_link(this);
    end_object(this, "UIView");
}

extern "C" fn renderer_dealloc(this: Id, _: Sel) {
    end_object(this, "NSObject");
}

/// Lets go of the frames, then has the class `parent` end the object.
fn end_object(this: Id, parent: &str) {
    metal::forget_view(this);
    let overlay = overlay_scene(this, 0);
    if overlay != 0 {
        sprite_kit::change_overlay(this, overlay, 0);
    }
    let selector = runtime::sel("dealloc");
    let parent = runtime::class_named(parent);
    // Looked up first: the runtime lock must be let go before the parent's code takes it again.
    let found = runtime::lock().lookup(parent, selector);
    if let Some(implementation) = found {
        let super_dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
        super_dealloc(this, selector);
    }
}

extern "C" fn renderer_with_context(class: Class, _: Sel, context: Id, _options: Id) -> Id {
    let created = runtime::alloc_instance(class);
    property_set_object(created, "scnRendererContext", context);
    property_set(created, "scnLastTickTime", run_loop::media_time().to_bits());
    counted::autorelease(created)
}

extern "C" fn renderer_with_device(class: Class, _: Sel, device: Id, _options: Id) -> Id {
    let created = runtime::alloc_instance(class);
    property_set_object(created, "scnRendererDevice", device);
    property_set(created, "scnLastTickTime", run_loop::media_time().to_bits());
    counted::autorelease(created)
}

extern "C" fn renderer_render_at_time(this: Id, _: Sel, time: f64) {
    // There is no GPU context to draw into, so only the scene and its delegate move on.
    step_scene(this, time, f64::INFINITY);
    notify_will_render(this, time);
    notify_did_render(this, time);
}

extern "C" fn renderer_snapshot_at_time(this: Id, _: Sel, time: f64, size: Size, antialiasing: usize) -> Id {
    step_scene(this, time, f64::INFINITY);
    property_set(this, ANTIALIASING, antialiasing as u64);
    let cg_image = frame_image(this, Some((size.width, size.height)));
    if cg_image == 0 {
        return 0;
    }
    let image = drawing::uikit_image_from_cg(cg_image, 1.0, 0);
    counted::release(cg_image);
    counted::autorelease(image)
}

extern "C" fn renderer_hit_test(this: Id, _: Sel, point: Point, options: Id) -> Id {
    let scene = renderer_scene(this, 0);
    if scene == 0 {
        return collections::array_autoreleased(&[]);
    }
    let (root_node, _) = ensure_scene_children(scene);
    let (width, height, _) = viewport_dimensions(this);
    let camera = presenting(|| resolve_camera_matrices(root_node, renderer_point_of_view(this, 0), width, height));
    // What was touched is what was seen: moving things are where their animations have them.
    let (place, size) = ((point.x as f32, point.y as f32), (width, height));
    let hits = presenting(|| hits_under(root_node, &camera, place, size, options));
    collections::array_autoreleased(&hits)
}

extern "C" fn renderer_project_point(this: Id, _: Sel, point: ScnVector3) -> ScnVector3 {
    let scene = renderer_scene(this, 0);
    let root_node = if scene != 0 { ensure_scene_children(scene).0 } else { 0 };
    let (width, height, _) = viewport_dimensions(this);
    let camera = presenting(|| resolve_camera_matrices(root_node, renderer_point_of_view(this, 0), width, height));
    project_world_point(&camera, point, width, height)
}

extern "C" fn renderer_unproject_point(this: Id, _: Sel, point: ScnVector3) -> ScnVector3 {
    let scene = renderer_scene(this, 0);
    let root_node = if scene != 0 { ensure_scene_children(scene).0 } else { 0 };
    let (width, height, _) = viewport_dimensions(this);
    let camera = presenting(|| resolve_camera_matrices(root_node, renderer_point_of_view(this, 0), width, height));
    unproject_screen_point(&camera, point, width, height)
}

extern "C" fn renderer_node_in_frustum(this: Id, _: Sel, node: Id, point_of_view: Id) -> bool {
    let scene = renderer_scene(this, 0);
    let root_node = if scene != 0 { ensure_scene_children(scene).0 } else { 0 };
    let (width, height, _) = viewport_dimensions(this);
    let effective_pov = if point_of_view != 0 {
        point_of_view
    } else {
        renderer_point_of_view(this, 0)
    };
    let camera = presenting(|| resolve_camera_matrices(root_node, effective_pov, width, height));
    node_in_frustum(node, &camera)
}

extern "C" fn renderer_present_scene(
    this: Id,
    _: Sel,
    scene: Id,
    _transition: Id,
    point_of_view: Id,
    completion: usize,
) {
    renderer_set_scene(this, 0, scene);
    if point_of_view != 0 {
        renderer_set_point_of_view(this, 0, point_of_view);
    }
    if runtime::is_kind_of(this, runtime::class_named("UIView")) {
        present_view_frame(this);
        sync_view_display_link(this);
    }
    // Apple calls this after the transition, never from inside the call.
    run_block_later(completion, 0.0);
}
