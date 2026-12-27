//! ModelIO 3D file readers and writers for Wavefront `.obj`, `.ply`, `.stl`, and Pixar `.usda`.
//!
//! Used by `super::{asset, objects}` to load geometry and materials into `MDLMesh` objects and to
//! export `MDLAsset` scenes to `.obj`, `.ply`, `.stl`, or `.usda`. Uses `super::{materials, mesh}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::counted`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: extension checks, `load_meshes_from_file`, Wavefront `.obj`/`.mtl` parser,
//! `.ply` (ASCII and binary little-endian) parser, `.stl` (ASCII and binary) parser, `.usda` text
//! mesh parser, and asset exporters (`.obj`, `.stl`, `.ply`, `.usda`).

use std::collections::HashMap;
use std::path::Path;

use super::materials::{
    make_float3_property, make_float_property, make_material, SEMANTIC_BASE_COLOR, SEMANTIC_ROUGHNESS,
    SEMANTIC_SPECULAR,
};
use super::mesh::{
    build_standard_mesh, build_submesh_u32, read_mesh_attribute_vec4, read_mesh_positions, read_submesh_triangles,
    GEOMETRY_TYPE_TRIANGLES,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

mod wavefront;
use wavefront::*;
mod writers;
pub(crate) use writers::{export_asset_to_file, export_asset_to_usda};

/// Reports whether ModelIO supports importing files with `extension` (case-insensitive).
pub(crate) fn can_import_extension(extension: &str) -> bool {
    matches!(
        extension.trim_start_matches('.').to_ascii_lowercase().as_str(),
        "obj" | "ply" | "stl" | "usda" | "usd"
    )
}

/// Reports whether ModelIO supports exporting files with `extension` (case-insensitive).
pub(crate) fn can_export_extension(extension: &str) -> bool {
    matches!(
        extension.trim_start_matches('.').to_ascii_lowercase().as_str(),
        "obj" | "ply" | "stl" | "usda" | "usd"
    )
}

/// Loads one or more `+1` `MDLMesh` objects from `path`, repacking to `vertex_descriptor` if given.
pub(crate) fn load_meshes_from_file(path: &Path, vertex_descriptor: Id, allocator: Id) -> Result<Vec<Id>, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let meshes = match extension.as_str() {
        "obj" => parse_wavefront(path, &String::from_utf8_lossy(&bytes), allocator),
        "ply" => parse_ply(&bytes, allocator),
        "stl" => parse_stl(&bytes, allocator),
        // A `.usd` file can also hold USD's binary form, which is not read.
        "usd" if bytes.starts_with(b"PXR-USDC") => return Err("Binary USD files are not supported".to_string()),
        "usda" | "usd" => parse_usda(&String::from_utf8_lossy(&bytes), allocator),
        _ => return Err(format!("Unsupported ModelIO file extension: {extension}")),
    }?;
    if vertex_descriptor != 0 {
        for &mesh in &meshes {
            runtime::send(mesh, "setVertexDescriptor:", &[vertex_descriptor]);
        }
    }
    Ok(meshes)
}

// ----- Wavefront OBJ + MTL -----

fn parse_ply(bytes: &[u8], allocator: Id) -> Result<Vec<Id>, String> {
    let Some(header_end) = find_subsequence(bytes, b"end_header\n")
        .map(|position| position + 11)
        .or_else(|| find_subsequence(bytes, b"end_header\r\n").map(|position| position + 12))
    else {
        return Err("Invalid PLY header".to_string());
    };
    let header = String::from_utf8_lossy(&bytes[..header_end]);
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum PlyFormat {
        Ascii,
        BinaryLittle,
        BinaryBig,
    }
    let mut format: Option<PlyFormat> = None;
    let mut vertex_count = 0usize;
    let mut face_count = 0usize;
    let mut section = "";
    let mut vertex_properties: Vec<(String, String)> = Vec::new();
    let mut face_count_kind = String::from("uchar");
    let mut face_index_kind = String::from("int");
    for line in header.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        match tokens.as_slice() {
            ["format", "ascii", ..] => format = Some(PlyFormat::Ascii),
            ["format", "binary_little_endian", ..] => format = Some(PlyFormat::BinaryLittle),
            ["format", "binary_big_endian", ..] => format = Some(PlyFormat::BinaryBig),
            ["element", "vertex", count] => {
                vertex_count = count.parse().map_err(|_| "Invalid PLY vertex count".to_string())?;
                section = "vertex";
            }
            ["element", "face", count] => {
                face_count = count.parse().map_err(|_| "Invalid PLY face count".to_string())?;
                section = "face";
            }
            ["element", ..] => section = "",
            ["property", "list", count_kind, index_kind, ..] if section == "face" => {
                face_count_kind = (*count_kind).to_string();
                face_index_kind = (*index_kind).to_string();
            }
            ["property", kind, name] if section == "vertex" => {
                vertex_properties.push(((*kind).to_string(), (*name).to_string()));
            }
            _ => {}
        }
    }
    let format = format.ok_or_else(|| "Unsupported PLY format".to_string())?;
    let payload_len = bytes.len().saturating_sub(header_end);
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut texcoords = Vec::new();
    let mut indices = Vec::new();
    match format {
        PlyFormat::BinaryLittle | PlyFormat::BinaryBig => {
            let big_endian = format == PlyFormat::BinaryBig;
            let bytes_per_vertex: usize = vertex_properties
                .iter()
                .try_fold(0usize, |acc, (kind, _)| acc.checked_add(ply_scalar_size(kind)))
                .ok_or_else(|| "PLY vertex stride overflow".to_string())?;
            if vertex_count > 0 && bytes_per_vertex == 0 {
                return Err("PLY binary vertex has no properties".to_string());
            }
            let vertex_bytes = vertex_count
                .checked_mul(bytes_per_vertex)
                .ok_or_else(|| "PLY vertex count overflow".to_string())?;
            if vertex_bytes > payload_len {
                return Err("Truncated PLY binary vertex data".to_string());
            }
            let face_count_size = ply_scalar_size(&face_count_kind);
            if face_count > payload_len.saturating_sub(vertex_bytes) / face_count_size.max(1) {
                return Err("Truncated PLY binary face data".to_string());
            }
            positions.reserve(vertex_count);
            normals.reserve(vertex_count);
            texcoords.reserve(vertex_count);
            let mut cursor = header_end;
            for _ in 0..vertex_count {
                let mut position = [0.0f32; 3];
                let mut norm = [0.0f32, 1.0, 0.0];
                let mut uv = [0.0f32; 2];
                for (kind, name) in &vertex_properties {
                    let value = read_ply_scalar(bytes, &mut cursor, kind, big_endian)?;
                    match name.as_str() {
                        "x" => position[0] = value,
                        "y" => position[1] = value,
                        "z" => position[2] = value,
                        "nx" => norm[0] = value,
                        "ny" => norm[1] = value,
                        "nz" => norm[2] = value,
                        "s" | "u" => uv[0] = value,
                        "t" | "v" => uv[1] = value,
                        _ => {}
                    }
                }
                positions.push(position);
                normals.push(norm);
                texcoords.push(uv);
            }
            let index_size = ply_scalar_size(&face_index_kind);
            for _ in 0..face_count {
                let corners = read_ply_uint(bytes, &mut cursor, &face_count_kind, big_endian)?;
                let needed = corners
                    .checked_mul(index_size)
                    .ok_or_else(|| "PLY face corner count overflow".to_string())?;
                if cursor.checked_add(needed).is_none_or(|end| end > bytes.len()) {
                    return Err("Truncated PLY binary face record".to_string());
                }
                let mut face = Vec::with_capacity(corners);
                for _ in 0..corners {
                    let index = read_ply_uint(bytes, &mut cursor, &face_index_kind, big_endian)?;
                    face.push(index as u32);
                }
                for step in 1..face.len().saturating_sub(1) {
                    indices.extend_from_slice(&[face[0], face[step], face[step + 1]]);
                }
            }
        }
        PlyFormat::Ascii => {
            // Each ASCII record needs at least one line (2 bytes minimum with newline).
            let max_lines = payload_len.div_ceil(2);
            if vertex_count > max_lines || face_count > max_lines {
                return Err("Truncated PLY ASCII data".to_string());
            }
            let body = String::from_utf8_lossy(&bytes[header_end..]);
            let mut lines = body.lines().filter(|line| !line.trim().is_empty());
            positions.reserve(vertex_count);
            normals.reserve(vertex_count);
            texcoords.reserve(vertex_count);
            for _ in 0..vertex_count {
                let Some(line) = lines.next() else {
                    return Err("Truncated PLY ASCII vertex data".to_string());
                };
                let values: Vec<f32> = line.split_whitespace().filter_map(|token| token.parse().ok()).collect();
                let mut position = [0.0f32; 3];
                let mut norm = [0.0f32, 1.0, 0.0];
                let mut uv = [0.0f32; 2];
                for (slot, (_, name)) in vertex_properties.iter().enumerate() {
                    let value = values.get(slot).copied().unwrap_or(0.0);
                    match name.as_str() {
                        "x" => position[0] = value,
                        "y" => position[1] = value,
                        "z" => position[2] = value,
                        "nx" => norm[0] = value,
                        "ny" => norm[1] = value,
                        "nz" => norm[2] = value,
                        "s" | "u" => uv[0] = value,
                        "t" | "v" => uv[1] = value,
                        _ => {}
                    }
                }
                positions.push(position);
                normals.push(norm);
                texcoords.push(uv);
            }
            for _ in 0..face_count {
                let Some(line) = lines.next() else {
                    return Err("Truncated PLY ASCII face data".to_string());
                };
                let numbers: Vec<u32> = line.split_whitespace().filter_map(|token| token.parse().ok()).collect();
                if let Some((&count, rest)) = numbers.split_first() {
                    let corners = count as usize;
                    if corners > rest.len() {
                        return Err("Truncated PLY ASCII face record".to_string());
                    }
                    for step in 1..corners.saturating_sub(1) {
                        indices.extend_from_slice(&[rest[0], rest[step], rest[step + 1]]);
                    }
                }
            }
        }
    }
    Ok(vec![build_standard_mesh(
        &positions,
        &normals,
        &texcoords,
        &indices,
        GEOMETRY_TYPE_TRIANGLES,
        0,
        allocator,
    )])
}

fn ply_scalar_size(kind: &str) -> usize {
    match kind {
        "uchar" | "uint8" | "char" | "int8" => 1,
        "ushort" | "uint16" | "short" | "int16" => 2,
        "double" | "float64" => 8,
        _ => 4,
    }
}

fn read_ply_scalar(bytes: &[u8], cursor: &mut usize, kind: &str, big_endian: bool) -> Result<f32, String> {
    let size = ply_scalar_size(kind);
    let end = cursor
        .checked_add(size)
        .filter(|&end| end <= bytes.len())
        .ok_or_else(|| "Truncated PLY binary scalar".to_string())?;
    let slice = &bytes[*cursor..end];
    *cursor = end;
    Ok(match kind {
        "float" | "float32" => {
            let raw = [slice[0], slice[1], slice[2], slice[3]];
            if big_endian {
                f32::from_be_bytes(raw)
            } else {
                f32::from_le_bytes(raw)
            }
        }
        "double" | "float64" => {
            let raw: [u8; 8] = slice.try_into().unwrap();
            (if big_endian {
                f64::from_be_bytes(raw)
            } else {
                f64::from_le_bytes(raw)
            }) as f32
        }
        "uchar" | "uint8" => f32::from(slice[0]),
        "char" | "int8" => f32::from(slice[0] as i8),
        "ushort" | "uint16" => {
            let raw = [slice[0], slice[1]];
            f32::from(if big_endian {
                u16::from_be_bytes(raw)
            } else {
                u16::from_le_bytes(raw)
            })
        }
        "short" | "int16" => {
            let raw = [slice[0], slice[1]];
            f32::from(if big_endian {
                i16::from_be_bytes(raw)
            } else {
                i16::from_le_bytes(raw)
            })
        }
        "uint" | "uint32" => {
            let raw = [slice[0], slice[1], slice[2], slice[3]];
            (if big_endian {
                u32::from_be_bytes(raw)
            } else {
                u32::from_le_bytes(raw)
            }) as f32
        }
        _ => {
            let raw = [slice[0], slice[1], slice[2], slice[3]];
            (if big_endian {
                i32::from_be_bytes(raw)
            } else {
                i32::from_le_bytes(raw)
            }) as f32
        }
    })
}

fn read_ply_uint(bytes: &[u8], cursor: &mut usize, kind: &str, big_endian: bool) -> Result<usize, String> {
    let size = ply_scalar_size(kind);
    let end = cursor
        .checked_add(size)
        .filter(|&end| end <= bytes.len())
        .ok_or_else(|| "Truncated PLY binary index".to_string())?;
    let slice = &bytes[*cursor..end];
    *cursor = end;
    let value = match kind {
        "uchar" | "uint8" | "char" | "int8" => usize::from(slice[0]),
        "ushort" | "uint16" | "short" | "int16" => {
            let raw = [slice[0], slice[1]];
            usize::from(if big_endian {
                u16::from_be_bytes(raw)
            } else {
                u16::from_le_bytes(raw)
            })
        }
        _ => {
            let raw = [slice[0], slice[1], slice[2], slice[3]];
            (if big_endian {
                u32::from_be_bytes(raw)
            } else {
                u32::from_le_bytes(raw)
            }) as usize
        }
    };
    Ok(value)
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

// ----- STL parser (ASCII and binary) -----

fn parse_stl(bytes: &[u8], allocator: Id) -> Result<Vec<Id>, String> {
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut indices = Vec::new();
    let is_binary = bytes.len() >= 84 && {
        let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        84 + count * 50 == bytes.len()
    };
    if is_binary {
        let count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        for face in 0..count {
            let base = 84 + face * 50;
            let read_vec3 = |offset: usize| {
                [
                    f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()),
                    f32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()),
                    f32::from_le_bytes(bytes[offset + 8..offset + 12].try_into().unwrap()),
                ]
            };
            let normal = read_vec3(base);
            let start = positions.len() as u32;
            positions.push(read_vec3(base + 12));
            positions.push(read_vec3(base + 24));
            positions.push(read_vec3(base + 36));
            normals.extend_from_slice(&[normal, normal, normal]);
            indices.extend_from_slice(&[start, start + 1, start + 2]);
        }
    } else {
        let text = String::from_utf8_lossy(bytes);
        let mut current_normal = [0.0f32, 1.0, 0.0];
        let mut face_points: Vec<[f32; 3]> = Vec::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("facet normal") {
                let coords: Vec<f32> = rest.split_whitespace().filter_map(|token| token.parse().ok()).collect();
                if coords.len() >= 3 {
                    current_normal = [coords[0], coords[1], coords[2]];
                }
                face_points.clear();
            } else if let Some(rest) = trimmed.strip_prefix("vertex") {
                let coords: Vec<f32> = rest.split_whitespace().filter_map(|token| token.parse().ok()).collect();
                if coords.len() >= 3 {
                    face_points.push([coords[0], coords[1], coords[2]]);
                }
            } else if trimmed.starts_with("endfacet") && face_points.len() >= 3 {
                let start = positions.len() as u32;
                for &point in face_points.iter().take(3) {
                    positions.push(point);
                    normals.push(current_normal);
                }
                indices.extend_from_slice(&[start, start + 1, start + 2]);
            }
        }
    }
    let texcoords = vec![[0.0, 0.0]; positions.len()];
    Ok(vec![build_standard_mesh(
        &positions,
        &normals,
        &texcoords,
        &indices,
        GEOMETRY_TYPE_TRIANGLES,
        0,
        allocator,
    )])
}

// ----- Pixar USDA text parser -----

fn parse_usda(text: &str, allocator: Id) -> Result<Vec<Id>, String> {
    let mut meshes = Vec::new();
    let mut cursor = 0;
    while let Some(found) = text[cursor..].find("def Mesh") {
        let start = cursor + found;
        let Some(open_brace) = text[start..].find('{') else {
            for mesh in meshes {
                counted::release(mesh);
            }
            return Err("Missing opening brace in USDA mesh".to_string());
        };
        let body_start = start + open_brace + 1;
        let mut depth = 1usize;
        let mut end = body_start;
        for (offset, character) in text[body_start..].char_indices() {
            match character {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = body_start + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        if depth != 0 {
            for mesh in meshes {
                counted::release(mesh);
            }
            return Err("Unclosed USDA mesh block".to_string());
        }
        let header = &text[start..start + open_brace];
        let mesh_name = header.split('"').nth(1).unwrap_or("Mesh").to_string();
        let block = &text[body_start..end];
        let positions = extract_usda_vec3_array(block, "points");
        let face_counts = extract_usda_u32_array(block, "faceVertexCounts");
        let face_indices = extract_usda_u32_array(block, "faceVertexIndices");
        let normals = extract_usda_vec3_array(block, "normals");
        let mut indices = Vec::new();
        let mut offset = 0usize;
        for count in face_counts {
            let corners = count as usize;
            if offset + corners <= face_indices.len() && corners >= 3 {
                for step in 1..(corners - 1) {
                    indices.push(face_indices[offset]);
                    indices.push(face_indices[offset + step]);
                    indices.push(face_indices[offset + step + 1]);
                }
            }
            offset += corners;
        }
        if !positions.is_empty() {
            let texcoords = vec![[0.0, 0.0]; positions.len()];
            let built = build_standard_mesh(
                &positions,
                &normals,
                &texcoords,
                &indices,
                GEOMETRY_TYPE_TRIANGLES,
                0,
                allocator,
            );
            let name_object = string::make(&mesh_name);
            runtime::send(built, "setName:", &[name_object]);
            counted::release(name_object);
            if normals.is_empty() {
                let normal_name = string::make("normal");
                runtime::send(
                    built,
                    "addNormalsWithAttributeNamed:creaseThreshold:",
                    &[normal_name, 0],
                );
                counted::release(normal_name);
            }
            meshes.push(built);
        }
        cursor = end + 1;
    }
    Ok(meshes)
}

fn extract_usda_bracket<'a>(block: &'a str, field: &str) -> Option<&'a str> {
    let field_at = block.find(field)?;
    let equals_at = block[field_at..].find('=')?;
    let open = block[field_at + equals_at..].find('[')?;
    let start = field_at + equals_at + open + 1;
    let close = block[start..].find(']')?;
    Some(&block[start..start + close])
}

fn extract_usda_u32_array(block: &str, field: &str) -> Vec<u32> {
    let Some(content) = extract_usda_bracket(block, field) else {
        return Vec::new();
    };
    content
        .split(|character: char| character == ',' || character.is_whitespace())
        .filter_map(|token| token.parse::<u32>().ok())
        .collect()
}

fn extract_usda_vec3_array(block: &str, field: &str) -> Vec<[f32; 3]> {
    let Some(content) = extract_usda_bracket(block, field) else {
        return Vec::new();
    };
    let mut output = Vec::new();
    let mut rest = content;
    while let Some(open) = rest.find('(') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(')') else { break };
        let numbers: Vec<f32> = after[..close]
            .split(',')
            .filter_map(|part| part.trim().parse::<f32>().ok())
            .collect();
        if numbers.len() >= 3 {
            output.push([numbers[0], numbers[1], numbers[2]]);
        }
        rest = &after[close + 1..];
    }
    output
}

// ----- Exporters -----
