//! Has the graphics chip draw a 3D scene.
//!
//! Used by `super::{scene_passes, scene_view}`. Uses `super::{camera_light, geometry_buffers, material,
//! math, node, renderer, shading, shadows, surface_pictures,
//! texture}` and `crate::apple::graphics::metal`.
//!
//! Main parts, in order: `is_allowed` and `draw_scene`, the numbers of a frame and of a look for the shaders,
//! materials, and the meshes kept on the chip.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use super::camera_light::{
    ResolvedLight, LIGHT_SURROUNDINGS, LIGHT_TYPE_AMBIENT, LIGHT_TYPE_DIRECTIONAL, LIGHT_TYPE_OMNI, LIGHT_TYPE_SPOT,
};
use super::geometry_buffers::DecodedMesh;
use super::material::{
    resolve_property_contents, ResolvedMaterial, BLEND_ADD, BLEND_MULTIPLY, BLEND_REPLACE, BLEND_SCREEN,
    BLEND_SUBTRACT, CULL_BACK, CULL_FRONT, LIGHTING_MODEL_CONSTANT, LIGHTING_MODEL_LAMBERT,
    LIGHTING_MODEL_PHYSICALLY_BASED,
};
use super::math::{
    matrix4_multiply, matrix4_transform_point, matrix4_transform_vector4, ScnBoundingBox, ScnMatrix4, ScnVector3,
    MATRIX4_IDENTITY,
};
use super::node::{box_corners, expand_bounds};
use super::renderer::{scene_items, DrawItem, RenderOptions, SceneItems};
use super::shading::FogSettings;
use super::shadows::{outlook_of, Outlook, Seen, Shadow};
use super::surface_pictures::{Part, SurfacePicture, PARTS};
use super::texture::{SampledTexture, WRAP_MIRROR, WRAP_REPEAT};
use crate::apple::graphics::metal::{
    self, Caster, ChipPicture, Covering, LampView, Layers, MeshBuffers, Shape, SolidDraw, SolidFrame, SolidMixing,
    Targets, Unseen, CORNER_NUMBERS, MOST_LAMPS, MOST_LIGHTS,
};

/// Frames after which the meshes nobody has any more are looked for.
const OLD_MESHES_CHECK: usize = 120;
/// A surface no stronger than this is not drawn at all.
const UNSEEN: f32 = 0.001;
const LIGHT_NUMBERS: usize = 16;
/// How many numbers the shaders have for each picture of a surface's parts.
const LAYER_NUMBERS: usize = 12;
const MIRROR_NUMBERS: usize = 4;
/// Things weaker than this cast no shadow.
const CASTS_FROM: f32 = 0.5;
/// How far apart, as a share of a shadow's radius, the shaders look at its edge.
const BLUR_STEPS: f32 = 3.0;
/// How much deeper than a caster something must lie at least, to be in its shadow and not cast it.
const LEAST_BIAS: f32 = 0.0002;
/// `MTLSamplerAddressModeClampToEdge`, `Repeat` and `MirrorRepeat`.
const BEYOND_CLAMP: usize = 0;
const BEYOND_REPEAT: usize = 2;
const BEYOND_MIRROR: usize = 3;
/// How a look is colored; see the shaders.
const WAY_LIT: f32 = 0.0;
const WAY_OWN_COLOR: f32 = 1.0;
const WAY_PLAIN: f32 = 2.0;

/// `IOS_SCENES_PAINTED=1` leaves all drawing to the processor, to compare the two.
pub(super) fn is_allowed() -> bool {
    static ALLOWED: OnceLock<bool> = OnceLock::new();
    *ALLOWED.get_or_init(|| std::env::var_os("IOS_SCENES_PAINTED").is_none())
}

/// Draws the scene into `target`; `false` when the chip cannot.
pub(super) fn draw_scene(options: &RenderOptions, samples: usize, target: &ChipPicture, targets: &mut Targets) -> bool {
    let (background, picture) = resolve_property_contents(options.background_property, options.fallback_clear_color);
    let mut draws = Vec::new();
    let items = if options.root_node == 0 {
        SceneItems::default()
    } else {
        scene_items(options, target.width(), target.height())
    };
    match (&items.sky, picture) {
        (Some((sky, to_target)), _) => add_item(sky, *to_target, &mut draws),
        (None, Some(picture)) => draws.extend(backdrop(&picture)),
        (None, None) => {}
    }
    for item in &items.draws {
        add_item(item, items.view_projection, &mut draws);
    }
    let lamps = lamps_of(&items);
    forget_old_meshes();
    let [red, green, blue, alpha] = background.map(|channel| f64::from(channel.clamp(0.0, 1.0)));
    let frame = SolidFrame {
        background: [red * alpha, green * alpha, blue * alpha, alpha],
        samples,
        settings: frame_numbers(&items, &options.fog),
        draws,
        lamps,
    };
    metal::draw_solid(&frame, target, targets)
}

// ----- Numbers for the shaders, in the order of their `Frame` and `Look` -----

fn frame_numbers(items: &SceneItems, fog: &FogSettings) -> Vec<f32> {
    let count = items.lights.len().min(MOST_LIGHTS);
    let eye = items.eye;
    let mut numbers = vec![eye.x, eye.y, eye.z, count as f32];
    numbers.extend([fog.start_distance, fog.end_distance, fog.density_exponent, 0.0]);
    numbers.extend([fog.color[0], fog.color[1], fog.color[2], 1.0]);
    let mut lamps = 0;
    for light in &items.lights[..count] {
        if light.shadow.is_some() {
            lamps += 1;
        }
        let lamp = if light.shadow.is_some() && lamps <= MOST_LAMPS {
            lamps
        } else {
            0
        };
        numbers.extend(light_numbers(light, lamp as f32));
    }
    numbers.resize(numbers.len() + (MOST_LIGHTS - count) * LIGHT_NUMBERS, 0.0);
    numbers
}

/// `lamp` counts those that cast shadows from 1 on; 0 for the others.
fn light_numbers(light: &ResolvedLight, lamp: f32) -> [f32; LIGHT_NUMBERS] {
    let kind = match light.kind.as_str() {
        LIGHT_TYPE_AMBIENT => 0.0,
        LIGHT_TYPE_DIRECTIONAL => 1.0,
        LIGHT_TYPE_OMNI => 2.0,
        LIGHT_TYPE_SPOT => 3.0,
        LIGHT_SURROUNDINGS => 5.0,
        _ => 4.0,
    };
    let [red, green, blue] = light.color.map(|channel| channel * light.intensity);
    let (place, direction) = (light.position, light.direction);
    [
        red,
        green,
        blue,
        kind,
        place.x,
        place.y,
        place.z,
        light.attenuation_falloff,
        direction.x,
        direction.y,
        direction.z,
        light.spot_inner_cosine,
        light.attenuation_start,
        light.attenuation_end,
        light.spot_outer_cosine,
        lamp,
    ]
}

/// Where a mesh stands: onto the target, into the world, and how its directions turn.
struct Standing {
    to_target: ScnMatrix4,
    to_world: ScnMatrix4,
    turn: ScnMatrix4,
}

fn look_numbers(standing: &Standing, material: &ResolvedMaterial, way: f32, strength: f32) -> Vec<f32> {
    let spots = material
        .diffuse_texture
        .as_ref()
        .map_or(MATRIX4_IDENTITY, |texture| texture.transform);
    let mut numbers = Vec::with_capacity(4 * 16 + 7 * 4);
    for matrix in [&standing.to_target, &standing.to_world, &standing.turn, &spots] {
        numbers.extend(matrix.values);
    }
    let is_metallic = material.lighting_model == LIGHTING_MODEL_PHYSICALLY_BASED;
    let surface = &material.surface;
    let exponent = if is_metallic {
        ((1.0 - surface.roughness).clamp(0.05, 1.0).powi(2) * 128.0).max(4.0)
    } else {
        (material.shininess * 32.0).max(2.0)
    };
    let shines = material.lighting_model != LIGHTING_MODEL_LAMBERT;
    numbers.extend(material.diffuse_color);
    let yes_or_no = |answer: bool| f32::from(u8::from(answer));
    let is_on_second = material
        .diffuse_texture
        .as_ref()
        .is_some_and(|texture| texture.on_second);
    let colors = [
        (material.ambient_color, surface.occlusion),
        (surface.specular, surface.roughness),
        (surface.emission, yes_or_no(is_on_second)),
        (surface.multiply, 0.0),
    ];
    for ([red, green, blue], number) in colors {
        numbers.extend([red, green, blue, number]);
    }
    numbers.extend([exponent, yes_or_no(shines), yes_or_no(is_metallic), surface.metalness]);
    let unmultiplied = way != WAY_PLAIN && material.blend_mode == BLEND_MULTIPLY;
    numbers.extend([
        way,
        strength,
        yes_or_no(unmultiplied),
        yes_or_no(surface.glow_is_tinted),
    ]);
    numbers
}

/// The pictures of a surface's parts for the chip, `None` when it has none.
fn layers_of(material: &ResolvedMaterial) -> Option<Layers> {
    let pictures = &material.surface.pictures;
    let mirror = material.surface.mirror.as_ref();
    if pictures.is_empty() && mirror.is_none() {
        return None;
    }
    let mut layers = Layers {
        numbers: vec![0.0; PARTS * LAYER_NUMBERS + MIRROR_NUMBERS],
        coverings: vec![None; PARTS + 1],
    };
    for picture in pictures {
        let Some(covering) = numbers_covering(&picture.texture) else {
            continue;
        };
        let place = picture.part as usize;
        let turn = picture.texture.transform.values;
        let shares = match picture.part {
            Part::Bumps => [picture.height, 0.0, 0.0, 0.0],
            _ => picture.shares,
        };
        let set = if picture.texture.on_second { 2.0 } else { 1.0 };
        let across = [turn[0], turn[4], turn[12], set];
        let down = [turn[1], turn[5], turn[13], f32::from(u8::from(picture.reversed))];
        let numbers = [across, down, shares].concat();
        layers.numbers[place * LAYER_NUMBERS..][..LAYER_NUMBERS].copy_from_slice(&numbers);
        layers.coverings[place] = Some(covering);
    }
    if let Some((mirror, covering)) = mirror.and_then(|mirror| Some((mirror, covering_of(&mirror.texture)?))) {
        let numbers = [1.0, mirror.strength, mirror.rim, mirror.halvings()];
        layers.numbers[PARTS * LAYER_NUMBERS..].copy_from_slice(&numbers);
        layers.coverings[PARTS] = Some(covering);
    }
    Some(layers)
}

// ----- What is drawn -----

/// The scene's background picture, over the whole target and behind everything.
fn backdrop(picture: &SampledTexture) -> Option<SolidDraw> {
    static SQUARE: OnceLock<Option<Arc<MeshBuffers>>> = OnceLock::new();
    let square = SQUARE.get_or_init(|| {
        let corners: Vec<f32> = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
            .into_iter()
            .flat_map(|(x, y): (f32, f32)| {
                [
                    x,
                    y,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    (x + 1.0) / 2.0,
                    (1.0 - y) / 2.0,
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    1.0,
                    1.0,
                ]
            })
            .collect();
        MeshBuffers::new(&corners, &[0, 1, 2, 2, 1, 3]).map(Arc::new)
    });
    let standing = Standing {
        to_target: MATRIX4_IDENTITY,
        to_world: MATRIX4_IDENTITY,
        turn: MATRIX4_IDENTITY,
    };
    let material = ResolvedMaterial {
        diffuse_texture: Some(picture.clone()),
        ..ResolvedMaterial::default()
    };
    Some(SolidDraw {
        mesh: square.clone()?,
        shape: Shape::Triangles,
        part: 0..6,
        look: look_numbers(&standing, &material, WAY_PLAIN, 1.0),
        covering: Some(covering_of(picture)?),
        layers: None,
        takes_shadows: false,
        mixing: SolidMixing::Replace,
        reads_depth: false,
        writes_depth: false,
        unseen: Unseen::Nothing,
        mirrored: false,
        has_holes: false,
    })
}

fn add_item(item: &DrawItem, view_projection: ScnMatrix4, draws: &mut Vec<SolidDraw>) {
    let resolved = &item.materials;
    let wired = resolved.iter().any(|material| material.wireframe);
    let Some(kept) = chip_mesh(&item.mesh, wired) else {
        return;
    };
    let standing = Standing {
        to_target: matrix4_multiply(item.world_matrix, view_projection),
        to_world: item.world_matrix,
        turn: item.normal_matrix,
    };
    if is_out_of_sight(kept.bounds, standing.to_target) {
        return;
    }
    for (element, material) in kept.elements.iter().zip(resolved.iter().cycle()) {
        let mut add = |shape: Shape, part: &Range<usize>| {
            if part.is_empty() {
                return;
            }
            let is_surface = shape == Shape::Triangles;
            let way = match is_surface {
                true if item.is_sky => WAY_PLAIN,
                true if material.lighting_model == LIGHTING_MODEL_CONSTANT => WAY_OWN_COLOR,
                true => WAY_LIT,
                false => WAY_PLAIN,
            };
            let strength = if is_surface {
                item.opacity * material.transparency
            } else {
                item.opacity
            };
            let covering = material
                .diffuse_texture
                .as_ref()
                .filter(|_| is_surface)
                .and_then(covering_of);
            draws.push(SolidDraw {
                mesh: kept.buffers.clone(),
                shape,
                part: part.clone(),
                look: look_numbers(&standing, material, way, strength),
                // As on the processor, what can't be seen at all hides nothing behind it.
                has_holes: strength * material.diffuse_color[3] <= UNSEEN
                    || covering.as_ref().is_some_and(|covering| !covering.picture.is_solid())
                    || material.surface.pictures.iter().any(SurfacePicture::shows_through),
                covering,
                layers: if is_surface { layers_of(material) } else { None },
                takes_shadows: way == WAY_LIT,
                mixing: if is_surface {
                    mixing_of(material.blend_mode)
                } else {
                    SolidMixing::Over
                },
                reads_depth: !is_surface || material.reads_depth,
                writes_depth: !is_surface || material.writes_depth,
                unseen: match material.cull_mode {
                    _ if !is_surface || material.double_sided => Unseen::Nothing,
                    CULL_BACK => Unseen::Backs,
                    CULL_FRONT => Unseen::Fronts,
                    _ => Unseen::Nothing,
                },
                mirrored: item.mirrored,
            });
        };
        if material.wireframe {
            add(Shape::Lines, &element.edges);
        } else {
            add(Shape::Triangles, &element.triangles);
        }
        add(Shape::Lines, &element.lines);
        add(Shape::Points, &element.points);
    }
}

// ----- Shadows -----

/// A thing that stands in the light, and the chip's copy of it.
struct Standee<'a> {
    item: &'a DrawItem,
    kept: Arc<ChipMesh>,
}

/// What the lamps that cast shadows see, in the order of the lights.
fn lamps_of(items: &SceneItems) -> Vec<LampView> {
    let lights = &items.lights[..items.lights.len().min(MOST_LIGHTS)];
    let shadows: Vec<&Shadow> = lights
        .iter()
        .filter_map(|light| light.shadow.as_ref())
        .take(MOST_LAMPS)
        .collect();
    if shadows.is_empty() {
        return Vec::new();
    }
    let standees: Vec<Standee> = items
        .draws
        .iter()
        .filter_map(|item| {
            let wired = item.materials.iter().any(|material| material.wireframe);
            let kept = chip_mesh(&item.mesh, wired)?;
            Some(Standee { item, kept })
        })
        .collect();
    let seen: Vec<Seen> = standees
        .iter()
        .map(|standee| Seen {
            corners: box_corners(standee.kept.bounds)
                .map(|corner| matrix4_transform_point(standee.item.world_matrix, corner)),
            casts: casting_parts(standee).next().is_some(),
        })
        .collect();
    shadows
        .into_iter()
        .map(|shadow| lamp_view(shadow, &standees, outlook_of(shadow, &seen, items.view_projection)))
        .collect()
}

/// The parts of a thing that cast shadows: triangles that are filled in and solid enough.
fn casting_parts<'a>(standee: &'a Standee) -> impl Iterator<Item = Range<usize>> + 'a {
    let materials = standee.item.materials.iter().cycle();
    let parts = standee.kept.elements.iter().zip(materials);
    let solid = parts.filter(|(element, material)| {
        let strength = standee.item.opacity * material.transparency * material.diffuse_color[3];
        standee.item.casts_shadow && !material.wireframe && strength > CASTS_FROM && !element.triangles.is_empty()
    });
    solid.map(|(element, _)| element.triangles.clone())
}

fn lamp_view(shadow: &Shadow, standees: &[Standee], outlook: Option<Outlook>) -> LampView {
    // Without anything to see all lies in the light.
    let Some(outlook) = outlook else {
        return LampView {
            dots: 1,
            from_world: MATRIX4_IDENTITY.values,
            look: [0.0; 4],
            color: [0.0; 4],
            casters: Vec::new(),
        };
    };
    let mut casters = Vec::new();
    for standee in standees {
        let to_lamp = matrix4_multiply(standee.item.world_matrix, outlook.from_world);
        if is_out_of_sight(standee.kept.bounds, to_lamp) {
            continue;
        }
        casters.extend(casting_parts(standee).map(|part| Caster {
            mesh: standee.kept.buffers.clone(),
            part,
            to_lamp: to_lamp.values,
        }));
    }
    let spread = shadow.radius / BLUR_STEPS;
    LampView {
        dots: shadow.dots,
        from_world: outlook.from_world.values,
        look: [
            outlook.dot * (1.0 + spread) * shadow.bias,
            LEAST_BIAS + outlook.dot_depth * shadow.bias,
            spread / shadow.dots as f32,
            0.0,
        ],
        color: shadow.color,
        casters,
    }
}

fn covering_of(texture: &SampledTexture) -> Option<Covering> {
    let picture = if texture.shrinks {
        metal::copy_with_smaller(&texture.bitmap)?
    } else {
        metal::copy_of(&texture.bitmap)?
    };
    Some(covering_with(picture, texture))
}

/// A picture of a part of a surface, whose colors count even where it is clear.
fn numbers_covering(texture: &SampledTexture) -> Option<Covering> {
    let picture = metal::copy_unmultiplied(&texture.bitmap, texture.shrinks)?;
    Some(covering_with(picture, texture))
}

fn covering_with(picture: ChipPicture, texture: &SampledTexture) -> Covering {
    let beyond = |wrap: isize| match wrap {
        WRAP_REPEAT => BEYOND_REPEAT,
        WRAP_MIRROR => BEYOND_MIRROR,
        _ => BEYOND_CLAMP,
    };
    Covering {
        picture,
        smooth: texture.smooth,
        beyond: [beyond(texture.wrap_horizontal), beyond(texture.wrap_vertical)],
    }
}

fn mixing_of(blend_mode: isize) -> SolidMixing {
    match blend_mode {
        BLEND_ADD => SolidMixing::Add,
        BLEND_SUBTRACT => SolidMixing::Subtract,
        BLEND_MULTIPLY => SolidMixing::Multiply,
        BLEND_SCREEN => SolidMixing::Screen,
        BLEND_REPLACE => SolidMixing::Replace,
        _ => SolidMixing::Over,
    }
}

/// Whether all of a box lies beyond the same edge of the picture.
fn is_out_of_sight(bounds: ScnBoundingBox, to_target: ScnMatrix4) -> bool {
    let corners =
        box_corners(bounds).map(|corner| matrix4_transform_vector4(to_target, [corner.x, corner.y, corner.z, 1.0]));
    (0..3).any(|axis| {
        corners.iter().all(|corner| corner[axis] < -corner[3]) || corners.iter().all(|corner| corner[axis] > corner[3])
    })
}

// ----- Meshes on the chip -----

/// The parts of a mesh's order that make up one of its elements.
struct ChipElement {
    triangles: Range<usize>,
    /// The sides of the triangles, only there for wireframes.
    edges: Range<usize>,
    lines: Range<usize>,
    points: Range<usize>,
}

struct ChipMesh {
    buffers: Arc<MeshBuffers>,
    elements: Vec<ChipElement>,
    bounds: ScnBoundingBox,
}

/// The mesh a copy was made from, which keeps its address from being used again, and the copy.
type KeptMesh = (Weak<DecodedMesh>, Option<Arc<ChipMesh>>);

struct Meshes {
    /// By the mesh's address, and whether its edges are there too.
    known: Option<HashMap<(usize, bool), KeptMesh>>,
    frame: usize,
}

static MESHES: Mutex<Meshes> = Mutex::new(Meshes { known: None, frame: 0 });

/// The chip's copy of a mesh, made the first time; `None` when there is nothing to draw.
fn chip_mesh(mesh: &Arc<DecodedMesh>, wired: bool) -> Option<Arc<ChipMesh>> {
    let mut meshes = MESHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = meshes.known.get_or_insert_with(HashMap::new);
    known
        .entry((Arc::as_ptr(mesh) as usize, wired))
        .or_insert_with(|| (Arc::downgrade(mesh), copy_mesh(mesh, wired).map(Arc::new)))
        .1
        .clone()
}

/// To be called with every frame: now and then lets go of copies whose mesh is gone.
fn forget_old_meshes() {
    let mut meshes = MESHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    meshes.frame += 1;
    if meshes.frame.is_multiple_of(OLD_MESHES_CHECK) {
        if let Some(known) = meshes.known.as_mut() {
            known.retain(|_, (mesh, _)| mesh.strong_count() > 0);
        }
    }
}

fn copy_mesh(mesh: &DecodedMesh, wired: bool) -> Option<ChipMesh> {
    let mut corners = Vec::with_capacity(mesh.positions.len() * CORNER_NUMBERS);
    let mut bounds = None;
    for (index, &place) in mesh.positions.iter().enumerate() {
        bounds = Some(expand_bounds(bounds, place));
        let upward = ScnVector3 { x: 0.0, y: 1.0, z: 0.0 };
        let normal = mesh.normals.get(index).copied().unwrap_or(upward);
        corners.extend([place.x, place.y, place.z, normal.x, normal.y, normal.z]);
        corners.extend(mesh.spots(index));
        corners.extend(mesh.colors.get(index).copied().unwrap_or([1.0; 4]));
    }
    let count = mesh
        .element_triangles
        .len()
        .max(mesh.element_lines.len())
        .max(mesh.element_points.len());
    let mut order: Vec<u32> = Vec::new();
    let mut put = |indices: &mut dyn Iterator<Item = usize>| {
        let start = order.len();
        order.extend(indices.map(|index| index as u32));
        start..order.len()
    };
    let elements = (0..count)
        .map(|element| {
            let triangles = mesh.element_triangles.get(element).map_or(&[][..], Vec::as_slice);
            let sides = triangles
                .iter()
                .filter(|_| wired)
                .flat_map(|&[first, second, third]| [first, second, second, third, third, first]);
            ChipElement {
                triangles: put(&mut triangles.iter().flatten().copied()),
                edges: put(&mut sides.into_iter()),
                lines: put(&mut mesh.element_lines.get(element).into_iter().flatten().flatten().copied()),
                points: put(&mut mesh.element_points.get(element).into_iter().flatten().copied()),
            }
        })
        .collect();
    Some(ChipMesh {
        buffers: Arc::new(MeshBuffers::new(&corners, &order)?),
        elements,
        bounds: bounds?,
    })
}
