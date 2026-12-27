//! Normals, tangents, texture coordinates and baked light of a mesh.
//!
//! Used by `super` (`mesh`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;
use crate::apple::graphics::model_io::baking::{texture_pixels, vertex_colors, Shading};

pub(super) extern "C" fn mesh_add_normals(this: Id, _: Sel, name: Id, _crease_threshold: f32) {
    let positions = read_mesh_positions(this);
    if positions.is_empty() {
        return;
    }
    let mut accumulators = vec![[0.0f32; 3]; positions.len()];
    for submesh in collections::array_items(mesh_submeshes(this, 0)) {
        for [first, second, third] in read_submesh_triangles(submesh) {
            let (Some(&corner0), Some(&corner1), Some(&corner2)) = (
                positions.get(first as usize),
                positions.get(second as usize),
                positions.get(third as usize),
            ) else {
                continue;
            };
            let edge1 = [
                corner1[0] - corner0[0],
                corner1[1] - corner0[1],
                corner1[2] - corner0[2],
            ];
            let edge2 = [
                corner2[0] - corner0[0],
                corner2[1] - corner0[1],
                corner2[2] - corner0[2],
            ];
            let face_normal = [
                edge1[1] * edge2[2] - edge1[2] * edge2[1],
                edge1[2] * edge2[0] - edge1[0] * edge2[2],
                edge1[0] * edge2[1] - edge1[1] * edge2[0],
            ];
            for vertex in [first as usize, second as usize, third as usize] {
                accumulators[vertex][0] += face_normal[0];
                accumulators[vertex][1] += face_normal[1];
                accumulators[vertex][2] += face_normal[2];
            }
        }
    }
    let normals: Vec<[f32; 4]> = accumulators
        .into_iter()
        .map(|normal| {
            let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
            if length > 1e-6 {
                [normal[0] / length, normal[1] / length, normal[2] / length, 0.0]
            } else {
                [0.0, 1.0, 0.0, 0.0]
            }
        })
        .collect();
    write_dedicated_attribute(this, &string::get(name), VERTEX_FORMAT_FLOAT3, &normals);
}

pub(super) fn compute_tangents(
    mesh: Id,
    texcoord_name: &str,
    normal_name: Option<&str>,
) -> (Vec<[f32; 4]>, Vec<[f32; 4]>) {
    let positions = read_mesh_positions(mesh);
    let count = positions.len();
    let texcoords = read_mesh_attribute_vec4(mesh, texcoord_name);
    let normals = normal_name
        .map(|attr| read_mesh_attribute_vec4(mesh, attr))
        .unwrap_or_default();
    let mut tan1 = vec![[0.0f32; 3]; count];
    let mut tan2 = vec![[0.0f32; 3]; count];
    for submesh in collections::array_items(mesh_submeshes(mesh, 0)) {
        for [first, second, third] in read_submesh_triangles(submesh) {
            let (i0, i1, i2) = (first as usize, second as usize, third as usize);
            if i0 >= count || i1 >= count || i2 >= count {
                continue;
            }
            let (corner0, corner1, corner2) = (positions[i0], positions[i1], positions[i2]);
            let uv0 = texcoords.get(i0).copied().unwrap_or([0.0; 4]);
            let uv1 = texcoords.get(i1).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]);
            let uv2 = texcoords.get(i2).copied().unwrap_or([0.0, 1.0, 0.0, 0.0]);
            let delta_x1 = corner1[0] - corner0[0];
            let delta_y1 = corner1[1] - corner0[1];
            let delta_z1 = corner1[2] - corner0[2];
            let delta_x2 = corner2[0] - corner0[0];
            let delta_y2 = corner2[1] - corner0[1];
            let delta_z2 = corner2[2] - corner0[2];
            let delta_across1 = uv1[0] - uv0[0];
            let delta_down1 = uv1[1] - uv0[1];
            let delta_across2 = uv2[0] - uv0[0];
            let delta_down2 = uv2[1] - uv0[1];
            let determinant = delta_across1 * delta_down2 - delta_across2 * delta_down1;
            let scale = if determinant.abs() > 1e-8 {
                1.0 / determinant
            } else {
                1.0
            };
            let across_direction = [
                (delta_down2 * delta_x1 - delta_down1 * delta_x2) * scale,
                (delta_down2 * delta_y1 - delta_down1 * delta_y2) * scale,
                (delta_down2 * delta_z1 - delta_down1 * delta_z2) * scale,
            ];
            let down_direction = [
                (delta_across1 * delta_x2 - delta_across2 * delta_x1) * scale,
                (delta_across1 * delta_y2 - delta_across2 * delta_y1) * scale,
                (delta_across1 * delta_z2 - delta_across2 * delta_z1) * scale,
            ];
            for vertex in [i0, i1, i2] {
                for axis in 0..3 {
                    tan1[vertex][axis] += across_direction[axis];
                    tan2[vertex][axis] += down_direction[axis];
                }
            }
        }
    }
    let mut tangents = Vec::with_capacity(count);
    let mut bitangents = Vec::with_capacity(count);
    for vertex in 0..count {
        let normal = normals.get(vertex).copied().unwrap_or([0.0, 1.0, 0.0, 0.0]);
        let tangent = tan1[vertex];
        let dot_nt = normal[0] * tangent[0] + normal[1] * tangent[1] + normal[2] * tangent[2];
        let ortho = [
            tangent[0] - normal[0] * dot_nt,
            tangent[1] - normal[1] * dot_nt,
            tangent[2] - normal[2] * dot_nt,
        ];
        let length = (ortho[0] * ortho[0] + ortho[1] * ortho[1] + ortho[2] * ortho[2]).sqrt();
        let unit = if length > 1e-6 {
            [ortho[0] / length, ortho[1] / length, ortho[2] / length]
        } else {
            [1.0, 0.0, 0.0]
        };
        let cross = [
            normal[1] * unit[2] - normal[2] * unit[1],
            normal[2] * unit[0] - normal[0] * unit[2],
            normal[0] * unit[1] - normal[1] * unit[0],
        ];
        let handedness = if cross[0] * tan2[vertex][0] + cross[1] * tan2[vertex][1] + cross[2] * tan2[vertex][2] < 0.0 {
            -1.0
        } else {
            1.0
        };
        tangents.push([unit[0], unit[1], unit[2], handedness]);
        bitangents.push([cross[0] * handedness, cross[1] * handedness, cross[2] * handedness, 0.0]);
    }
    (tangents, bitangents)
}

pub(super) extern "C" fn mesh_add_tangent_basis_normal(
    this: Id,
    _: Sel,
    texcoord_name: Id,
    normal_name: Id,
    tangent_name: Id,
) {
    let normal_text = if normal_name != 0 {
        Some(string::get(normal_name))
    } else {
        None
    };
    let (tangents, _) = compute_tangents(this, &string::get(texcoord_name), normal_text.as_deref());
    write_dedicated_attribute(this, &string::get(tangent_name), VERTEX_FORMAT_FLOAT4, &tangents);
}

pub(super) extern "C" fn mesh_add_tangent_basis_bitangent(
    this: Id,
    _: Sel,
    texcoord_name: Id,
    tangent_name: Id,
    bitangent_name: Id,
) {
    let (tangents, bitangents) = compute_tangents(this, &string::get(texcoord_name), Some("normal"));
    if tangent_name != 0 {
        write_dedicated_attribute(this, &string::get(tangent_name), VERTEX_FORMAT_FLOAT4, &tangents);
    }
    if bitangent_name != 0 {
        write_dedicated_attribute(this, &string::get(bitangent_name), VERTEX_FORMAT_FLOAT3, &bitangents);
    }
}

pub(super) extern "C" fn mesh_flip_texcoords(this: Id, _: Sel, name: Id) {
    let text = string::get(name);
    let mut values = read_mesh_attribute_vec4(this, &text);
    for quad in &mut values {
        quad[1] = 1.0 - quad[1];
    }
    write_dedicated_attribute(this, &text, VERTEX_FORMAT_FLOAT2, &values);
}

pub(super) extern "C" fn mesh_make_unique(_this: Id, _: Sel) {}

pub(super) extern "C" fn mesh_make_unique_error(_this: Id, _: Sel, _out_error: *mut Id) -> bool {
    true
}

/// The rays per point for a quality from 0 to 1.
fn rays_for(quality: f32) -> usize {
    16 + (quality.clamp(0.0, 1.0) * 240.0) as usize
}

/// The texture side for a quality from 0 to 1.
fn side_for(quality: f32) -> usize {
    64 + (quality.clamp(0.0, 1.0) * 448.0) as usize
}

fn bake_vertices(mesh: Id, shading: Shading, objects: Id, attribute_name: Id) -> bool {
    if mesh_vertex_count(mesh, 0) == 0 {
        return false;
    }
    let values = vertex_colors(mesh, objects, &shading);
    write_dedicated_attribute(mesh, &string::get(attribute_name), VERTEX_FORMAT_FLOAT4, &values);
    true
}

fn bake_texture(mesh: Id, shading: Shading, size: [usize; 2], objects: Id, coordinates: Id, property_name: Id) -> bool {
    let [width, height] = size;
    let coordinates = string::get(coordinates);
    let Some(pixels) = texture_pixels(mesh, objects, &shading, &coordinates, width, height) else {
        return false;
    };
    attach_bake_texture(mesh, property_name, width, height, &pixels)
}

fn lights_of(lights: Id) -> Shading {
    Shading::Lights(if lights == 0 {
        Vec::new()
    } else {
        collections::array_items(lights)
    })
}

fn sizes_of(size: int32x2_t) -> [usize; 2] {
    from_int2(size).map(|side| side.max(1) as usize)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn mesh_generate_ao_texture_size(
    this: Id,
    _: Sel,
    size: int32x2_t,
    rays: usize,
    attenuation: f32,
    objects: Id,
    coordinates: Id,
    property_name: Id,
) -> bool {
    let shading = Shading::Openness { rays, attenuation };
    bake_texture(this, shading, sizes_of(size), objects, coordinates, property_name)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn mesh_generate_ao_texture_quality(
    this: Id,
    _: Sel,
    quality: f32,
    attenuation: f32,
    objects: Id,
    coordinates: Id,
    property_name: Id,
) -> bool {
    let shading = Shading::Openness {
        rays: rays_for(quality),
        attenuation,
    };
    let side = side_for(quality);
    bake_texture(this, shading, [side, side], objects, coordinates, property_name)
}

pub(super) extern "C" fn mesh_generate_ao_vertex_rays(
    this: Id,
    _: Sel,
    rays: usize,
    attenuation: f32,
    objects: Id,
    attribute_name: Id,
) -> bool {
    bake_vertices(this, Shading::Openness { rays, attenuation }, objects, attribute_name)
}

pub(super) extern "C" fn mesh_generate_ao_vertex_quality(
    this: Id,
    _: Sel,
    quality: f32,
    attenuation: f32,
    objects: Id,
    attribute_name: Id,
) -> bool {
    let shading = Shading::Openness {
        rays: rays_for(quality),
        attenuation,
    };
    bake_vertices(this, shading, objects, attribute_name)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn mesh_generate_lightmap_size(
    this: Id,
    _: Sel,
    size: int32x2_t,
    lights: Id,
    objects: Id,
    coordinates: Id,
    property_name: Id,
) -> bool {
    bake_texture(
        this,
        lights_of(lights),
        sizes_of(size),
        objects,
        coordinates,
        property_name,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn mesh_generate_lightmap_quality(
    this: Id,
    _: Sel,
    quality: f32,
    lights: Id,
    objects: Id,
    coordinates: Id,
    property_name: Id,
) -> bool {
    let side = side_for(quality);
    bake_texture(
        this,
        lights_of(lights),
        [side, side],
        objects,
        coordinates,
        property_name,
    )
}

pub(super) extern "C" fn mesh_generate_lightmap_vertices(
    this: Id,
    _: Sel,
    lights: Id,
    objects: Id,
    attribute_name: Id,
) -> bool {
    bake_vertices(this, lights_of(lights), objects, attribute_name)
}

fn attach_bake_texture(mesh: Id, property_name: Id, width: usize, height: usize, pixels: &[u8]) -> bool {
    let raw = data::make(pixels);
    let texture = alloc_model("MDLTexture");
    let selector =
        runtime::sel("initWithData:topLeftOrigin:name:dimensions:rowStride:channelCount:channelEncoding:isCube:");
    if let Some(implementation) = runtime::imp_for(texture, selector) {
        let init_call: extern "C" fn(Id, Sel, Id, bool, Id, int32x2_t, isize, usize, isize, bool) -> Id =
            unsafe { std::mem::transmute(implementation) };
        init_call(
            texture,
            selector,
            raw,
            true,
            property_name,
            super::super::to_int2([width as i32, height as i32]),
            (width * 4) as isize,
            4,
            1,
            false,
        );
    }
    counted::release(raw);
    let sampler = alloc_model("MDLTextureSampler");
    runtime::send(sampler, "setTexture:", &[texture]);
    for submesh in collections::array_items(mesh_submeshes(mesh, 0)) {
        let material = submesh_material(submesh, 0);
        if material != 0 {
            let prop = runtime::send(
                runtime::send(runtime::class_named("MDLMaterialProperty"), "alloc", &[]),
                "initWithName:semantic:textureSampler:",
                &[
                    property_name,
                    super::super::materials::SEMANTIC_AMBIENT_OCCLUSION,
                    sampler,
                ],
            );
            runtime::send(material, "setProperty:", &[prop]);
            counted::release(prop);
        }
    }
    counted::release(sampler);
    counted::release(texture);
    true
}
