//! Reading Wavefront `.obj` files and their `.mtl` materials.
//!
//! Used by `super` (`formats`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) fn parse_wavefront(path: &Path, text: &str, allocator: Id) -> Result<Vec<Id>, String> {
    let mut raw_positions: Vec<[f32; 3]> = Vec::new();
    let mut raw_normals: Vec<[f32; 3]> = Vec::new();
    let mut raw_texcoords: Vec<[f32; 2]> = Vec::new();
    let mut materials: HashMap<String, Id> = HashMap::new();
    let mut current_name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("mesh")
        .to_string();
    let mut current_material = String::new();

    struct PendingGroup {
        material: String,
        indices: Vec<u32>,
    }
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut texcoords: Vec<[f32; 2]> = Vec::new();
    let mut cache: HashMap<(usize, usize, usize), u32> = HashMap::new();
    let mut groups: Vec<PendingGroup> = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut tokens = line.split_whitespace();
        let Some(keyword) = tokens.next() else {
            continue;
        };
        match keyword {
            "mtllib" => {
                let library_name = line.strip_prefix("mtllib").unwrap_or("").trim();
                if let Some(parent) = path.parent() {
                    if let Ok(mtl_text) = std::fs::read_to_string(parent.join(library_name)) {
                        parse_mtl(&mtl_text, &mut materials);
                    }
                }
            }
            "o" | "g" => {
                if let Some(name) = tokens.next() {
                    current_name = name.to_string();
                }
            }
            "usemtl" => {
                current_material = tokens.next().unwrap_or("").to_string();
            }
            "v" => {
                let coords: Vec<f32> = tokens.filter_map(|token| token.parse().ok()).collect();
                if coords.len() >= 3 {
                    raw_positions.push([coords[0], coords[1], coords[2]]);
                }
            }
            "vn" => {
                let coords: Vec<f32> = tokens.filter_map(|token| token.parse().ok()).collect();
                if coords.len() >= 3 {
                    raw_normals.push([coords[0], coords[1], coords[2]]);
                }
            }
            "vt" => {
                let coords: Vec<f32> = tokens.filter_map(|token| token.parse().ok()).collect();
                if coords.len() >= 2 {
                    raw_texcoords.push([coords[0], coords[1]]);
                }
            }
            "f" => {
                let mut face_vertices = Vec::new();
                for vertex_token in tokens {
                    let parts: Vec<&str> = vertex_token.split('/').collect();
                    let position_index =
                        resolve_wavefront_index(parts.first().copied().unwrap_or(""), raw_positions.len());
                    let uv_index = resolve_wavefront_index(parts.get(1).copied().unwrap_or(""), raw_texcoords.len());
                    let norm_index = resolve_wavefront_index(parts.get(2).copied().unwrap_or(""), raw_normals.len());
                    let key = (position_index, uv_index, norm_index);
                    let index = *cache.entry(key).or_insert_with(|| {
                        let created = positions.len() as u32;
                        positions.push(
                            position_index
                                .checked_sub(1)
                                .and_then(|slot| raw_positions.get(slot).copied())
                                .unwrap_or([0.0; 3]),
                        );
                        texcoords.push(
                            uv_index
                                .checked_sub(1)
                                .and_then(|slot| raw_texcoords.get(slot).copied())
                                .unwrap_or([0.0; 2]),
                        );
                        normals.push(
                            norm_index
                                .checked_sub(1)
                                .and_then(|slot| raw_normals.get(slot).copied())
                                .unwrap_or([0.0, 1.0, 0.0]),
                        );
                        created
                    });
                    face_vertices.push(index);
                }
                if face_vertices.len() >= 3 {
                    if groups.last().is_none_or(|group| group.material != current_material) {
                        groups.push(PendingGroup {
                            material: current_material.clone(),
                            indices: Vec::new(),
                        });
                    }
                    let target = groups.last_mut().unwrap();
                    for corner in 1..(face_vertices.len() - 1) {
                        target.indices.push(face_vertices[0]);
                        target.indices.push(face_vertices[corner]);
                        target.indices.push(face_vertices[corner + 1]);
                    }
                }
            }
            _ => {}
        }
    }

    if positions.is_empty() {
        for (_, material) in materials {
            counted::release(material);
        }
        return Ok(Vec::new());
    }
    let has_normals = !raw_normals.is_empty();
    let mesh = build_standard_mesh(
        &positions,
        &normals,
        &texcoords,
        &[],
        GEOMETRY_TYPE_TRIANGLES,
        0,
        allocator,
    );
    let name_object = string::make(&current_name);
    runtime::send(mesh, "setName:", &[name_object]);
    counted::release(name_object);

    let submeshes = runtime::send(mesh, "submeshes", &[]);
    runtime::send(submeshes, "removeAllObjects", &[]);
    for group in groups {
        let material = materials.get(&group.material).copied().unwrap_or(0);
        let submesh = build_submesh_u32(&group.indices, GEOMETRY_TYPE_TRIANGLES, material, allocator);
        runtime::send(submeshes, "addObject:", &[submesh]);
        counted::release(submesh);
    }
    if !has_normals {
        let normal_name = string::make("normal");
        runtime::send(mesh, "addNormalsWithAttributeNamed:creaseThreshold:", &[normal_name, 0]);
        counted::release(normal_name);
    }
    for (_, material) in materials {
        counted::release(material);
    }
    Ok(vec![mesh])
}

pub(super) fn resolve_wavefront_index(token: &str, count: usize) -> usize {
    let Ok(parsed) = token.parse::<isize>() else {
        return 0;
    };
    if parsed > 0 {
        parsed as usize
    } else if parsed < 0 {
        (count as isize + parsed + 1).max(0) as usize
    } else {
        0
    }
}

pub(super) fn parse_mtl(text: &str, materials: &mut HashMap<String, Id>) {
    let mut current: Option<Id> = None;
    for raw_line in text.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        let mut tokens = line.split_whitespace();
        let Some(keyword) = tokens.next() else {
            continue;
        };
        match keyword {
            "newmtl" => {
                let name = tokens.next().unwrap_or("material").to_string();
                let material = make_material(&name);
                if let Some(previous) = materials.insert(name, material) {
                    counted::release(previous);
                }
                current = Some(material);
            }
            "Kd" => {
                if let Some(material) = current {
                    let values: Vec<f32> = tokens.filter_map(|token| token.parse().ok()).collect();
                    if values.len() >= 3 {
                        let prop =
                            make_float3_property("baseColor", SEMANTIC_BASE_COLOR, [values[0], values[1], values[2]]);
                        runtime::send(material, "setProperty:", &[prop]);
                        counted::release(prop);
                    }
                }
            }
            "Ks" => {
                if let Some(material) = current {
                    let values: Vec<f32> = tokens.filter_map(|token| token.parse().ok()).collect();
                    if values.len() >= 3 {
                        let prop =
                            make_float3_property("specular", SEMANTIC_SPECULAR, [values[0], values[1], values[2]]);
                        runtime::send(material, "setProperty:", &[prop]);
                        counted::release(prop);
                    }
                }
            }
            "Ns" => {
                if let Some(material) = current {
                    if let Some(exponent) = tokens.next().and_then(|token| token.parse::<f32>().ok()) {
                        let roughness = (1.0 - (exponent / 1000.0).clamp(0.0, 1.0)).sqrt();
                        let prop = make_float_property("roughness", SEMANTIC_ROUGHNESS, roughness);
                        runtime::send(material, "setProperty:", &[prop]);
                        counted::release(prop);
                    }
                }
            }
            _ => {}
        }
    }
}

// ----- PLY parser (ASCII and binary little-endian) -----
