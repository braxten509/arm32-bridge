//! Shared SpriteKit per-instance state structs, default constants, and global lookup tables.
//!
//! Used by every sibling module in `sprite_kit` to store per-object Rust state outside the
//! Objective-C runtime lock and clean up entries when objects deallocate.
//!
//! Uses `super::{bridge, keyframes, transition}`, `crate::apple::graphics::{drawing, geometry}`,
//! `crate::apple::shared::counted`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default constants, state structs for nodes/sprites/labels/shapes/
//! emitters/scenes/views/textures, global mutex tables, and `cleanup_object`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use super::bridge::RetainedBlock;
use super::keyframes::Track;
use super::transition::TransitionKind;
use super::Vector;
use crate::apple::graphics::drawing::Bitmap;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

pub(super) const DEFAULT_GRAVITY_Y: f64 = -9.8;
pub(super) const DEFAULT_LABEL_FONT_SIZE: f64 = 32.0;
pub(super) const DEFAULT_MITER_LIMIT: f64 = 0.5;
pub(super) const DEFAULT_SCENE_BACKGROUND: [f64; 4] = [0.15, 0.15, 0.15, 1.0];
pub(super) const DEFAULT_WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
pub(super) const DEFAULT_CLEAR: [f64; 4] = [0.0, 0.0, 0.0, 0.0];
pub(super) const FULL_UNIT_RECT: Rect = Rect {
    origin: Point { x: 0.0, y: 0.0 },
    size: Size {
        width: 1.0,
        height: 1.0,
    },
};
pub(super) const CENTER_ANCHOR: Point = Point { x: 0.5, y: 0.5 };
pub(super) const ALL_MASK_BITS: u32 = u32::MAX;

/// Core scene-graph state attached to every `SKNode` instance.
#[derive(Clone)]
pub(super) struct NodeState {
    pub(super) position: Point,
    pub(super) z_position: f64,
    pub(super) z_rotation: f64,
    /// Turns around the x and the y axis; only an `SKTransformNode` has them.
    pub(super) tilt: Option<[f64; 2]>,
    /// Euler angles set via `setQuaternion:` without changing `xRotation`/`yRotation`/`zRotation`.
    pub(super) quaternion_angles: Option<[f64; 3]>,
    pub(super) x_scale: f64,
    pub(super) y_scale: f64,
    pub(super) speed: f64,
    pub(super) alpha: f64,
    pub(super) hidden: bool,
    pub(super) paused: bool,
    pub(super) user_interaction_enabled: bool,
    pub(super) name: Option<String>,
    /// The `NSString` handed back by `name`, made once so polling it does not allocate.
    pub(super) name_object: Id,
    pub(super) user_data: Id,
    pub(super) parent: Id,
    pub(super) children: Vec<Id>,
    pub(super) physics_body: Id,
    pub(super) constraints: Vec<Id>,
    pub(super) running_actions: Vec<RunningAction>,
}

impl Default for NodeState {
    fn default() -> Self {
        Self {
            position: Point::default(),
            z_position: 0.0,
            z_rotation: 0.0,
            tilt: None,
            quaternion_angles: None,
            x_scale: 1.0,
            y_scale: 1.0,
            speed: 1.0,
            alpha: 1.0,
            hidden: false,
            paused: false,
            user_interaction_enabled: false,
            name: None,
            name_object: 0,
            user_data: 0,
            parent: 0,
            children: Vec::new(),
            physics_body: 0,
            constraints: Vec::new(),
            running_actions: Vec::new(),
        }
    }
}

/// Active per-node running instance of an `SKAction`.
#[derive(Clone)]
pub(super) struct RunningAction {
    /// Finds this entry again after its runner was lent out to be stepped.
    pub(super) serial: u64,
    pub(super) key: Option<String>,
    pub(super) action_object: Id,
    /// `None` only while the action is being stepped.
    pub(super) runtime: Option<super::action_engine::ActionRunner>,
    pub(super) completion: Option<Arc<RetainedBlock>>,
}

/// State for `SKSpriteNode`.
#[derive(Clone)]
pub(super) struct SpriteState {
    pub(super) texture: Id,
    pub(super) normal_texture: Id,
    pub(super) size: Size,
    pub(super) anchor_point: Point,
    pub(super) color: [f64; 4],
    pub(super) color_object: Id,
    pub(super) color_blend_factor: f64,
    pub(super) blend_mode: isize,
    pub(super) center_rect: Rect,
    pub(super) lighting_bit_mask: u32,
    pub(super) shadow_cast_bit_mask: u32,
    pub(super) shadowed_bit_mask: u32,
    pub(super) shader: Id,
    pub(super) attribute_values: Id,
}

impl Default for SpriteState {
    fn default() -> Self {
        Self {
            texture: 0,
            normal_texture: 0,
            size: Size::default(),
            anchor_point: CENTER_ANCHOR,
            color: DEFAULT_WHITE,
            color_object: 0,
            color_blend_factor: 0.0,
            blend_mode: super::BLEND_MODE_ALPHA,
            center_rect: FULL_UNIT_RECT,
            lighting_bit_mask: 0,
            shadow_cast_bit_mask: 0,
            shadowed_bit_mask: 0,
            shader: 0,
            attribute_values: 0,
        }
    }
}

/// State for `SKLabelNode`.
#[derive(Clone)]
pub(super) struct LabelState {
    pub(super) text: Option<String>,
    pub(super) attributed_text: Id,
    pub(super) font_name: String,
    pub(super) font_size: f64,
    pub(super) font_color: [f64; 4],
    pub(super) font_color_object: Id,
    pub(super) color: [f64; 4],
    pub(super) color_object: Id,
    pub(super) color_blend_factor: f64,
    pub(super) horizontal_alignment: isize,
    pub(super) vertical_alignment: isize,
    pub(super) line_break_mode: isize,
    pub(super) number_of_lines: isize,
    pub(super) preferred_max_layout_width: f64,
    pub(super) blend_mode: isize,
}

impl Default for LabelState {
    fn default() -> Self {
        Self {
            text: None,
            attributed_text: 0,
            font_name: "HelveticaNeue-UltraLight".to_string(),
            font_size: DEFAULT_LABEL_FONT_SIZE,
            font_color: DEFAULT_WHITE,
            font_color_object: 0,
            color: DEFAULT_WHITE,
            color_object: 0,
            color_blend_factor: 0.0,
            horizontal_alignment: super::LABEL_ALIGN_HORIZONTAL_CENTER,
            vertical_alignment: super::LABEL_ALIGN_VERTICAL_BASELINE,
            line_break_mode: 4,
            number_of_lines: 1,
            preferred_max_layout_width: 0.0,
            blend_mode: super::BLEND_MODE_ALPHA,
        }
    }
}

/// State for `SKShapeNode`.
#[derive(Clone)]
pub(super) struct ShapeState {
    pub(super) path: Id,
    pub(super) stroke_color: [f64; 4],
    pub(super) stroke_color_object: Id,
    pub(super) fill_color: [f64; 4],
    pub(super) fill_color_object: Id,
    pub(super) line_width: f64,
    pub(super) glow_width: f64,
    pub(super) line_cap: i32,
    pub(super) line_join: i32,
    pub(super) miter_limit: f64,
    pub(super) antialiased: bool,
    pub(super) fill_texture: Id,
    pub(super) stroke_texture: Id,
    pub(super) blend_mode: isize,
}

impl Default for ShapeState {
    fn default() -> Self {
        Self {
            path: 0,
            stroke_color: DEFAULT_WHITE,
            stroke_color_object: 0,
            fill_color: DEFAULT_CLEAR,
            fill_color_object: 0,
            line_width: 1.0,
            glow_width: 0.0,
            line_cap: 0,
            line_join: 0,
            miter_limit: DEFAULT_MITER_LIMIT,
            antialiased: true,
            fill_texture: 0,
            stroke_texture: 0,
            blend_mode: super::BLEND_MODE_ALPHA,
        }
    }
}

/// A live particle simulated by `SKEmitterNode`.
#[derive(Clone, Copy)]
pub(super) struct Particle {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) velocity_x: f64,
    pub(super) velocity_y: f64,
    pub(super) age: f64,
    pub(super) lifetime: f64,
    pub(super) scale: f64,
    pub(super) rotation: f64,
    pub(super) rotation_speed: f64,
    pub(super) alpha: f64,
    pub(super) color: [f64; 4],
    /// How much of the texture's own color gives way to `color`.
    pub(super) color_blend: f64,
}

/// State for `SKEmitterNode`.
#[derive(Clone)]
pub(super) struct EmitterState {
    pub(super) particle_texture: Id,
    pub(super) particle_birth_rate: f64,
    pub(super) particle_emission_limit: usize,
    pub(super) emitted_count: usize,
    pub(super) emit_accumulator: f64,
    pub(super) particle_lifetime: f64,
    pub(super) particle_lifetime_range: f64,
    pub(super) particle_position: Point,
    pub(super) particle_position_range: Vector,
    pub(super) particle_speed: f64,
    pub(super) particle_speed_range: f64,
    pub(super) emission_angle: f64,
    pub(super) emission_angle_range: f64,
    pub(super) x_acceleration: f64,
    pub(super) y_acceleration: f64,
    pub(super) particle_size: Size,
    pub(super) particle_scale: f64,
    pub(super) particle_scale_range: f64,
    pub(super) particle_scale_speed: f64,
    pub(super) particle_alpha: f64,
    pub(super) particle_alpha_range: f64,
    pub(super) particle_alpha_speed: f64,
    pub(super) particle_rotation: f64,
    pub(super) particle_rotation_range: f64,
    pub(super) particle_rotation_speed: f64,
    pub(super) particle_color: [f64; 4],
    pub(super) particle_color_object: Id,
    pub(super) particle_color_blend_factor: f64,
    pub(super) particle_blend_mode: isize,
    pub(super) target_node: Id,
    /// How far each particle's color and its blend factor may lie from the usual, and how fast they change.
    pub(super) color_range: [f64; 4],
    pub(super) color_speed: [f64; 4],
    pub(super) color_blend_range: f64,
    pub(super) color_blend_speed: f64,
    /// What color, blend factor, alpha and scale are over a particle's life, from 0 to 1.
    pub(super) tracks: [Option<Arc<Track>>; 4],
    pub(super) particles: Vec<Particle>,
    pub(super) random_seed: u64,
}

impl Default for EmitterState {
    fn default() -> Self {
        Self {
            particle_texture: 0,
            particle_birth_rate: 0.0,
            particle_emission_limit: 0,
            emitted_count: 0,
            emit_accumulator: 0.0,
            particle_lifetime: 1.0,
            particle_lifetime_range: 0.0,
            particle_position: Point::default(),
            particle_position_range: Vector::default(),
            particle_speed: 0.0,
            particle_speed_range: 0.0,
            emission_angle: 0.0,
            emission_angle_range: 0.0,
            x_acceleration: 0.0,
            y_acceleration: 0.0,
            particle_size: Size {
                width: 8.0,
                height: 8.0,
            },
            particle_scale: 1.0,
            particle_scale_range: 0.0,
            particle_scale_speed: 0.0,
            particle_alpha: 1.0,
            particle_alpha_range: 0.0,
            particle_alpha_speed: 0.0,
            particle_rotation: 0.0,
            particle_rotation_range: 0.0,
            particle_rotation_speed: 0.0,
            particle_color: DEFAULT_WHITE,
            particle_color_object: 0,
            particle_color_blend_factor: 0.0,
            particle_blend_mode: super::BLEND_MODE_ALPHA,
            target_node: 0,
            color_range: [0.0; 4],
            color_speed: [0.0; 4],
            color_blend_range: 0.0,
            color_blend_speed: 0.0,
            tracks: [None, None, None, None],
            particles: Vec::new(),
            random_seed: 0x5EED_CAFE_1234_5678,
        }
    }
}

/// State for `SKScene`.
#[derive(Clone)]
pub(super) struct SceneState {
    pub(super) size: Size,
    pub(super) scale_mode: isize,
    pub(super) background_color: [f64; 4],
    pub(super) background_color_object: Id,
    pub(super) anchor_point: Point,
    pub(super) camera: Id,
    pub(super) view: Id,
    pub(super) physics_world: Id,
    pub(super) delegate: Id,
    pub(super) listener: Id,
}

impl Default for SceneState {
    fn default() -> Self {
        Self {
            size: Size::default(),
            scale_mode: 0,
            background_color: DEFAULT_SCENE_BACKGROUND,
            background_color_object: 0,
            anchor_point: Point::default(),
            camera: 0,
            view: 0,
            physics_world: 0,
            delegate: 0,
            listener: 0,
        }
    }
}

/// Active scene transition state rendered by `SKView`.
#[derive(Clone)]
pub(super) struct ActiveTransition {
    pub(super) outgoing_scene: Id,
    pub(super) kind: TransitionKind,
    pub(super) duration: f64,
    pub(super) elapsed: f64,
    pub(super) fade_color: [f64; 4],
    pub(super) pauses_incoming: bool,
    pub(super) pauses_outgoing: bool,
}

/// Per-instance runtime state for `SKView`.
pub(super) struct ViewRuntimeState {
    pub(super) scene: Id,
    pub(super) transition: Option<ActiveTransition>,
    pub(super) paused: bool,
    pub(super) shows_fps: bool,
    pub(super) shows_draw_count: bool,
    pub(super) shows_node_count: bool,
    pub(super) shows_quad_count: bool,
    pub(super) shows_physics: bool,
    pub(super) shows_fields: bool,
    pub(super) ignores_sibling_order: bool,
    pub(super) should_cull_non_visible_nodes: bool,
    pub(super) preferred_frames_per_second: isize,
    pub(super) frame_interval: isize,
    pub(super) allows_transparency: bool,
    pub(super) asynchronous: bool,
    pub(super) delegate: Id,
    pub(super) display_link: Id,
    pub(super) last_timestamp: Option<f64>,
}

impl Default for ViewRuntimeState {
    fn default() -> Self {
        Self {
            scene: 0,
            transition: None,
            paused: false,
            shows_fps: false,
            shows_draw_count: false,
            shows_node_count: false,
            shows_quad_count: false,
            shows_physics: false,
            shows_fields: false,
            ignores_sibling_order: false,
            should_cull_non_visible_nodes: true,
            preferred_frames_per_second: 60,
            frame_interval: 1,
            allows_transparency: false,
            asynchronous: true,
            delegate: 0,
            display_link: 0,
            last_timestamp: None,
        }
    }
}

/// State for `SKTexture`.
#[derive(Clone)]
pub(super) struct TextureState {
    pub(super) cg_image: Id,
    pub(super) bitmap: Option<Arc<Bitmap>>,
    pub(super) size: Size,
    pub(super) texture_rect: Rect,
    pub(super) filtering_mode: isize,
    pub(super) uses_mipmaps: bool,
}

impl Default for TextureState {
    fn default() -> Self {
        Self {
            cg_image: 0,
            bitmap: None,
            size: Size::default(),
            texture_rect: FULL_UNIT_RECT,
            filtering_mode: super::FILTERING_LINEAR,
            uses_mipmaps: false,
        }
    }
}

/// State for `SKTextureAtlas`.
#[derive(Clone, Default)]
pub(super) struct TextureAtlasState {
    /// Textures under every spelling a game may ask for.
    pub(super) entries: HashMap<String, Id>,
    /// One name per sprite, as `textureNames` reports them.
    pub(super) names: Vec<String>,
}

pub(super) static NODES: Mutex<Option<HashMap<Id, NodeState>>> = Mutex::new(None);
pub(super) static SPRITES: Mutex<Option<HashMap<Id, SpriteState>>> = Mutex::new(None);
pub(super) static LABELS: Mutex<Option<HashMap<Id, LabelState>>> = Mutex::new(None);
pub(super) static SHAPES: Mutex<Option<HashMap<Id, ShapeState>>> = Mutex::new(None);
pub(super) static EMITTERS: Mutex<Option<HashMap<Id, EmitterState>>> = Mutex::new(None);
pub(super) static SCENES: Mutex<Option<HashMap<Id, SceneState>>> = Mutex::new(None);
pub(super) static VIEWS: Mutex<Option<HashMap<Id, ViewRuntimeState>>> = Mutex::new(None);
pub(super) static TEXTURES: Mutex<Option<HashMap<Id, TextureState>>> = Mutex::new(None);
pub(super) static ATLASES: Mutex<Option<HashMap<Id, TextureAtlasState>>> = Mutex::new(None);
pub(super) static ACTIVE_CONTACT_TRACKER: Mutex<Option<HashMap<Id, HashSet<(Id, Id)>>>> = Mutex::new(None);

/// Cleans up SpriteKit state entries when an Objective-C object finishes deallocating.
pub(super) fn cleanup_object(object: Id) {
    let mut released_cg: Vec<Id> = Vec::new();
    let mut invalidated_link: Id = 0;

    // Taken out first and dropped without the lock: its actions let go of blocks and objects, which
    // may be the last hold on other nodes.
    let node = NODES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&object));
    if let Some(node_state) = node {
        let user_data = node_state.user_data;
        drop(node_state);
        if user_data != 0 {
            counted::release(user_data);
        }
    }
    if let Some(map) = SPRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
    if let Some(map) = LABELS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
    if let Some(map) = SHAPES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
    if let Some(map) = EMITTERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.remove(&object);
    }
    if let Some(map) = SCENES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
    if let Some(map) = VIEWS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        if let Some(view_state) = map.remove(&object) {
            invalidated_link = view_state.display_link;
        }
    }
    if let Some(map) = TEXTURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        if let Some(texture) = map.remove(&object) {
            if texture.cg_image != 0 {
                released_cg.push(texture.cg_image);
            }
        }
    }
    if let Some(map) = ATLASES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
    if let Some(map) = ACTIVE_CONTACT_TRACKER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.remove(&object);
    }
    super::action::cleanup_action(object);
    super::physics::cleanup_physics(object);
    super::physics_world::cleanup_world(object);
    super::constraints::cleanup_constraints(object);
    super::transition::cleanup_transitions(object);
    super::node_pictures::forget_picture(object);
    super::effects::forget_effect(object);
    super::shader_values::forget_numbers(object);
    super::tile_maps::forget_map(object);
    super::sound_nodes::forget_sound(object);
    super::video_nodes::forget_movie(object);
    crate::apple::graphics::metal::forget_view(object);

    if invalidated_link != 0 {
        runtime::send(invalidated_link, "invalidate", &[]);
    }
    for picture in released_cg {
        counted::release(picture);
    }
}
