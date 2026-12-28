//! Shapes and materials as Apple's 3D scene editor saved them.
//!
//! Used by `super::register`, and by `super::saved_scenes` for a scene's background. Uses
//! `super::{geometry_buffers, material, saved_values, saved_scenes}` and `services::system::saved_entries`.
//!
//! Main parts, in order: `register`, ready-made shapes, meshes with their buffers, corners with several numbers and
//! faces with many sides, and materials.

use std::collections::HashMap;

use super::geometry_buffers::{build_element, build_source};
use super::saved_encoders::register_encoders;
use super::saved_scenes::{find_file, path_in};
use super::saved_values::{
    give_object, give_reals, give_words, matrix, new, object_of, set_matrix, set_real, set_word, Setting,
};
use super::skies::{computed_sky, SkyNumbers};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing;
use crate::apple::services::system::saved_classes::make_saved;
use crate::apple::services::system::saved_entries::{Saved, SavedObject};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// `SCNGeometryPrimitiveTypeTriangles` and `…Polygon`.
const TRIANGLES: i64 = 0;
const POLYGONS: i64 = 4;
/// How many corners one of each kind of piece has: a triangle of a list or strip, a line, a point.
const CORNERS: [usize; 4] = [3, 1, 2, 1];
/// More corners than this can't be meant.
const MOST_CORNERS: usize = 1 << 24;
/// Lists of numbers a mesh may have for its corners.
const MOST_CHANNELS: usize = 16;

pub(super) fn register() {
    make_saved(&["SCNGeometry"], make_mesh);
    make_saved(&SHAPES, make_ready_shape);
    make_saved(&["SCNMaterial"], make_material);
    register_encoders();
}

// ----- Ready-made shapes -----

const SHAPES: [&str; 11] = [
    "SCNBox",
    "SCNSphere",
    "SCNPlane",
    "SCNCylinder",
    "SCNCone",
    "SCNCapsule",
    "SCNTorus",
    "SCNPyramid",
    "SCNTube",
    "SCNFloor",
    "SCNText",
];

/// The sizes of all shapes; a file puts the name of the shape before most of them.
pub(super) const SIZES: [Setting; 16] = [
    ("width", "setWidth:"),
    ("height", "setHeight:"),
    ("length", "setLength:"),
    ("chamferRadius", "setChamferRadius:"),
    ("cornerRadius", "setCornerRadius:"),
    ("radius", "setRadius:"),
    ("topRadius", "setTopRadius:"),
    ("bottomRadius", "setBottomRadius:"),
    ("capRadius", "setCapRadius:"),
    ("ringRadius", "setRingRadius:"),
    ("pipeRadius", "setPipeRadius:"),
    ("innerRadius", "setInnerRadius:"),
    ("outerRadius", "setOuterRadius:"),
    ("reflectivity", "setReflectivity:"),
    ("extrusionDepth", "setExtrusionDepth:"),
    ("flatness", "setFlatness:"),
];

pub(super) const COUNTS: [Setting; 11] = [
    ("segmentCount", "setSegmentCount:"),
    ("radialSegmentCount", "setRadialSegmentCount:"),
    ("widthSegmentCount", "setWidthSegmentCount:"),
    ("heightSegmentCount", "setHeightSegmentCount:"),
    ("lengthSegmentCount", "setLengthSegmentCount:"),
    ("chamferSegmentCount", "setChamferSegmentCount:"),
    ("cornerSegmentCount", "setCornerSegmentCount:"),
    ("ringSegmentCount", "setRingSegmentCount:"),
    ("pipeSegmentCount", "setPipeSegmentCount:"),
    ("capSegmentCount", "setCapSegmentCount:"),
    ("geodesic", "setGeodesic:"),
];

fn make_ready_shape(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let class = saved.class_name();
    let shape = new(&class);
    let before = class.trim_start_matches("SCN").to_lowercase();
    let find = |name: &str| {
        let own = format!("{before}{name}");
        if saved.has(&own) {
            Some(own)
        } else {
            saved.has(name).then(|| name.to_string())
        }
    };
    if class == "SCNText" {
        give_object(shape, &saved, ("font", "setFont:"));
        give_object(shape, &saved, ("string", "setString:"));
    }
    for (name, setter) in SIZES {
        // A floor without a size goes on for ever.
        if let Some(size) = find(name).map(|entry| saved.real(&entry, 0.0)) {
            if class != "SCNFloor" || size != 0.0 || name == "reflectivity" {
                set_real(shape, setter, size);
            }
        }
    }
    for (name, setter) in COUNTS {
        if let Some(count) = find(name).map(|entry| saved.whole(&entry, 0)) {
            if count >= 0 {
                set_word(shape, setter, count as usize);
            }
        }
    }
    finish(shape, &saved)
}

/// What every shape has: a name and materials.
fn finish(shape: Id, saved: &Saved) -> Id {
    give_object(shape, saved, ("name", "setName:"));
    let materials = saved.objects("materials");
    if !materials.is_empty() {
        let list = collections::array_from(&materials);
        set_word(shape, "setMaterials:", list);
        counted::release(list);
    }
    shape
}

// ----- Meshes -----

/// The kinds of values of corners, in the order their numbers have in a face.
pub(super) const KINDS: [&str; 5] = [
    "kGeometrySourceSemanticVertex",
    "kGeometrySourceSemanticNormal",
    "kGeometrySourceSemanticColor",
    "kGeometrySourceSemanticTexcoord",
    "kGeometrySourceSemanticTangent",
];

/// The values of one kind, as they are in the file.
struct Values {
    kind: &'static str,
    /// Which of a corner's numbers says the place in here.
    channel: usize,
    bytes: Vec<u8>,
    count: usize,
    parts: usize,
    part_size: usize,
    offset: usize,
    stride: usize,
    floats: bool,
}

impl Values {
    fn read(kind: &'static str, channel: usize, saved: &Saved) -> Option<Values> {
        let whole = |entry, usual| saved.whole(entry, usual).max(0) as usize;
        let (parts, part_size) = (whole("componentsPerVector", 3), whole("bytesPerComponent", 4));
        if parts > 4 || part_size > 8 {
            return None;
        }
        let stride = match whole("dataStride", 0) {
            0 => parts * part_size,
            stride => stride,
        };
        Some(Values {
            kind,
            channel,
            bytes: saved.bytes("data")?,
            count: whole("vectorCount", 0).min(MOST_CORNERS),
            parts,
            part_size,
            offset: whole("dataOffset", 0),
            stride,
            floats: saved.flag("floatComponents", true),
        })
    }

    /// Only the places in `order`, one after the other.
    fn picked(&self, order: &[usize]) -> Values {
        let size = self.parts * self.part_size;
        let mut bytes = Vec::with_capacity(order.len() * size);
        for place in order {
            let start = place.saturating_mul(self.stride).saturating_add(self.offset);
            match self.bytes.get(start..start.saturating_add(size)) {
                Some(value) => bytes.extend_from_slice(value),
                None => bytes.resize(bytes.len() + size, 0),
            }
        }
        Values {
            bytes,
            count: order.len(),
            offset: 0,
            stride: size,
            ..*self
        }
    }

    fn source(self) -> Id {
        build_source(
            self.bytes,
            self.kind,
            self.count as isize,
            self.floats,
            self.parts as isize,
            self.part_size as isize,
            self.offset as isize,
            self.stride as isize,
        )
    }
}

/// The faces of a mesh that share a material.
struct Faces {
    kind: i64,
    count: usize,
    /// The numbers of each corner, `channels` for every one.
    numbers: Vec<usize>,
    channels: usize,
}

impl Faces {
    fn read(saved: &Saved) -> Option<Faces> {
        let kind = saved.whole("primitiveType", TRIANGLES);
        let count = saved.whole("primitiveCount", 0).clamp(0, MOST_CORNERS as i64) as usize;
        let size = saved.whole("bytesPerIndex", 2);
        let channels = saved.whole("indicesChannelCount", 1).max(1) as usize;
        // Every kind of value could have its own, and more than that says nothing.
        if channels > MOST_CHANNELS {
            return None;
        }
        let numbers = match saved.bytes("elementData") {
            Some(bytes) => numbers_in(&bytes, size)?,
            // Without numbers the corners simply follow each other.
            None => (0..count * CORNERS.get(kind as usize)? + if kind == 1 { 2 } else { 0 }).collect(),
        };
        if numbers.len() > MOST_CORNERS {
            return None;
        }
        let faces = Faces {
            kind,
            count,
            numbers,
            channels,
        };
        Some(if kind == POLYGONS { faces.in_triangles() } else { faces })
    }

    /// Faces with any number of sides as triangles: first come all their numbers of sides, then their corners.
    fn in_triangles(self) -> Faces {
        let (sides, corners) = self.numbers.split_at(self.count.min(self.numbers.len()));
        let mut numbers = Vec::new();
        let mut start = 0;
        for &sides in sides {
            // A damaged file may promise more corners than it has.
            let end = start + sides * self.channels;
            let Some(face) = corners.get(start..end) else {
                break;
            };
            let corner = |place: usize| &face[place * self.channels..(place + 1) * self.channels];
            for second in 1..sides.saturating_sub(1) {
                for place in [0, second, second + 1] {
                    numbers.extend_from_slice(corner(place));
                }
            }
            start = end;
        }
        Faces {
            kind: TRIANGLES,
            count: numbers.len() / self.channels / 3,
            numbers,
            channels: self.channels,
        }
    }

    fn element(&self) -> Id {
        let bytes: Vec<u8> = self
            .numbers
            .iter()
            .flat_map(|&number| (number as u32).to_le_bytes())
            .collect();
        build_element(bytes, self.kind as isize, self.count as isize, 4)
    }
}

fn numbers_in(bytes: &[u8], size: i64) -> Option<Vec<usize>> {
    let all = match size {
        1 => bytes.iter().map(|&byte| usize::from(byte)).collect(),
        2 => bytes
            .chunks_exact(2)
            .map(|part| usize::from(u16::from_le_bytes([part[0], part[1]])))
            .collect(),
        4 => bytes
            .chunks_exact(4)
            .map(|part| u32::from_le_bytes([part[0], part[1], part[2], part[3]]) as usize)
            .collect(),
        _ => return None,
    };
    Some(all)
}

fn make_mesh(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let channels = saved.wholes("sourceChannels");
    let parts = KINDS
        .into_iter()
        .flat_map(|kind| saved.parts(kind).into_iter().map(move |part| (kind, part)));
    let mut values: Vec<Values> = parts
        .enumerate()
        .filter_map(|(place, (kind, part))| {
            let channel = channels.get(place).map_or(0, |&channel| channel.max(0) as usize);
            Values::read(kind, channel, &part)
        })
        .collect();
    let mut faces: Vec<Faces> = saved.parts("elements").iter().filter_map(Faces::read).collect();
    if faces.iter().any(|faces| faces.channels > 1) {
        values = join_channels(&values, &mut faces);
    }
    let sources: Vec<Id> = values.into_iter().map(Values::source).collect();
    let elements: Vec<Id> = faces.iter().map(Faces::element).collect();
    let lists = [&sources, &elements].map(|list| counted::autorelease(collections::array_from(list)));
    let mesh = runtime::send(
        runtime::class_named("SCNGeometry"),
        "geometryWithSources:elements:",
        &lists,
    );
    finish(counted::retain(mesh), &saved)
}

/// Gives every corner one number instead of one for each kind of value: corners with the same numbers become one.
fn join_channels(values: &[Values], faces: &mut [Faces]) -> Vec<Values> {
    let most = faces.iter().map(|faces| faces.channels).max().unwrap_or(1);
    let mut known: HashMap<Vec<usize>, usize> = HashMap::new();
    let mut corners: Vec<Vec<usize>> = Vec::new();
    for faces in faces {
        let joined = faces.numbers.chunks_exact(faces.channels).map(|corner| {
            // One number for all stands in each place.
            let corner: Vec<usize> = (0..most).map(|channel| corner[channel.min(corner.len() - 1)]).collect();
            *known.entry(corner.clone()).or_insert_with(|| {
                corners.push(corner);
                corners.len() - 1
            })
        });
        faces.numbers = joined.collect();
        faces.channels = 1;
    }
    let order = |channel: usize| -> Vec<usize> { corners.iter().map(|corner| corner[channel.min(most - 1)]).collect() };
    values
        .iter()
        .map(|values| values.picked(&order(values.channel)))
        .collect()
}

// ----- Materials -----

/// The parts of a material: how the file and the kit call them.
pub(super) const PARTS: [&str; 13] = [
    "diffuse",
    "ambient",
    "specular",
    "emission",
    "transparent",
    "reflective",
    "multiply",
    "normal",
    "ambientOcclusion",
    "selfIllumination",
    "metalness",
    "roughness",
    "displacement",
];

fn make_material(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let material = new("SCNMaterial");
    for name in PARTS {
        if let Some(settings) = saved.part(name) {
            fill_property(runtime::send(material, name, &[]), &settings);
        }
    }
    give_object(material, &saved, ("name", "setName:"));
    give_object(material, &saved, ("lightingModelName", "setLightingModelName:"));
    give_reals(
        material,
        &saved,
        &[
            ("shininess", "setShininess:"),
            ("transparency", "setTransparency:"),
            ("fresnelExponent", "setFresnelExponent:"),
        ],
    );
    give_words(
        material,
        &saved,
        &[
            ("litPerPixel", "setLitPerPixel:"),
            ("doubleSided", "setDoubleSided:"),
            ("cullMode", "setCullMode:"),
            ("blendMode", "setBlendMode:"),
            ("transparencyMode", "setTransparencyMode:"),
            ("locksAmbientWithDiffuse", "setLocksAmbientWithDiffuse:"),
            ("writesToDepthBuffer", "setWritesToDepthBuffer:"),
            ("readsFromDepthBuffer", "setReadsFromDepthBuffer:"),
            ("colorBufferWriteMask", "setColorBufferWriteMask:"),
        ],
    );
    material
}

/// Gives a part of a material (or a scene's background) its color, number or picture, and how a picture lies on it.
pub(super) fn fill_property(property: Id, saved: &Saved) {
    let contents = if let Some(image) = saved.part("image") {
        picture_of(&image)
    } else if saved.has("float") {
        counted::autorelease(collections::number_float(saved.real("float", 0.0)))
    } else {
        object_of(saved, "color")
    };
    if contents != 0 {
        set_word(property, "setContents:", contents);
    }
    give_reals(property, saved, &[("intensity", "setIntensity:")]);
    give_words(
        property,
        saved,
        &[
            ("wrapS", "setWrapS:"),
            ("wrapT", "setWrapT:"),
            ("minificationFilter", "setMinificationFilter:"),
            ("magnificationFilter", "setMagnificationFilter:"),
            ("mipFilter", "setMipFilter:"),
        ],
    );
    // -1 and 255 both say that no channel was chosen.
    let channel = saved.whole("mappingChannel", 0);
    if (0..8).contains(&channel) {
        set_word(property, "setMappingChannel:", channel as usize);
    }
    set_matrix(property, "setContentsTransform:", matrix(saved, "contentsTransform"));
}

/// The picture a file names; 0 when it is not in the app.
pub(super) fn picture_of(image: &Saved) -> Id {
    let entries = image.members();
    let find = |name: &str| entries.iter().find(|(key, _)| key == name).map(|(_, entry)| entry);
    let path = find("path").map(|path| path.text());
    let path = path.or_else(|| path_in(&find("URL")?.read()?));
    let Some(path) = path.filter(|path| !path.is_empty()) else {
        return match find("type") {
            Some(kind) if kind.text() == "MDLSkyCubeTexture" => {
                let real = |name| find(name).map_or(0.0, SavedObject::real);
                let ground = find("groundColor").and_then(|color| color.bytes());
                let ground = ground.map_or(0, |archive| Saved::root_of(&archive));
                let sky = computed_sky(&SkyNumbers {
                    saturation: real("saturation"),
                    sun: real("sunElevation"),
                    ground: drawing::rgba_if_color(ground).unwrap_or([0.3, 0.3, 0.3, 1.0]),
                });
                counted::autorelease(drawing::make_image(sky))
            }
            _ => {
                crate::log!("SceneKit: a saved picture of an unknown kind is not made");
                0
            }
        };
    };
    let class = runtime::class_named("UIImage");
    let picture = match find_file(&path) {
        Some(file) => {
            let file = counted::autorelease(string::make(&file.to_string_lossy()));
            runtime::send(class, "imageWithContentsOfFile:", &[file])
        }
        None => {
            let name = std::path::Path::new(&path).file_stem().unwrap_or_default();
            let name = counted::autorelease(string::make(&name.to_string_lossy()));
            runtime::send(class, "imageNamed:", &[name])
        }
    };
    if picture == 0 {
        crate::log!("SceneKit: no picture {path}");
    }
    picture
}
