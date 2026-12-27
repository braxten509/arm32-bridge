//! Nodes, bodies and textures as Apple's scene editor saved them: `initWithCoder:` of every node.
//!
//! Used by `sprite_kit::register`; `super::saved_files` opens the files. Uses the state of each kind of node in
//! `super::state`, `super::{node, physics, saved_actions, saved_tiles, scene, texture}`,
//! `services::system::saved_entries` and `graphics::drawing`.
//!
//! What the entries are called and mean was read from scene files that open projects publish. What is there only
//! for the editor (whether it was paused, what it previewed) is left alone.
//!
//! Main parts, in order: `register`, any node, each kind of node, bodies, and textures.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::action::action_spec;
use super::bridge::class_is;
use super::keyframes::track_of;
use super::node::{ensure_node, node_add_child, node_set_constraints, node_set_physics_body, read_node, with_node_mut};
use super::node_actions::attach_action;
use super::physics::{make_body, with_body_mut, PIXELS_PER_METER};
use super::physics_shapes::{body_with_bodies, polygon_body, BodyShape};
use super::physics_world::WORLDS;
use super::scene::ensure_scene_state;
use super::state::{NodeState, TextureState, EMITTERS, LABELS, SCENES, SHAPES, SPRITES, TEXTURES};
use super::texture::{sub_texture_from, texture_size, texture_with_image_named};
use super::texture_atlas::texture_of_atlas;
use super::{saved_tiles, Vector};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::services::system::saved_classes::make_saved;
use crate::apple::services::system::saved_entries::Saved;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Shapes of a saved body.
const CIRCLE: i64 = 1;
const BOX: i64 = 2;

pub(super) fn register() {
    methods(
        runtime::class_named("SKNode"),
        &[
            ("initWithCoder:", node_init_with_coder as usize),
            ("encodeWithCoder:", node_encode_with_coder as usize),
        ],
    );
    make_saved(&["SKTexture"], make_texture);
    make_saved(&["PKPhysicsBody", "SKPhysicsBody"], make_saved_body);
}

fn encode_object(coder: Id, key: &str, value: Id) {
    runtime::send(coder, "encodeObject:forKey:", &[value, string::hand_out(key)]);
}

pub(super) fn encode_float(coder: Id, key: &str, value: f32) {
    let selector = runtime::sel("encodeFloat:forKey:");
    if let Some(implementation) = runtime::imp_for(coder, selector) {
        let function: extern "C" fn(Id, Sel, f32, Id) = unsafe { std::mem::transmute(implementation) };
        function(coder, selector, value, string::hand_out(key));
    }
}

/// Encodes base `SKNode` properties into `coder` using Apple's SpriteKit archive keys.
pub(super) fn encode_node(this: Id, coder: Id) {
    let state = read_node(this, Clone::clone, NodeState::default());
    let point_value = counted::autorelease(collections::value_with(collections::POINT_TYPE, &state.position));
    let children = runtime::send(
        runtime::class_named("NSMutableArray"),
        "arrayWithArray:",
        &[counted::autorelease(collections::array_from(&state.children))],
    );
    let attributes = runtime::send(runtime::class_named("NSDictionary"), "dictionary", &[]);
    let (x_rotation, y_rotation) = state.tilt.map_or((0.0, 0.0), |[x, y]| (x, y));
    encode_object(coder, "_version", collections::number_int(51_005_001));
    encode_object(coder, "_position", point_value);
    encode_object(coder, "_zPosition", collections::number_float(state.z_position));
    encode_object(coder, "_zRotation", collections::number_float(state.z_rotation));
    encode_object(coder, "_xRotation", collections::number_float(x_rotation));
    encode_object(coder, "_yRotation", collections::number_float(y_rotation));
    encode_object(coder, "_xScale", collections::number_float(state.x_scale));
    encode_object(coder, "_yScale", collections::number_float(state.y_scale));
    encode_object(coder, "_opacity", collections::number_float(state.alpha));
    encode_object(coder, "_hidden", collections::number_bool(state.hidden));
    encode_object(coder, "_paused", collections::number_bool(state.paused));
    encode_object(coder, "_skcPaused", collections::number_bool(state.paused));
    encode_object(coder, "_name", state.name.as_deref().map_or(0, string::hand_out));
    encode_object(coder, "_children", children);
    encode_object(coder, "_actions", 0);
    encode_object(coder, "_keyedActions", 0);
    encode_object(coder, "_userData", state.user_data);
    encode_object(coder, "_attributeValues", attributes);
    encode_object(coder, "_constraints", 0);
    encode_object(coder, "_reachConstraints", 0);
    encode_object(coder, "_PKPhysicsBody", state.physics_body);
    encode_object(
        coder,
        "_originalClass",
        string::hand_out(&string::describe_class_of(this)),
    );
}

extern "C" fn node_encode_with_coder(this: Id, _: Sel, coder: Id) {
    encode_node(this, coder);
}

/// Changes what one of the kit's tables keeps of an object.
fn change<State: Default>(table: &Mutex<Option<HashMap<Id, State>>>, object: Id, work: impl FnOnce(&mut State)) {
    let mut table = table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(table.get_or_insert_with(HashMap::new).entry(object).or_default());
}

/// The object of an entry, kept for the node; 0 for none.
fn kept(saved: &Saved, key: &str) -> Id {
    match saved.object(key) {
        0 => 0,
        object => counted::retain(object),
    }
}

fn vector(point: Point) -> Vector {
    Vector { x: point.x, y: point.y }
}

// ----- Any node -----

extern "C" fn node_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    ensure_node(this);
    let saved = Saved::of(coder);
    let kinds: [(&str, fn(Id, &Saved)); 10] = [
        ("SKSpriteNode", read_sprite),
        ("SKLabelNode", read_label),
        ("SKShapeNode", read_shape),
        ("SKEmitterNode", read_emitter),
        ("SKScene", read_scene),
        ("SKFieldNode", super::physics_fields::read_saved),
        ("SKAudioNode", super::sound_nodes::read_saved),
        ("SKTileMapNode", saved_tiles::read_map),
        ("SKLightNode", super::lights::read_saved),
        ("SKTransformNode", |node, _| {
            with_node_mut(node, |state| state.tilt = Some([0.0; 2]))
        }),
    ];
    for (_, read) in kinds.iter().filter(|(class, _)| class_is(this, class)) {
        read(this, &saved);
    }
    read_any(this, &saved);
    // Loads the other file, and tells the game, once the node is all it was saved as.
    if class_is(this, "SKReferenceNode") {
        super::saved_files::read_reference(this, &saved);
    }
    if class_is(this, "SKScene") {
        runtime::send(this, "sceneDidLoad", &[]);
    }
    this
}

fn read_any(node: Id, saved: &Saved) {
    if !saved.has("_position") && !saved.has("_xScale") {
        return;
    }
    let data = kept(saved, "_userData");
    with_node_mut(node, |state| {
        state.position = saved.point("_position").unwrap_or_default();
        state.z_position = saved.real("_zPosition", 0.0);
        state.z_rotation = saved.real("_zRotation", 0.0);
        state.tilt = state
            .tilt
            .map(|_| [saved.real("_xRotation", 0.0), saved.real("_yRotation", 0.0)]);
        state.x_scale = saved.real("_xScale", 1.0);
        state.y_scale = saved.real("_yScale", 1.0);
        state.alpha = saved.real("_opacity", 1.0);
        state.hidden = saved.flag("_hidden", false);
        state.name = saved.text("_name");
        state.name_object = 0;
        state.user_data = data;
    });
    let body = saved.object("_PKPhysicsBody");
    if body != 0 {
        node_set_physics_body(node, 0, body);
    }
    for (key, name) in [
        ("_reachConstraints", "reachConstraints"),
        ("_attributeValues", "attributeValues"),
    ] {
        property_set_object(node, name, saved.object(key));
    }
    let constraints = saved.objects("_constraints");
    if !constraints.is_empty() {
        node_set_constraints(node, 0, counted::autorelease(collections::array_from(&constraints)));
    }
    for child in saved.objects("_children") {
        if class_is(child, "SKNode") {
            node_add_child(node, 0, child);
        }
    }
    run_saved_actions(node, saved);
}

/// Starts what the editor put on the node; one with a key is saved in both lists.
fn run_saved_actions(node: Id, saved: &Saved) {
    let mut keyed = Vec::new();
    for (key, action) in saved.pairs("_keyedActions") {
        let action = action.make();
        if action_spec(action).is_some() {
            attach_action(node, action, Some(key), None);
            keyed.push(action);
        }
    }
    for action in saved.objects("_actions") {
        if action_spec(action).is_some() && !keyed.contains(&action) {
            attach_action(node, action, None, None);
        }
    }
}

// ----- Each kind -----

fn read_sprite(node: Id, saved: &Saved) {
    let [texture, normal_texture, shader] = ["_texture", "_normalTexture", "_shader"].map(|key| kept(saved, key));
    let values = kept(saved, "_attributeValues");
    let mask = |key| saved.whole(key, 0) as u32;
    change(&SPRITES, node, |state| {
        state.texture = texture;
        state.normal_texture = normal_texture;
        state.shader = shader;
        state.attribute_values = values;
        state.size = saved
            .rect("_bounds")
            .map_or_else(|| texture_size(texture), |bounds| bounds.size);
        state.anchor_point = saved.point("_anchorPoint").unwrap_or(state.anchor_point);
        state.color = saved.color("_baseColor").unwrap_or(state.color);
        state.color_object = 0;
        state.color_blend_factor = saved.real("_colorMix", 0.0);
        state.blend_mode = saved.whole("_blendMode", 0) as isize;
        state.center_rect = saved.rect("_centerRect").unwrap_or(state.center_rect);
        state.lighting_bit_mask = mask("_lightingBitMask");
        state.shadow_cast_bit_mask = mask("_shadowCastBitMask");
        state.shadowed_bit_mask = mask("_shadowedBitMask");
    });
}

fn read_label(node: Id, saved: &Saved) {
    let attributed = kept(saved, "_attributedText");
    let written = (attributed != 0).then(|| string::get(runtime::send(attributed, "string", &[])));
    let whole = |key, usual: isize| saved.whole(key, usual as i64) as isize;
    change(&LABELS, node, |state| {
        state.text = written.or_else(|| saved.text("_text"));
        state.attributed_text = attributed;
        state.font_name = saved.text("_fontName").unwrap_or_else(|| state.font_name.clone());
        state.font_size = saved.real("_fontSize", state.font_size);
        state.font_color = saved.color("_fontColor").unwrap_or(state.font_color);
        state.font_color_object = 0;
        state.color = saved.color("_color").unwrap_or(state.color);
        state.color_object = 0;
        state.color_blend_factor = saved.real("_labelColorBlend", 0.0);
        state.blend_mode = whole("_labelBlendMode", 0);
        state.horizontal_alignment = whole("_horizontalAlignmentMode", state.horizontal_alignment);
        state.vertical_alignment = whole("_verticalAlignmentMode", state.vertical_alignment);
        state.number_of_lines = whole("_numberOfLines", 1);
        state.preferred_max_layout_width = saved.real("_preferredMaxLayoutWidth", 0.0);
    });
}

fn read_shape(node: Id, saved: &Saved) {
    let steps = saved.parts("_cgPath");
    let path = if steps.is_empty() { 0 } else { path_of(&steps, 1.0) };
    let [fill_texture, stroke_texture] = ["_fillTexture", "_strokeTexture"].map(|key| kept(saved, key));
    change(&SHAPES, node, |state| {
        state.path = path;
        state.fill_color = saved.color("_fillColor").unwrap_or(state.fill_color);
        state.stroke_color = saved.color("_strokeColor").unwrap_or(state.stroke_color);
        (state.fill_color_object, state.stroke_color_object) = (0, 0);
        state.line_width = saved.real("_lineWidth", state.line_width);
        state.glow_width = saved.real("_smoothWidth", 0.0);
        state.line_cap = saved.whole("_lineCap", 0) as i32;
        state.line_join = saved.whole("_lineJoin", 0) as i32;
        state.miter_limit = saved.real("_miterLimit", state.miter_limit);
        state.fill_texture = fill_texture;
        state.stroke_texture = stroke_texture;
        state.blend_mode = saved.whole("_blendMode", 0) as isize;
    });
}

/// A path from its saved steps, each a dictionary with the kind of step and its points.
fn path_of(steps: &[Saved], scale: f64) -> Id {
    let path = drawing::new_path();
    for step in steps {
        let (mut kind, mut points) = (-1, Vec::new());
        for (key, entry) in step.members() {
            match key.as_str() {
                "type" => kind = entry.whole(),
                "points" => points = entry.points(),
                _ => {}
            }
        }
        let points: Vec<Point> = points
            .iter()
            .map(|point| Point {
                x: point.x * scale,
                y: point.y * scale,
            })
            .collect();
        match (kind, points.as_slice()) {
            (0, [point]) => drawing::path_move(path, *point),
            (1, [point]) => drawing::path_line(path, *point),
            (2, [control, end]) => drawing::path_quad(path, *control, *end),
            (3, [first, second, end]) => drawing::path_curve(path, *first, *second, *end),
            (4, _) => drawing::path_close(path),
            _ => crate::log!("SpriteKit: a saved path has a step of kind {kind} that is not known"),
        }
    }
    path
}

fn read_emitter(node: Id, saved: &Saved) {
    if !saved.has("_birthrate") {
        return;
    }
    let [texture, target] = ["_particleTexture", "_target"].map(|key| kept(saved, key));
    // Those of color, color blend factor, alpha and scale, in the order the emitter keeps them.
    let tracks = [
        ("_particleColorSequence", "particleColorSequence"),
        ("_particleColorBlendFactorSequence", "particleColorBlendFactorSequence"),
        ("_particleAlphaSequence", "particleAlphaSequence"),
        ("_particleScaleSequence", "particleScaleSequence"),
    ]
    .map(|(key, name)| {
        let sequence = saved.object(key);
        property_set_object(node, name, sequence);
        track_of(sequence).map(Arc::new)
    });
    let real = |key, usual| saved.real(key, usual);
    let colors = |key: &str, usual| ["R", "G", "B", "A"].map(|part| saved.real(&format!("{key}{part}"), usual));
    change(&EMITTERS, node, |state| {
        state.particle_texture = texture;
        state.particle_birth_rate = real("_birthrate", 0.0);
        state.particle_emission_limit = saved.whole("_numParticlesToEmit", 0).max(0) as usize;
        state.particle_lifetime = real("_lifetime", 1.0);
        state.particle_lifetime_range = real("_lifetimeVariance", 0.0);
        state.particle_position = saved.point("_startPosition").unwrap_or_default();
        state.particle_position_range = saved.point("_startPositionVariance").map(vector).unwrap_or_default();
        state.particle_speed = real("_startSpeed", 0.0);
        state.particle_speed_range = real("_startSpeedVariance", 0.0);
        state.emission_angle = real("_emissionAngle", 0.0);
        state.emission_angle_range = real("_emissionAngleVariance", 0.0);
        let pull = saved.point("_acceleration").unwrap_or_default();
        (state.x_acceleration, state.y_acceleration) = (pull.x, pull.y);
        // No size of its own: particles are as large as their picture.
        let sizes = [saved.size("_startSize").unwrap_or_default(), texture_size(texture)];
        let given = sizes.into_iter().find(|size| size.width > 0.0 && size.height > 0.0);
        state.particle_size = given.unwrap_or(state.particle_size);
        state.particle_scale = real("_startScale", 1.0);
        state.particle_scale_range = real("_startScaleVariance", 0.0);
        state.particle_scale_speed = real("_scaleSpeed", 0.0);
        state.particle_alpha = real("_startOpacity", 1.0);
        state.particle_alpha_range = real("_startOpacityVariance", 0.0);
        state.particle_alpha_speed = real("_opacitySpeed", 0.0);
        state.particle_rotation = real("_startRotation", 0.0);
        state.particle_rotation_range = real("_startRotationVariance", 0.0);
        state.particle_rotation_speed = real("_rotationSpeed", 0.0);
        state.particle_color = saved.color("_startColor").unwrap_or(state.particle_color);
        state.particle_color_object = 0;
        state.particle_color_blend_factor = real("_startColorMix", 0.0);
        state.particle_blend_mode = saved.whole("_particleBlendMode", 0) as isize;
        state.target_node = target;
        state.color_range = colors("_startColorVariance", 0.0);
        state.color_speed = colors("_colorSpeed", 0.0);
        state.color_blend_range = real("_startColorBlendVariance", 0.0);
        state.color_blend_speed = real("_colorBlendSpeed", 0.0);
        state.tracks = tracks;
    });
    for (key, name) in [
        ("_startZPosition", "particleZPosition"),
        ("_startZPositionVariance", "particleZPositionRange"),
        ("_zPositionSpeed", "particleZPositionSpeed"),
    ] {
        property_set(node, name, real(key, 0.0).to_bits());
    }
    property_set(node, "fieldBitMask", saved.whole("_fieldBitMask", 0) as u32 as u64);
    property_set_object(node, "particleAction", saved.object("_particleAction"));
    property_set_object(node, "shader", saved.object("_shader"));
}

fn read_scene(scene: Id, saved: &Saved) {
    let bounds = saved.rect("Scene_bounds").or_else(|| saved.rect("_bounds"));
    ensure_scene_state(scene, bounds.map_or_else(Size::default, |bounds| bounds.size));
    let camera = saved.object("_camera");
    let mut world = 0;
    change(&SCENES, scene, |state| {
        state.anchor_point = saved.point("_anchorPoint").unwrap_or_default();
        state.background_color = saved.color("_backgroundColor").unwrap_or(state.background_color);
        state.background_color_object = 0;
        state.scale_mode = saved.whole("_scaleMode", 0) as isize;
        state.camera = camera;
        world = state.physics_world;
    });
    property_set(
        scene,
        "enableEffects",
        u64::from(saved.flag("_shouldEnableEffects", false)),
    );
    let Some(settings) = saved.part("_physicsWorld") else {
        return;
    };
    let mut worlds = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = worlds.as_mut().and_then(|worlds| worlds.get_mut(&world)) {
        state.gravity = settings.point("gravity").map_or(state.gravity, vector);
        state.speed = settings.real("speedMultiplier", state.speed);
    }
}

// ----- Bodies -----

fn make_saved_body(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let center = saved.point("_p0").unwrap_or_default();
    let shape = saved.whole("_shapeType", 0);
    let body = match shape {
        CIRCLE => make_body(BodyShape::circle(saved.real("_radius", 0.0), center), false),
        BOX => make_body(
            BodyShape::rectangle(saved.size("_size").unwrap_or_default(), center),
            false,
        ),
        _ => outlined_body(&saved),
    };
    if body == 0 {
        crate::log!("SpriteKit: a saved body has a shape of kind {shape} that is not known");
        return 0;
    }
    let real = |key, usual| saved.real(key, usual);
    let mask = |key, usual: i64| saved.whole(key, usual) as u32;
    let speed = saved.point("linearVelocity").unwrap_or_default();
    with_body_mut(body, |state| {
        state.dynamic = saved.flag("dynamic", true);
        state.affected_by_gravity = saved.flag("affectedByGravity", true);
        state.allows_rotation = saved.flag("allowRotation", true);
        state.pinned = saved.flag("pinned", false);
        state.friction = real("friction", 0.2);
        state.restitution = real("restitution", 0.2);
        state.linear_damping = real("linearDamping", 0.1);
        state.angular_damping = real("angularDamping", 0.1);
        state.charge = real("charge", 0.0);
        state.density = real("density", 1.0);
        state.mass = state.area * state.density;
        state.velocity = vector(speed);
        state.angular_velocity = real("angularVelocity", 0.0);
        state.category_bit_mask = mask("categoryBitMask", -1);
        state.collision_bit_mask = mask("collisionBitMask", -1);
        state.contact_test_bit_mask = mask("intersectionTestBitMask", 0);
        state.field_bit_mask = mask("fieldBitMask", -1);
        // Apple's own spelling.
        state.precise_collision = saved.flag("needsContinuousCollsionDetection", false);
    });
    body
}

/// Polygons one body may be made of; only a damaged file has more.
const MOST_PARTS: i64 = 10_000;

/// A body of one or more polygons, saved one after the other: the word "polygon", then its path in metres.
fn outlined_body(saved: &Saved) -> Id {
    let bodies: Vec<Id> = (0..saved.whole("_compoundBodyCount", 1).min(MOST_PARTS))
        .map(|place| saved.parts(&format!("${}", place * 2 + 1)))
        .filter(|steps| !steps.is_empty())
        .map(|steps| {
            let path = path_of(&steps, PIXELS_PER_METER);
            let body = polygon_body(0, 0, path);
            counted::release(path);
            body
        })
        .collect();
    match bodies.len() {
        0 => 0,
        1 => bodies[0],
        _ => body_with_bodies(0, 0, counted::autorelease(collections::array_from(&bodies))),
    }
}

// ----- Textures -----

fn make_texture(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let whole = if let Some(bytes) = saved.bytes("_imageData") {
        let bytes = counted::autorelease(data::make(&bytes));
        let image = runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[bytes]);
        super::texture::build_from_ui_image(image)
    } else if let (Some(atlas), Some(name)) = (saved.text("_originalAtlasName"), saved.text("_subTextureName")) {
        texture_of_atlas(&atlas, &name)
    } else {
        let name = saved.text("_imgName").unwrap_or_default();
        texture_with_image_named(0, 0, counted::autorelease(string::make(&name)))
    };
    let part = saved.rect("_textRect");
    let is_whole = part.is_none_or(|part| part.size.width >= 1.0 && part.size.height >= 1.0);
    let texture = match part {
        Some(part) if !is_whole && part.size.width > 0.0 && part.size.height > 0.0 => sub_texture_from(part, whole),
        _ => whole,
    };
    let size = saved.size("_size").or_else(|| saved.size("_pixelSize"));
    change(&TEXTURES, texture, |state: &mut TextureState| {
        state.filtering_mode = saved.whole("_filteringMode", 1) as isize;
        if state.size == Size::default() {
            state.size = size.unwrap_or_default();
        }
    });
    texture
}
