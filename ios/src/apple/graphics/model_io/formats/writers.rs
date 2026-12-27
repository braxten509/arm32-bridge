//! Writing an asset as `.obj`, `.stl`, `.ply` or `.usda`.
//!
//! Used by `super` (`formats`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

/// Exports an `MDLAsset` to `.obj`, `.stl`, `.ply`, or `.usda` based on file extension.
pub(crate) fn export_asset_to_file(asset: Id, path: &Path) -> Result<(), String> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let text = match extension.as_str() {
        "obj" => export_asset_to_wavefront(asset),
        "stl" => export_asset_to_stl(asset),
        "ply" => export_asset_to_ply(asset),
        "usda" | "usd" => export_asset_to_usda(asset),
        _ => return Err(format!("Unsupported export extension: {extension}")),
    };
    std::fs::write(path, text).map_err(|error| format!("Write failed for {}: {error}", path.display()))
}

pub(super) fn collect_asset_meshes(asset: Id) -> Vec<Id> {
    let mesh_class = runtime::class_named("MDLMesh");
    let array = runtime::send(asset, "childObjectsOfClass:", &[mesh_class]);
    collections::array_items(array)
}

pub(super) fn export_asset_to_wavefront(asset: Id) -> String {
    let mut output = String::from("# Exported by Game Bridge ModelIO\n");
    let mut vertex_offset = 1u32;
    for (mesh_index, mesh) in collect_asset_meshes(asset).into_iter().enumerate() {
        let name = string::get(runtime::send(mesh, "name", &[]));
        output.push_str(&format!(
            "o {}\n",
            if name.is_empty() {
                format!("mesh_{mesh_index}")
            } else {
                name
            }
        ));
        let positions = read_mesh_positions(mesh);
        let normals = read_mesh_attribute_vec4(mesh, "normal");
        for point in &positions {
            output.push_str(&format!("v {} {} {}\n", point[0], point[1], point[2]));
        }
        for normal in &normals {
            output.push_str(&format!("vn {} {} {}\n", normal[0], normal[1], normal[2]));
        }
        for submesh in collections::array_items(runtime::send(mesh, "submeshes", &[])) {
            for [first, second, third] in read_submesh_triangles(submesh) {
                let i0 = first + vertex_offset;
                let i1 = second + vertex_offset;
                let i2 = third + vertex_offset;
                if normals.len() == positions.len() {
                    output.push_str(&format!("f {i0}//{i0} {i1}//{i1} {i2}//{i2}\n"));
                } else {
                    output.push_str(&format!("f {i0} {i1} {i2}\n"));
                }
            }
        }
        vertex_offset += positions.len() as u32;
    }
    output
}

pub(super) fn export_asset_to_stl(asset: Id) -> String {
    let mut output = String::from("solid model\n");
    for mesh in collect_asset_meshes(asset) {
        let positions = read_mesh_positions(mesh);
        for submesh in collections::array_items(runtime::send(mesh, "submeshes", &[])) {
            for [first, second, third] in read_submesh_triangles(submesh) {
                let (Some(&p0), Some(&p1), Some(&p2)) = (
                    positions.get(first as usize),
                    positions.get(second as usize),
                    positions.get(third as usize),
                ) else {
                    continue;
                };
                output.push_str("  facet normal 0 0 1\n    outer loop\n");
                output.push_str(&format!("      vertex {} {} {}\n", p0[0], p0[1], p0[2]));
                output.push_str(&format!("      vertex {} {} {}\n", p1[0], p1[1], p1[2]));
                output.push_str(&format!("      vertex {} {} {}\n", p2[0], p2[1], p2[2]));
                output.push_str("    endloop\n  endfacet\n");
            }
        }
    }
    output.push_str("endsolid model\n");
    output
}

pub(super) fn export_asset_to_ply(asset: Id) -> String {
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for mesh in collect_asset_meshes(asset) {
        let base = positions.len() as u32;
        positions.extend(read_mesh_positions(mesh));
        for submesh in collections::array_items(runtime::send(mesh, "submeshes", &[])) {
            for [first, second, third] in read_submesh_triangles(submesh) {
                triangles.push([first + base, second + base, third + base]);
            }
        }
    }
    let mut output = format!(
        "ply\nformat ascii 1.0\nelement vertex {}\nproperty float x\nproperty float y\nproperty float z\nelement face {}\nproperty list uchar int vertex_indices\nend_header\n",
        positions.len(),
        triangles.len()
    );
    for point in positions {
        output.push_str(&format!("{} {} {}\n", point[0], point[1], point[2]));
    }
    for [first, second, third] in triangles {
        output.push_str(&format!("3 {first} {second} {third}\n"));
    }
    output
}

/// Serializes an `MDLAsset` into Pixar ASCII USD (`.usda`).
pub(crate) fn export_asset_to_usda(asset: Id) -> String {
    let mut output = String::from("#usda 1.0\n(\n    upAxis = \"Y\"\n)\n\n");
    for (mesh_index, mesh) in collect_asset_meshes(asset).into_iter().enumerate() {
        let raw_name = string::get(runtime::send(mesh, "name", &[]));
        let safe_name = if raw_name.is_empty() {
            format!("Mesh_{mesh_index}")
        } else {
            raw_name.replace(|character: char| !character.is_ascii_alphanumeric(), "_")
        };
        let positions = read_mesh_positions(mesh);
        let mut triangles = Vec::new();
        for submesh in collections::array_items(runtime::send(mesh, "submeshes", &[])) {
            triangles.extend(read_submesh_triangles(submesh));
        }
        output.push_str(&format!("def Mesh \"{safe_name}\" {{\n"));
        let counts: Vec<&str> = vec!["3"; triangles.len()];
        output.push_str(&format!("    int[] faceVertexCounts = [{}]\n", counts.join(", ")));
        let indices: Vec<String> = triangles
            .iter()
            .flat_map(|tri| tri.iter().map(u32::to_string))
            .collect();
        output.push_str(&format!("    int[] faceVertexIndices = [{}]\n", indices.join(", ")));
        let points: Vec<String> = positions
            .iter()
            .map(|point| format!("({}, {}, {})", point[0], point[1], point[2]))
            .collect();
        output.push_str(&format!("    point3f[] points = [{}]\n", points.join(", ")));
        output.push_str("}\n");
    }
    output
}
