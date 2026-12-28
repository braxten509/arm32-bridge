//! Rarer and newer calls of SpriteKit's nodes, textures, bodies and actions.
//!
//! Used by `sprite_kit::register` after every class is there. Uses `super::{action, more_actions, node, node_query,
//! physics, physics_joints, texture}`, `shared::{described, object, counted}` and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, attribute values, smooth shapes, noise and normal textures, bodies
//! and atlases, and actions on a number of a field or a body.

use std::f64::consts::TAU;

use super::action::{make_action, ActionKind, ActionSpec};
use super::more_actions::MoreKind;
use super::shapes_and_labels::make_shape_with_path;
use super::texture::{make_texture_from_bitmap, texture_state};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{self, Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Nothing, Part};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Longest side of a noise texture.
const MOST_PIXELS: usize = 2048;
/// How wide the net of noise is in pixels at smoothness 0, how fast it grows, and how strong the noise is.
const NARROWEST_NET: f64 = 2.8;
const NET_GROWTH: f64 = 4.05;
const NOISE_STRENGTH: f64 = 1.1;

const ADDED: &[Described] = &[
    Described {
        name: "SKNode",
        properties: &[
            ("reachConstraints", Strong),
            ("focusBehavior", Whole(0)),
            ("attributeValues", Copied),
            ("motionEffects", Copied),
        ],
        ..BARE
    },
    Described {
        name: "SKSpriteNode",
        properties: &[("warpGeometry", Copied), ("subdivisionLevels", Whole(0))],
        ..BARE
    },
    Described {
        name: "SKShapeNode",
        properties: &[("fillShader", Strong), ("strokeShader", Strong)],
        ..BARE
    },
    Described {
        name: "SKScene",
        of_object: &[("audioEngine", Part("AVAudioEngine")), ("sceneDidLoad", Nothing)],
        ..BARE
    },
    Described {
        name: "SKView",
        properties: &[("disableDepthStencilBuffer", Flag(false))],
        ..BARE
    },
    Described {
        name: "SKReferenceNode",
        of_object: &[("didLoadReferenceNode:", Nothing)],
        ..BARE
    },
];

pub(super) fn register() {
    extend(ADDED);
    let node = runtime::class_named("SKNode");
    methods(
        node,
        &[
            ("valueForAttributeNamed:", attribute_named as usize),
            ("setValue:forAttributeNamed:", set_attribute as usize),
        ],
    );
    class_methods(
        node,
        &[
            ("obstaclesFromNodePhysicsBodies:", obstacles_from_bodies as usize),
            (
                "obstaclesFromSpriteTextures:accuracy:",
                obstacles_from_textures as usize,
            ),
        ],
    );
    class_methods(
        runtime::class_named("SKSpriteNode"),
        &[("spriteNodeWithImageNamed:normalMapped:", sprite_with_normals as usize)],
    );
    let shape = runtime::class_named("SKShapeNode");
    class_methods(shape, &[("shapeNodeWithSplinePoints:count:", smooth_shape as usize)]);
    methods(shape, &[("lineLength", line_length as usize)]);
    let texture = runtime::class_named("SKTexture");
    class_methods(
        texture,
        &[
            ("textureNoiseWithSmoothness:size:grayscale:", noise as usize),
            ("textureVectorNoiseWithSmoothness:size:", vector_noise as usize),
        ],
    );
    methods(
        texture,
        &[
            ("textureByGeneratingNormalMap", normal_map as usize),
            (
                "textureByGeneratingNormalMapWithSmoothness:contrast:",
                normal_map_with as usize,
            ),
            ("textureByApplyingCIFilter:", through_filter as usize),
        ],
    );
    methods(runtime::class_named("SKPhysicsBody"), &[("joints", joints as usize)]);
    class_methods(
        runtime::class_named("SKTextureAtlas"),
        &[(
            "preloadTextureAtlasesNamed:withCompletionHandler:",
            preload_atlases as usize,
        )],
    );
    class_methods(
        runtime::class_named("SKAction"),
        &[
            ("setNormalTexture:", wait_for_one as usize),
            ("setNormalTexture:resize:", wait_for_one as usize),
            ("animateWithNormalTextures:timePerFrame:", animate_normals as usize),
            (
                "animateWithNormalTextures:timePerFrame:resize:restore:",
                animate_normals as usize,
            ),
            ("warpTo:duration:", warp_to as usize),
            ("reachTo:rootNode:duration:", reach_to as usize),
            ("reachToNode:rootNode:duration:", reach_node as usize),
            ("strengthTo:duration:", strength_to as usize),
            ("strengthBy:duration:", strength_by as usize),
            ("falloffTo:duration:", falloff_to as usize),
            ("falloffBy:duration:", falloff_by as usize),
            ("changeChargeTo:duration:", charge_to as usize),
            ("changeChargeBy:duration:", charge_by as usize),
        ],
    );
}

// ----- Nodes -----

fn attributes(node: Id) -> Id {
    runtime::send(node, "attributeValues", &[])
}

extern "C" fn attribute_named(this: Id, _: Sel, name: Id) -> Id {
    match attributes(this) {
        0 => 0,
        values => collections::dictionary_get(values, name),
    }
}

extern "C" fn set_attribute(this: Id, _: Sel, value: Id, name: Id) {
    let name_text = string::get(name);
    let mut pairs = collections::dictionary_pairs(attributes(this));
    pairs.retain(|(key, _)| string::get(*key) != name_text);
    if value != 0 && name != 0 {
        pairs.push((name, value));
    }
    let values = counted::autorelease(collections::dictionary_from(&pairs));
    runtime::send(this, "setAttributeValues:", &[values]);
}

/// The boxes around the nodes that have a body.
extern "C" fn obstacles_from_bodies(class: Class, _: Sel, nodes: Id) -> Id {
    let mut nodes = collections::array_items(nodes);
    nodes.retain(|node| runtime::send(*node, "physicsBody", &[]) != 0);
    boxes(class, &nodes)
}

extern "C" fn obstacles_from_textures(class: Class, _: Sel, nodes: Id, _accuracy: f32) -> Id {
    boxes(class, &collections::array_items(nodes))
}

fn boxes(class: Class, nodes: &[Id]) -> Id {
    let list = counted::autorelease(collections::array_from(nodes));
    runtime::send(class, "obstaclesFromNodeBounds:", &[list])
}

/// Normal maps change nothing here, as no lights are drawn.
extern "C" fn sprite_with_normals(class: Class, _: Sel, name: Id, _normals: u8) -> Id {
    runtime::send(class, "spriteNodeWithImageNamed:", &[name])
}

/// A smooth line through the points (Catmull-Rom).
extern "C" fn smooth_shape(class: Class, _: Sel, points: *const Point, count: usize) -> Id {
    let path = drawing::new_path();
    if !points.is_null() && count > 0 && count <= MOST_PIXELS {
        let points = unsafe { std::slice::from_raw_parts(points, count) };
        let at = |place: isize| points[place.clamp(0, count as isize - 1) as usize];
        drawing::path_move(path, points[0]);
        for place in 0..count as isize - 1 {
            let (before, from, to, after) = (at(place - 1), at(place), at(place + 1), at(place + 2));
            let near = |one: Point, by: Point, less: Point| Point {
                x: one.x + (by.x - less.x) / 6.0,
                y: one.y + (by.y - less.y) / 6.0,
            };
            drawing::path_curve(path, near(from, to, before), near(to, from, after), to);
        }
    }
    make_shape_with_path(class, path)
}

extern "C" fn line_length(this: Id, _: Sel) -> f64 {
    let path = runtime::send(this, "path", &[]);
    if path == 0 {
        return 0.0;
    }
    let length = |line: Vec<Point>| -> f64 {
        line.windows(2)
            .map(|pair| (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y))
            .sum()
    };
    drawing::path_lines(path).into_iter().map(length).sum()
}

// ----- Textures -----

/// Smooth noise around 0.5, `channels` numbers a pixel. Every corner of a net leans some way, and what is between
/// them follows; the smoother the noise, the wider the net. Its width and strength are those measured on Apple's.
fn noise_field((width, height): (usize, usize), smoothness: f64, channels: usize) -> Vec<f64> {
    let spot = NARROWEST_NET * (NET_GROWTH * smoothness.clamp(0.0, 1.0)).exp();
    let corner = |x: usize, y: usize, channel: usize| {
        let mut mixed = (x as u64) << 42 ^ (y as u64) << 21 ^ channel as u64 ^ 0x9E37_79B9_7F4A_7C15;
        for _ in 0..2 {
            mixed ^= mixed >> 30;
            mixed = mixed.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            mixed ^= mixed >> 27;
        }
        let (up, across) = ((mixed >> 11) as f64 / (1u64 << 53) as f64 * TAU).sin_cos();
        (across, up)
    };
    let mut field = Vec::with_capacity(width * height * channels);
    for y in 0..height {
        for x in 0..width {
            let (across, down) = (x as f64 / spot, y as f64 / spot);
            let (column, row) = (across as usize, down as usize);
            let soft = |part: f64| part * part * part * (part * (part * 6.0 - 15.0) + 10.0);
            let (away_x, away_y) = (across.fract(), down.fract());
            let (right, low) = (soft(away_x), soft(away_y));
            for channel in 0..channels {
                let lean = |more_x: usize, more_y: usize| {
                    let (lean_x, lean_y) = corner(column + more_x, row + more_y, channel);
                    lean_x * (away_x - more_x as f64) + lean_y * (away_y - more_y as f64)
                };
                let line = |more_y: usize| lean(0, more_y) * (1.0 - right) + lean(1, more_y) * right;
                let height = line(0) * (1.0 - low) + line(1) * low;
                field.push((0.5 + height * NOISE_STRENGTH).clamp(0.0, 1.0));
            }
        }
    }
    field
}

fn texture_of((width, height): (usize, usize), data: Vec<u8>) -> Id {
    let bitmap = Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    };
    counted::autorelease(make_texture_from_bitmap(bitmap, 1.0))
}

fn whole_size(size: Size) -> (usize, usize) {
    let side = |length: f64| (length.max(1.0) as usize).min(MOST_PIXELS);
    (side(size.width), side(size.height))
}

/// The same noise in every channel when gray, else its own in each; the alpha is noise as well.
extern "C" fn noise(_: Class, _: Sel, smoothness: f64, size: Size, gray: u8) -> Id {
    let size = whole_size(size);
    let channels = if gray != 0 { 1 } else { 4 };
    let byte = |value: f64| (value * 255.0).round() as u8;
    let data = noise_field(size, smoothness, channels)
        .chunks_exact(channels)
        .flat_map(|pixel| [0, 1, 2, 3].map(|channel| byte(pixel[channel % channels])))
        .collect();
    texture_of(size, data)
}

/// Three channels of noise.
extern "C" fn vector_noise(_: Class, _: Sel, smoothness: f64, size: Size) -> Id {
    let size = whole_size(size);
    let data = noise_field(size, smoothness, 3)
        .chunks_exact(3)
        .flat_map(|pixel| {
            let [red, green, blue] = [0, 1, 2].map(|channel| (pixel[channel] * 255.0).round() as u8);
            [red, green, blue, 255]
        })
        .collect();
    texture_of(size, data)
}

/// A direction of length 1, turned from -1..1 to 0..1.
fn direction_bytes([x, y, z]: [f64; 3]) -> [u8; 4] {
    let length = (x * x + y * y + z * z).sqrt().max(1e-9);
    let byte = |value: f64| ((value / length * 0.5 + 0.5) * 255.0).round() as u8;
    [byte(x), byte(y), byte(z), 255]
}

extern "C" fn normal_map(this: Id, selector: Sel) -> Id {
    normal_map_with(this, selector, 0.0, 1.0)
}

/// Which way each spot of a texture faces when bright means high.
extern "C" fn normal_map_with(this: Id, _: Sel, _smoothness: f64, contrast: f64) -> Id {
    let bitmap = texture_state(this).and_then(|state| state.bitmap);
    let Some((bitmap, layout)) = bitmap.as_ref().and_then(|bitmap| Some((bitmap, bitmap.layout()?))) else {
        return this;
    };
    let (width, height) = (bitmap.width, bitmap.height);
    if width == 0 || height == 0 {
        return this;
    }
    let high = |x: usize, y: usize| {
        let offset = y * bitmap.bytes_per_row + x * layout.bytes;
        bitmap.data.get(offset..offset + layout.bytes).map_or(0.0, |pixel| {
            let [red, green, blue, alpha] = layout.read_straight(pixel);
            f64::from((red + green + blue) / 3.0 * alpha)
        })
    };
    let mut data = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let across = high(x.saturating_sub(1), y) - high((x + 1).min(width - 1), y);
            let up = high(x, (y + 1).min(height - 1)) - high(x, y.saturating_sub(1));
            data.extend(direction_bytes([across * contrast * 2.0, up * contrast * 2.0, 1.0]));
        }
    }
    texture_of((width, height), data)
}

extern "C" fn through_filter(this: Id, _: Sel, filter: Id) -> Id {
    let picture = runtime::send(this, "CGImage", &[]);
    if filter == 0 || picture == 0 {
        return this;
    }
    let image = runtime::send(runtime::class_named("CIImage"), "imageWithCGImage:", &[picture]);
    let key = counted::autorelease(string::make("inputImage"));
    runtime::send(filter, "setValue:forKey:", &[image, key]);
    let made = runtime::send(filter, "outputImage", &[]);
    let shown = runtime::send(runtime::class_named("UIImage"), "imageWithCIImage:", &[made]);
    let picture = if shown == 0 {
        0
    } else {
        runtime::send(shown, "CGImage", &[])
    };
    if picture == 0 {
        return this;
    }
    runtime::send(runtime::class_named("SKTexture"), "textureWithCGImage:", &[picture])
}

// ----- Bodies and atlases -----

/// The joints a body is part of.
extern "C" fn joints(this: Id, _: Sel) -> Id {
    let list = super::physics_world::joints_of(this);
    counted::autorelease(collections::array_from(&list))
}

/// An atlas is read when it is first asked for, so they are all handed over at once: `(error, atlases)`.
extern "C" fn preload_atlases(class: Class, _: Sel, names: Id, block: usize) {
    let atlases: Vec<Id> = collections::array_items(names)
        .into_iter()
        .map(|name| runtime::send(class, "atlasNamed:", &[name]))
        .filter(|atlas| *atlas != 0)
        .collect();
    let list = collections::array_from(&atlases);
    crate::apple::core_data::run_loop::later::call_block_later_releasing(block, [0, list, 0], vec![list]);
}

// ----- Actions -----

/// An action that only takes time.
fn wait(duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::Wait { duration_range: 0.0 }, duration))
}

extern "C" fn wait_for_one(_: Class, _: Sel, _texture: Id) -> Id {
    wait(0.0)
}

extern "C" fn animate_normals(_: Class, _: Sel, textures: Id, frame_seconds: f64) -> Id {
    wait(collections::array_items(textures).len() as f64 * frame_seconds)
}

extern "C" fn warp_to(_: Class, _: Sel, warp: Id, duration: f64) -> Id {
    super::warp_and_reach::make_warp_to(warp, duration)
}

extern "C" fn reach_to(_: Class, _: Sel, place: Point, root: Id, duration: f64) -> Id {
    super::warp_and_reach::make_reach(super::warp_and_reach::ReachTarget::Point(place), root, duration, 0.0)
}

extern "C" fn reach_node(_: Class, _: Sel, node: Id, root: Id, duration: f64) -> Id {
    let target = super::warp_and_reach::ReachTarget::Node(super::bridge::RetainedObject::keep(node));
    super::warp_and_reach::make_reach(target, root, duration, 0.0)
}

/// Which number of a node or its body an action changes.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Dial {
    Strength,
    Falloff,
    Charge,
}

impl Dial {
    /// Who has the number, and its getter and setter.
    fn place(self, node: Id) -> (Id, &'static str, &'static str) {
        match self {
            Dial::Strength => (node, "strength", "setStrength:"),
            Dial::Falloff => (node, "falloff", "setFalloff:"),
            Dial::Charge => (runtime::send(node, "physicsBody", &[]), "charge", "setCharge:"),
        }
    }

    pub(super) fn read(self, node: Id) -> f64 {
        let (owner, getter, _) = self.place(node);
        let selector = runtime::sel(getter);
        match runtime::imp_for(owner, selector) {
            // A body's charge is a `CGFloat`, a field's numbers are `float`s.
            Some(implementation) if owner != 0 && self == Dial::Charge => {
                let read: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
                read(owner, selector)
            }
            Some(implementation) if owner != 0 => {
                let read: extern "C" fn(Id, Sel) -> f32 = unsafe { std::mem::transmute(implementation) };
                f64::from(read(owner, selector))
            }
            _ => 0.0,
        }
    }

    pub(super) fn write(self, node: Id, value: f64) {
        let (owner, _, setter) = self.place(node);
        let selector = runtime::sel(setter);
        match runtime::imp_for(owner, selector) {
            Some(implementation) if owner != 0 && self == Dial::Charge => {
                let write: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(implementation) };
                write(owner, selector, value);
            }
            Some(implementation) if owner != 0 => {
                let write: extern "C" fn(Id, Sel, f32) = unsafe { std::mem::transmute(implementation) };
                write(owner, selector, value as f32);
            }
            _ => {}
        }
    }
}

fn turn(dial: Dial, value: f32, added: bool, duration: f64) -> Id {
    let kind = MoreKind::Turned {
        dial,
        value: f64::from(value),
        added,
    };
    make_action(ActionSpec::new(ActionKind::More(kind), duration))
}

extern "C" fn strength_to(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    turn(Dial::Strength, value, false, duration)
}

extern "C" fn strength_by(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    turn(Dial::Strength, value, true, duration)
}

extern "C" fn falloff_to(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    turn(Dial::Falloff, value, false, duration)
}

extern "C" fn falloff_by(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    turn(Dial::Falloff, value, true, duration)
}

extern "C" fn charge_to(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    turn(Dial::Charge, value, false, duration)
}

extern "C" fn charge_by(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    turn(Dial::Charge, value, true, duration)
}
