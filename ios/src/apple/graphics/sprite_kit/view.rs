//! `SKView` display-link frame loop, scene presentation, and layer upload.
//!
//! Used by `sprite_kit::register` and `renderer` (`run_scene_frame`) to host SpriteKit scenes in
//! UIKit view hierarchies, execute Apple's per-frame update/action/physics/constraint/render
//! pipeline, and show the frames: drawn by the graphics chip, or painted here into `CALayer.contents`.
//!
//! Uses `super::{action_engine, bridge, chip, emitters, physics_engine, render, scene, state, texture,
//! touches, transition}`, `crate::apple::core_data::run_loop`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::screens::views`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `run_scene_frame`, the display-link tick
//! (`step_and_render_view`) with transitions and presentation, and `SKView` Objective-C methods.

use std::collections::HashMap;
use std::sync::Arc;

use super::action_engine::step_tree_actions;
use super::bridge::{send_f64, send_rect, send_void_f64, send_void_f64_object};
use super::chip::{node_bitmap, present_scene};
use super::emitters::step_tree_emitters;
use super::physics_engine::step_world;
use super::render::{blend_transition, render_node_bitmap, render_scene, NodeView};
use super::scene::{
    apply_tree_constraints, convert_point_from_view, convert_point_to_view, scene_state, set_scene_view,
};
use super::sound_nodes::step_sounds;
use super::state::{ActiveTransition, ViewRuntimeState, NODES, VIEWS};
use super::texture::make_texture_from_bitmap;
use super::touches::forward_touches;
use super::transition::transition_spec;
use super::video_nodes::step_videos;
use super::{SCALE_MODE_RESIZE_FILL, VIEW_INSTANCE_SIZE};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::metal::ViewFrame;
use crate::apple::screens::views::window_of;
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const MAX_FRAME_DELTA_SECONDS: f64 = 0.1;
const DEFAULT_FRAMES_PER_SECOND: isize = 60;
/// The finest scale worth the time when the processor paints.
const MOST_PAINTED_SCALE: f64 = 2.0;

/// Registers `SKView` (subclass of `UIView`) and its scene/presentation/touch methods.
pub(super) fn register() {
    let view_class = define_class("SKView", "UIView", VIEW_INSTANCE_SIZE);
    methods(
        view_class,
        &[
            ("presentScene:", view_present_scene as usize),
            ("presentScene:transition:", view_present_scene_transition as usize),
            ("scene", view_scene as usize),
            ("isPaused", view_is_paused as usize),
            ("setPaused:", view_set_paused as usize),
            ("showsFPS", view_shows_fps as usize),
            ("setShowsFPS:", view_set_shows_fps as usize),
            ("showsDrawCount", view_shows_draw_count as usize),
            ("setShowsDrawCount:", view_set_shows_draw_count as usize),
            ("showsNodeCount", view_shows_node_count as usize),
            ("setShowsNodeCount:", view_set_shows_node_count as usize),
            ("showsQuadCount", view_shows_quad_count as usize),
            ("setShowsQuadCount:", view_set_shows_quad_count as usize),
            ("showsPhysics", view_shows_physics as usize),
            ("setShowsPhysics:", view_set_shows_physics as usize),
            ("showsFields", view_shows_fields as usize),
            ("setShowsFields:", view_set_shows_fields as usize),
            ("ignoresSiblingOrder", view_ignores_sibling_order as usize),
            ("setIgnoresSiblingOrder:", view_set_ignores_sibling_order as usize),
            ("shouldCullNonVisibleNodes", view_should_cull as usize),
            ("setShouldCullNonVisibleNodes:", view_set_should_cull as usize),
            ("preferredFramesPerSecond", view_preferred_fps as usize),
            ("setPreferredFramesPerSecond:", view_set_preferred_fps as usize),
            ("frameInterval", view_frame_interval as usize),
            ("setFrameInterval:", view_set_frame_interval as usize),
            ("allowsTransparency", view_allows_transparency as usize),
            ("setAllowsTransparency:", view_set_allows_transparency as usize),
            ("isAsynchronous", view_is_asynchronous as usize),
            ("setAsynchronous:", view_set_asynchronous as usize),
            ("delegate", view_delegate as usize),
            ("setDelegate:", view_set_delegate as usize),
            ("convertPoint:toScene:", view_convert_point_to_scene as usize),
            ("convertPoint:fromScene:", view_convert_point_from_scene as usize),
            ("textureFromNode:", view_texture_from_node as usize),
            ("textureFromNode:crop:", view_texture_from_node_crop as usize),
            ("touchesBegan:withEvent:", view_touches_began as usize),
            ("touchesMoved:withEvent:", view_touches_moved as usize),
            ("touchesEnded:withEvent:", view_touches_ended as usize),
            ("touchesCancelled:withEvent:", view_touches_cancelled as usize),
            ("_skDisplayLinkTick:", view_display_link_tick as usize),
        ],
    );
}

/// Runs Apple's SpriteKit frame sequence for `scene` at `current_time` with step `delta_time`.
pub(super) fn run_scene_frame(scene: Id, current_time: f64, delta_time: f64) {
    if scene == 0 {
        return;
    }
    let paused = NODES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&scene))
        .is_some_and(|state| state.paused);
    let state = scene_state(scene);
    let delegate = state.delegate;

    if delegate != 0 && runtime::responds(delegate, "update:forScene:") {
        send_void_f64_object(delegate, "update:forScene:", current_time, scene);
    } else {
        send_void_f64(scene, "update:", current_time);
    }

    if !paused {
        step_tree_actions(scene, delta_time);
        step_tree_emitters(scene, delta_time);
    }
    step_sounds(scene);
    step_videos(scene);
    if delegate != 0 && runtime::responds(delegate, "didEvaluateActionsForScene:") {
        runtime::send(delegate, "didEvaluateActionsForScene:", &[scene]);
    } else {
        runtime::send(scene, "didEvaluateActions", &[]);
    }

    let world = state.physics_world;
    if world != 0 && !paused {
        step_world(world, delta_time);
    }
    if delegate != 0 && runtime::responds(delegate, "didSimulatePhysicsForScene:") {
        runtime::send(delegate, "didSimulatePhysicsForScene:", &[scene]);
    } else {
        runtime::send(scene, "didSimulatePhysics", &[]);
    }

    apply_tree_constraints(scene);
    if delegate != 0 && runtime::responds(delegate, "didApplyConstraintsForScene:") {
        runtime::send(delegate, "didApplyConstraintsForScene:", &[scene]);
    } else {
        runtime::send(scene, "didApplyConstraints", &[]);
    }

    if delegate != 0 && runtime::responds(delegate, "didFinishUpdateForScene:") {
        runtime::send(delegate, "didFinishUpdateForScene:", &[scene]);
    } else {
        runtime::send(scene, "didFinishUpdate", &[]);
    }
}

fn ensure_display_link(view: Id) {
    let existing = read_view(view, |state| state.display_link, 0);
    if existing != 0 {
        return;
    }
    let link_class = runtime::class_named("CADisplayLink");
    let run_loop_class = runtime::class_named("NSRunLoop");
    if link_class == 0 || run_loop_class == 0 {
        return;
    }
    let selector = runtime::sel("_skDisplayLinkTick:");
    let link = runtime::send(link_class, "displayLinkWithTarget:selector:", &[view, selector]);
    if link == 0 {
        return;
    }
    let (frames_per_second, interval, paused) = read_view(
        view,
        |state| (state.preferred_frames_per_second, state.frame_interval, state.paused),
        (60, 1, false),
    );
    runtime::send(link, "setPreferredFramesPerSecond:", &[frames_per_second as usize]);
    runtime::send(link, "setFrameInterval:", &[interval as usize]);
    runtime::send(link, "setPaused:", &[paused as usize]);
    let main_loop = runtime::send(run_loop_class, "mainRunLoop", &[]);
    if main_loop != 0 {
        runtime::send(link, "addToRunLoop:forMode:", &[main_loop, 0]);
    }
    with_view_mut(view, |state| state.display_link = link);
}

fn stop_display_link(view: Id) {
    let link = VIEWS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.get_mut(&view))
        .map(|state| std::mem::replace(&mut state.display_link, 0))
        .unwrap_or(0);
    if link != 0 {
        runtime::send(link, "invalidate", &[]);
    }
}

fn step_and_render_view(view: Id, current_time: f64) {
    // As on Apple, a view that is in no window does not run its scene.
    if window_of(view) == 0 {
        with_view_mut(view, |state| state.last_timestamp = None);
        return;
    }
    let (scene, paused, allows_transparency, delta_time, transition) = {
        let mut guard = VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard.get_or_insert_with(HashMap::new).entry(view).or_default();
        let previous = state.last_timestamp.replace(current_time);
        let delta = previous
            .map(|last| (current_time - last).clamp(0.0, MAX_FRAME_DELTA_SECONDS))
            .unwrap_or(1.0 / 60.0);
        (
            state.scene,
            state.paused,
            state.allows_transparency,
            delta,
            state.transition.clone(),
        )
    };
    if scene == 0 || paused {
        return;
    }
    resize_scene_to_view(scene, view);

    match transition {
        Some(active) => {
            if !active.pauses_outgoing && active.outgoing_scene != 0 {
                run_scene_frame(active.outgoing_scene, current_time, delta_time);
            }
            if !active.pauses_incoming {
                run_scene_frame(scene, current_time, delta_time);
            }
        }
        None => run_scene_frame(scene, current_time, delta_time),
    }
    // A callback may have presented another scene; the next tick draws that one.
    if read_view(view, |state| state.scene, 0) != scene {
        return;
    }

    let (transition, finished_outgoing) = advance_transition(view, delta_time);
    if finished_outgoing != 0 && finished_outgoing != scene {
        set_scene_view(finished_outgoing, 0);
    }
    counted::release(finished_outgoing);
    present_frame(view, scene, transition, allows_transparency);
}

/// Moves the running transition on, returning it while unfinished, else the scene that left.
fn advance_transition(view: Id, delta_time: f64) -> (Option<ActiveTransition>, Id) {
    let mut guard = VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&view)) else {
        return (None, 0);
    };
    let mut finished_outgoing = 0;
    if let Some(active) = state.transition.as_mut() {
        active.elapsed += delta_time;
        if active.elapsed >= active.duration {
            finished_outgoing = active.outgoing_scene;
            state.transition = None;
        }
    }
    (state.transition.clone(), finished_outgoing)
}

/// Keeps a `ResizeFill` scene the size of its view, which layout may change at any time.
pub(super) fn resize_scene_to_view(scene: Id, view: Id) {
    let state = scene_state(scene);
    if state.scale_mode == SCALE_MODE_RESIZE_FILL && send_rect(view, "bounds").size != state.size {
        set_scene_view(scene, view);
    }
}

/// Draws the scene (and any transition) and shows the picture: on the graphics chip if it can.
fn present_frame(view: Id, scene: Id, transition: Option<ActiveTransition>, allows_transparency: bool) {
    let bounds = send_rect(view, "bounds");
    let view_size = if bounds.size.width > 0.0 && bounds.size.height > 0.0 {
        bounds.size
    } else {
        scene_state(scene).size
    };
    let layer = runtime::send(view, "layer", &[]);
    if layer == 0 || !(view_size.width > 0.0 && view_size.height > 0.0) {
        return;
    }
    let scale = send_f64(view, "contentScaleFactor", 1.0).max(1.0);
    let next = ViewFrame {
        view,
        layer,
        size: view_size,
        scale,
        see_through: allows_transparency,
    };
    if present_scene(&next, scene, transition.as_ref()) {
        return;
    }
    let scale = scale.min(MOST_PAINTED_SCALE);
    let incoming = render_scene(view, scene, view_size, scale, allows_transparency);
    let frame = match &transition {
        Some(transition) => {
            let outgoing = render_scene(view, transition.outgoing_scene, view_size, scale, allows_transparency);
            blend_transition(outgoing, incoming, transition)
        }
        None => incoming,
    };
    let image = drawing::make_image_shared(Arc::new(frame.into_bitmap()));
    property_set(layer, "contentsScale", scale.to_bits());
    runtime::send(layer, "setContents:", &[image]);
    counted::release(image);
}

fn read_view<ResultType>(
    view: Id,
    read: impl FnOnce(&ViewRuntimeState) -> ResultType,
    fallback: ResultType,
) -> ResultType {
    let guard = VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&view))
        .map(read)
        .unwrap_or(fallback)
}

fn with_view_mut(view: Id, update: impl FnOnce(&mut ViewRuntimeState)) {
    let mut guard = VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.get_or_insert_with(HashMap::new).entry(view).or_default();
    update(state);
}

extern "C" fn view_present_scene(this: Id, _selector: Sel, next_scene: Id) {
    let (previous, leaving) = read_view(
        this,
        |state| {
            let leaving = state.transition.as_ref().map_or(0, |active| active.outgoing_scene);
            (state.scene, leaving)
        },
        (0, 0),
    );
    if previous != 0 && previous != next_scene {
        runtime::send(previous, "willMoveFromView:", &[this]);
        set_scene_view(previous, 0);
    }
    // The view holds the scene it shows and the one that a transition is moving out.
    counted::keep(next_scene);
    // A transition cut short has already told its old scene that it is leaving.
    if leaving != 0 && leaving != next_scene && leaving != previous {
        set_scene_view(leaving, 0);
    }
    with_view_mut(this, |state| {
        state.scene = next_scene;
        state.transition = None;
        state.last_timestamp = None;
    });
    // The display link runs the first frame: running it here would re-enter the caller's frame.
    if next_scene != 0 {
        set_scene_view(next_scene, this);
        ensure_display_link(this);
        runtime::send(next_scene, "didMoveToView:", &[this]);
    } else {
        stop_display_link(this);
    }
    counted::release(leaving);
    counted::release(previous);
}

extern "C" fn view_present_scene_transition(this: Id, _selector: Sel, next_scene: Id, transition: Id) {
    let previous = read_view(this, |state| state.scene, 0);
    let spec = transition_spec(transition)
        .filter(|spec| previous != 0 && next_scene != 0 && previous != next_scene && spec.duration > 0.0);
    let Some(spec) = spec else {
        view_present_scene(this, 0, next_scene);
        return;
    };
    runtime::send(previous, "willMoveFromView:", &[this]);
    let active = ActiveTransition {
        outgoing_scene: previous,
        kind: spec.kind,
        duration: spec.duration,
        elapsed: 0.0,
        fade_color: spec.fade_color,
        pauses_incoming: spec.pauses_incoming,
        pauses_outgoing: spec.pauses_outgoing,
    };
    counted::keep(next_scene);
    let mut cut_short = 0;
    with_view_mut(this, |state| {
        state.scene = next_scene;
        state.last_timestamp = None;
        cut_short = state.transition.replace(active).map_or(0, |old| old.outgoing_scene);
    });
    counted::release(cut_short);
    set_scene_view(next_scene, this);
    ensure_display_link(this);
    runtime::send(next_scene, "didMoveToView:", &[this]);
}

extern "C" fn view_scene(this: Id, _selector: Sel) -> Id {
    read_view(this, |state| state.scene, 0)
}

extern "C" fn view_is_paused(this: Id, _selector: Sel) -> bool {
    read_view(this, |state| state.paused, false)
}

extern "C" fn view_set_paused(this: Id, _selector: Sel, paused: u8) {
    let flag = paused != 0;
    let link = {
        let mut guard = VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard.get_or_insert_with(HashMap::new).entry(this).or_default();
        state.paused = flag;
        if !flag {
            state.last_timestamp = None;
        }
        state.display_link
    };
    if link != 0 {
        runtime::send(link, "setPaused:", &[flag as usize]);
    }
}

extern "C" fn view_shows_fps(this: Id, _selector: Sel) -> bool {
    read_view(this, |state| state.shows_fps, false)
}

extern "C" fn view_set_shows_fps(this: Id, _selector: Sel, value: u8) {
    with_view_mut(this, |state| state.shows_fps = value != 0);
}

extern "C" fn view_shows_draw_count(this: Id, _selector: Sel) -> bool {
    read_view(this, |state| state.shows_draw_count, false)
}

extern "C" fn view_set_shows_draw_count(this: Id, _selector: Sel, value: u8) {
    with_view_mut(this, |state| state.shows_draw_count = value != 0);
}

extern "C" fn view_shows_node_count(this: Id, _selector: Sel) -> bool {
    read_view(this, |state| state.shows_node_count, false)
}

extern "C" fn view_set_shows_node_count(this: Id, _selector: Sel, value: u8) {
    with_view_mut(this, |state| state.shows_node_count = value != 0);
}

extern "C" fn view_shows_quad_count(this: Id, _selector: Sel) -> bool {
    read_view(this, |state| state.shows_quad_count, false)
}

extern "C" fn view_set_shows_quad_count(this: Id, _selector: Sel, value: u8) {
    with_view_mut(this, |state| state.shows_quad_count = value != 0);
}

extern "C" fn view_shows_physics(this: Id, _selector: Sel) -> bool {
    read_view(this, |state| state.shows_physics, false)
}

extern "C" fn view_set_shows_physics(this: Id, _selector: Sel, value: u8) {
    with_view_mut(this, |state| state.shows_physics = value != 0);
}

extern "C" fn view_shows_fields(this: Id, _selector: Sel) -> bool {
    read_view(this, |state| state.shows_fields, false)
}

extern "C" fn view_set_shows_fields(this: Id, _selector: Sel, value: u8) {
    with_view_mut(this, |state| state.shows_fields = value != 0);
}

extern "C" fn view_ignores_sibling_order(this: Id, _selector: Sel) -> bool {
    read_view(this, |state| state.ignores_sibling_order, false)
}

extern "C" fn view_set_ignores_sibling_order(this: Id, _selector: Sel, value: u8) {
    with_view_mut(this, |state| state.ignores_sibling_order = value != 0);
}

extern "C" fn view_should_cull(this: Id, _selector: Sel) -> bool {
    read_view(this, |state| state.should_cull_non_visible_nodes, true)
}

extern "C" fn view_set_should_cull(this: Id, _selector: Sel, value: u8) {
    with_view_mut(this, |state| state.should_cull_non_visible_nodes = value != 0);
}

extern "C" fn view_preferred_fps(this: Id, _selector: Sel) -> isize {
    read_view(this, |state| state.preferred_frames_per_second, 60)
}

extern "C" fn view_set_preferred_fps(this: Id, _selector: Sel, frames_per_second: isize) {
    // Zero asks for the default rate.
    let clamped = if frames_per_second <= 0 {
        DEFAULT_FRAMES_PER_SECOND
    } else {
        frames_per_second
    };
    let link = {
        let mut guard = VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard.get_or_insert_with(HashMap::new).entry(this).or_default();
        state.preferred_frames_per_second = clamped;
        state.display_link
    };
    if link != 0 {
        runtime::send(link, "setPreferredFramesPerSecond:", &[clamped as usize]);
    }
}

extern "C" fn view_frame_interval(this: Id, _selector: Sel) -> isize {
    read_view(this, |state| state.frame_interval, 1)
}

extern "C" fn view_set_frame_interval(this: Id, _selector: Sel, interval: isize) {
    let clamped = interval.max(1);
    let link = {
        let mut guard = VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard.get_or_insert_with(HashMap::new).entry(this).or_default();
        state.frame_interval = clamped;
        state.display_link
    };
    if link != 0 {
        runtime::send(link, "setFrameInterval:", &[clamped as usize]);
    }
}

extern "C" fn view_allows_transparency(this: Id, _selector: Sel) -> bool {
    read_view(this, |state| state.allows_transparency, false)
}

extern "C" fn view_set_allows_transparency(this: Id, _selector: Sel, value: u8) {
    with_view_mut(this, |state| state.allows_transparency = value != 0);
}

extern "C" fn view_is_asynchronous(this: Id, _selector: Sel) -> bool {
    read_view(this, |state| state.asynchronous, true)
}

extern "C" fn view_set_asynchronous(this: Id, _selector: Sel, value: u8) {
    with_view_mut(this, |state| state.asynchronous = value != 0);
}

extern "C" fn view_delegate(this: Id, _selector: Sel) -> Id {
    read_view(this, |state| state.delegate, 0)
}

extern "C" fn view_set_delegate(this: Id, _selector: Sel, delegate: Id) {
    note_named(delegate);
    with_view_mut(this, |state| state.delegate = delegate);
}

extern "C" fn view_convert_point_to_scene(this: Id, _selector: Sel, point: Point, scene: Id) -> Point {
    let target = if scene != 0 { scene } else { view_scene(this, 0) };
    convert_point_from_view(target, this, point)
}

extern "C" fn view_convert_point_from_scene(this: Id, _selector: Sel, point: Point, scene: Id) -> Point {
    let target = if scene != 0 { scene } else { view_scene(this, 0) };
    convert_point_to_view(target, this, point)
}

extern "C" fn view_texture_from_node(this: Id, _selector: Sel, node: Id) -> Id {
    texture_from_node(this, node, None)
}

extern "C" fn view_texture_from_node_crop(this: Id, _selector: Sel, node: Id, crop: Rect) -> Id {
    texture_from_node(this, node, Some(crop))
}

fn texture_from_node(view: Id, node: Id, crop: Option<Rect>) -> Id {
    let scale = send_f64(view, "contentScaleFactor", 1.0).clamp(1.0, MOST_PAINTED_SCALE);
    let Some(shown) = NodeView::new(node, crop, scale) else {
        return 0;
    };
    let bitmap = node_bitmap(node, &shown).unwrap_or_else(|| render_node_bitmap(node, &shown));
    make_texture_from_bitmap(bitmap, shown.scale)
}

extern "C" fn view_touches_began(this: Id, _selector: Sel, touches: Id, event: Id) {
    forward_touches(this, view_scene(this, 0), "touchesBegan:withEvent:", touches, event);
}

extern "C" fn view_touches_moved(this: Id, _selector: Sel, touches: Id, event: Id) {
    forward_touches(this, view_scene(this, 0), "touchesMoved:withEvent:", touches, event);
}

extern "C" fn view_touches_ended(this: Id, _selector: Sel, touches: Id, event: Id) {
    forward_touches(this, view_scene(this, 0), "touchesEnded:withEvent:", touches, event);
}

extern "C" fn view_touches_cancelled(this: Id, _selector: Sel, touches: Id, event: Id) {
    forward_touches(this, view_scene(this, 0), "touchesCancelled:withEvent:", touches, event);
}

extern "C" fn view_display_link_tick(this: Id, _selector: Sel, display_link: Id) {
    let timestamp = if display_link != 0 {
        send_f64(display_link, "timestamp", run_loop::media_time())
    } else {
        run_loop::media_time()
    };
    step_and_render_view(this, timestamp);
}
