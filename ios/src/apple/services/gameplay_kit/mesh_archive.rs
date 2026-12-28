//! Validated `NSSecureCoding` archiving and unarchiving for `GKMeshGraph`.
//!
//! Used by `super::mesh_graph` so archived mesh graphs preserve custom `GKGraphNode2D` subclasses,
//! encoded properties, bounds, obstacles, and connections while rejecting damaged triangle data.
//! Uses `super::{graph_nodes, graphs, mesh_graph, triangulation}`, `core_data`, `shared`, and `runtime`.
//!
//! Main parts, in order: archive constants, `MeshSnapshot`, Objective-C coder read/write, and
//! validated binary encoding and decoding.

use rustc_hash::{FxHashMap, FxHashSet};

use super::graph_nodes::{connect, without_node_link_archiving, NODES};
use super::graphs::{add_nodes, nodes_of};
use super::mesh_graph::{replace_state, snapshot_obstacle_polygons, snapshot_state, MeshStateSnapshot, OBSTACLES_KEY};
use super::triangulation::orient;
use super::{allocated, handed_over, is_kind, keep_list};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};

const ARCHIVE_MAGIC: [u8; 4] = *b"GKMG";
const ARCHIVE_VERSION: u32 = 2;
const ARCHIVE_STATE_KEY: &str = "gkMeshGraphState";
const ARCHIVE_NODES_KEY: &str = "_nodes";

/// Owned metadata snapshot of a `GKMeshGraph` paired with coder-archived node objects.
pub(super) struct MeshSnapshot {
    pub(super) buffer_radius: f32,
    pub(super) min_coordinate: [f32; 2],
    pub(super) max_coordinate: [f32; 2],
    pub(super) triangulation_mode: usize,
    pub(super) class_name: String,
    pub(super) obstacles: Vec<Vec<[f32; 2]>>,
    pub(super) triangles: Vec<[[f32; 2]; 3]>,
    pub(super) node_count: usize,
    pub(super) adjacency: Vec<Vec<usize>>,
    pub(super) triangle_nodes: Vec<Vec<usize>>,
}

/// Encodes `this` into `coder`, archiving the real node objects plus validated mesh state.
pub(super) fn encode_mesh_to_coder(this: Id, coder: Id) {
    let state = snapshot_state(this);
    let class_name = if state.node_class != 0 {
        runtime::lock().class_name(state.node_class)
    } else {
        String::new()
    };
    let obstacles = snapshot_obstacle_polygons(this);
    let all_nodes = nodes_of(this);
    let node_index: FxHashMap<Id, usize> = all_nodes
        .iter()
        .enumerate()
        .map(|(index, &node)| (node, index))
        .collect();
    let adjacency: Vec<Vec<usize>> = all_nodes
        .iter()
        .map(|&node| {
            NODES.with(node, |entry| {
                entry
                    .to
                    .iter()
                    .filter_map(|target| node_index.get(target).copied())
                    .collect()
            })
        })
        .collect();
    let mapped_groups: Vec<Vec<usize>> = state
        .triangle_nodes
        .iter()
        .map(|local| local.iter().filter_map(|node| node_index.get(node).copied()).collect())
        .collect();
    let bytes = encode_snapshot(&MeshSnapshot {
        buffer_radius: state.buffer_radius,
        min_coordinate: state.min_coordinate,
        max_coordinate: state.max_coordinate,
        triangulation_mode: state.triangulation_mode,
        class_name,
        obstacles,
        triangles: state.triangles,
        node_count: all_nodes.len(),
        adjacency,
        triangle_nodes: mapped_groups,
    });
    let state_key = counted::autorelease(string::make(ARCHIVE_STATE_KEY));
    let blob = handed_over(data::make(&bytes));
    runtime::send(coder, "encodeObject:forKey:", &[blob, state_key]);

    let nodes_key = counted::autorelease(string::make(ARCHIVE_NODES_KEY));
    let nodes_array = handed_over(collections::array_from(&all_nodes));
    without_node_link_archiving(|| {
        runtime::send(coder, "encodeObject:forKey:", &[nodes_array, nodes_key]);
    });
}

/// Decodes a saved `GKMeshGraph` from `coder`, returning `None` if state data is present and corrupt.
pub(super) fn decode_mesh_from_coder(this: Id, coder: Id) -> Option<bool> {
    let state_key = counted::autorelease(string::make(ARCHIVE_STATE_KEY));
    if runtime::send(coder, "containsValueForKey:", &[state_key]) & 0xFF == 0 {
        return Some(false);
    }
    let stored = runtime::send(
        coder,
        "decodeObjectOfClass:forKey:",
        &[runtime::class_named("NSData"), state_key],
    );
    if stored == 0 {
        return None;
    }
    let snapshot = decode_snapshot(&data::bytes(stored))?;
    let resolved = if snapshot.class_name.is_empty() {
        0
    } else {
        runtime::class_named(&snapshot.class_name)
    };
    let plain_class = runtime::class_named("GKGraphNode2D");
    // The file names this class itself, so only a real node class may widen what is unpacked.
    let effective_class = if resolved != 0 && runtime::lock().is_subclass(resolved, plain_class) {
        resolved
    } else {
        plain_class
    };

    let decoded_nodes = decode_node_array(coder, effective_class)?;
    if decoded_nodes.len() != snapshot.node_count {
        return None;
    }
    if decoded_nodes.iter().any(|&node| !is_kind(node, "GKGraphNode")) {
        return None;
    }

    let obstacle_class = runtime::class_named("GKPolygonObstacle");
    let obstacle_ids: Vec<Id> = snapshot
        .obstacles
        .iter()
        .map(|vertices| {
            runtime::send(
                allocated(obstacle_class),
                "initWithPoints:count:",
                &[vertices.as_ptr() as usize, vertices.len()],
            )
        })
        .filter(|&obstacle| obstacle != 0)
        .collect();
    keep_list(this, OBSTACLES_KEY, &obstacle_ids);
    obstacle_ids.into_iter().for_each(counted::release);

    for (index, targets) in snapshot.adjacency.iter().enumerate() {
        for &target in targets {
            connect(decoded_nodes[index], decoded_nodes[target]);
        }
    }
    add_nodes(this, &decoded_nodes);

    let triangle_nodes: Vec<Vec<Id>> = snapshot
        .triangle_nodes
        .into_iter()
        .map(|items| items.into_iter().map(|index| decoded_nodes[index]).collect())
        .collect();
    replace_state(
        this,
        MeshStateSnapshot {
            buffer_radius: snapshot.buffer_radius,
            min_coordinate: snapshot.min_coordinate,
            max_coordinate: snapshot.max_coordinate,
            triangulation_mode: snapshot.triangulation_mode,
            node_class: effective_class,
            triangles: snapshot.triangles,
            triangle_nodes,
        },
    );
    Some(true)
}

fn decode_node_array(coder: Id, node_class: Class) -> Option<Vec<Id>> {
    let mut allowed: Vec<Class> = Vec::new();
    let mut seen: FxHashSet<Class> = FxHashSet::default();
    for class_name in ["NSArray", "NSMutableArray", "GKGraphNode", "GKGraphNode2D"] {
        let found = runtime::class_named(class_name);
        if found != 0 && seen.insert(found) {
            allowed.push(found);
        }
    }
    if node_class != 0 && seen.insert(node_class) {
        allowed.push(node_class);
    }
    let inherited = runtime::send(coder, "allowedClasses", &[]);
    if inherited != 0 {
        let inherited_items = collections::array_items(runtime::send(inherited, "allObjects", &[]));
        for class in inherited_items {
            if class != 0 && seen.insert(class) {
                allowed.push(class);
            }
        }
    }
    let class_array = handed_over(collections::array_from(&allowed));
    let class_set = runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[class_array]);
    let nodes_key = counted::autorelease(string::make(ARCHIVE_NODES_KEY));
    let decoded = runtime::send(coder, "decodeObjectOfClasses:forKey:", &[class_set, nodes_key]);
    if decoded == 0 {
        return None;
    }
    Some(collections::array_items(decoded))
}

// ----- Binary encoding and validated decoding -----

/// Encodes `snapshot` into a versioned little-endian byte buffer.
pub(super) fn encode_snapshot(snapshot: &MeshSnapshot) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&ARCHIVE_MAGIC);
    push_u32(&mut bytes, ARCHIVE_VERSION);
    bytes.extend_from_slice(&snapshot.buffer_radius.to_le_bytes());
    push_point(&mut bytes, snapshot.min_coordinate);
    push_point(&mut bytes, snapshot.max_coordinate);
    bytes.extend_from_slice(&(snapshot.triangulation_mode as u64).to_le_bytes());
    push_u32(&mut bytes, snapshot.class_name.len() as u32);
    bytes.extend_from_slice(snapshot.class_name.as_bytes());
    push_u32(&mut bytes, snapshot.obstacles.len() as u32);
    for polygon in &snapshot.obstacles {
        push_u32(&mut bytes, polygon.len() as u32);
        polygon.iter().for_each(|&vertex| push_point(&mut bytes, vertex));
    }
    push_u32(&mut bytes, snapshot.triangles.len() as u32);
    for triangle in &snapshot.triangles {
        triangle.iter().for_each(|&corner| push_point(&mut bytes, corner));
    }
    push_u32(&mut bytes, snapshot.node_count as u32);
    for outgoing in &snapshot.adjacency {
        push_indices(&mut bytes, outgoing);
    }
    push_u32(&mut bytes, snapshot.triangle_nodes.len() as u32);
    for group in &snapshot.triangle_nodes {
        push_indices(&mut bytes, group);
    }
    bytes
}

/// Decodes and validates a snapshot from `bytes`, returning `None` if corrupt or degenerate.
pub(super) fn decode_snapshot(bytes: &[u8]) -> Option<MeshSnapshot> {
    if bytes.len() < 8 || bytes[0..4] != ARCHIVE_MAGIC {
        return None;
    }
    let mut offset = 4usize;
    if read_u32(bytes, &mut offset)? != ARCHIVE_VERSION {
        return None;
    }
    let buffer_radius = read_finite_f32(bytes, &mut offset)?;
    let min_coordinate = read_finite_point(bytes, &mut offset)?;
    let max_coordinate = read_finite_point(bytes, &mut offset)?;
    let mode_low = read_u32(bytes, &mut offset)? as u64;
    let mode_high = read_u32(bytes, &mut offset)? as u64;
    let triangulation_mode = (mode_low | (mode_high << 32)) as usize;
    let name_length = read_u32(bytes, &mut offset)? as usize;
    let class_name = std::str::from_utf8(bytes.get(offset..offset.checked_add(name_length)?)?)
        .ok()?
        .to_string();
    offset += name_length;

    let obstacle_count = read_bounded_count(bytes, &mut offset, 4)?;
    let obstacles: Vec<Vec<[f32; 2]>> = (0..obstacle_count)
        .map(|_| read_finite_points(bytes, &mut offset))
        .collect::<Option<_>>()?;

    let triangle_count = read_bounded_count(bytes, &mut offset, 24)?;
    let mut triangles = Vec::with_capacity(triangle_count);
    for _ in 0..triangle_count {
        let corner0 = read_finite_point(bytes, &mut offset)?;
        let corner1 = read_finite_point(bytes, &mut offset)?;
        let corner2 = read_finite_point(bytes, &mut offset)?;
        if !triangle_is_valid(corner0, corner1, corner2) {
            return None;
        }
        triangles.push([corner0, corner1, corner2]);
    }

    let node_count = read_bounded_count(bytes, &mut offset, 4)?;
    let adjacency: Vec<Vec<usize>> = (0..node_count)
        .map(|_| read_bounded_indices(bytes, &mut offset, node_count))
        .collect::<Option<_>>()?;
    let group_count = read_bounded_count(bytes, &mut offset, 4)?;
    if group_count != triangles.len() {
        return None;
    }
    let triangle_nodes: Vec<Vec<usize>> = (0..group_count)
        .map(|_| read_bounded_indices(bytes, &mut offset, node_count))
        .collect::<Option<_>>()?;
    if offset != bytes.len() {
        return None;
    }

    Some(MeshSnapshot {
        buffer_radius,
        min_coordinate,
        max_coordinate,
        triangulation_mode,
        class_name,
        obstacles,
        triangles,
        node_count,
        adjacency,
        triangle_nodes,
    })
}

fn triangle_is_valid(first: [f32; 2], second: [f32; 2], third: [f32; 2]) -> bool {
    if first == second || second == third || third == first {
        return false;
    }
    let twice_area = orient(
        [first[0] as f64, first[1] as f64],
        [second[0] as f64, second[1] as f64],
        [third[0] as f64, third[1] as f64],
    );
    twice_area.is_finite() && twice_area > 0.0
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_point(bytes: &mut Vec<u8>, point: [f32; 2]) {
    bytes.extend_from_slice(&point[0].to_le_bytes());
    bytes.extend_from_slice(&point[1].to_le_bytes());
}

fn push_indices(bytes: &mut Vec<u8>, items: &[usize]) {
    push_u32(bytes, items.len() as u32);
    for &item in items {
        push_u32(bytes, item as u32);
    }
}

fn read_u32(bytes: &[u8], offset: &mut usize) -> Option<u32> {
    let slice = bytes.get(*offset..(*offset).checked_add(4)?)?;
    *offset += 4;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn read_bounded_count(bytes: &[u8], offset: &mut usize, min_bytes_per_item: usize) -> Option<usize> {
    let count = read_u32(bytes, offset)? as usize;
    let remaining = bytes.len().saturating_sub(*offset);
    (count <= remaining / min_bytes_per_item.max(1)).then_some(count)
}

fn read_finite_f32(bytes: &[u8], offset: &mut usize) -> Option<f32> {
    let value = f32::from_bits(read_u32(bytes, offset)?);
    value.is_finite().then_some(value)
}

fn read_finite_point(bytes: &[u8], offset: &mut usize) -> Option<[f32; 2]> {
    Some([read_finite_f32(bytes, offset)?, read_finite_f32(bytes, offset)?])
}

fn read_finite_points(bytes: &[u8], offset: &mut usize) -> Option<Vec<[f32; 2]>> {
    let count = read_bounded_count(bytes, offset, 8)?;
    (0..count).map(|_| read_finite_point(bytes, offset)).collect()
}

fn read_bounded_indices(bytes: &[u8], offset: &mut usize, limit: usize) -> Option<Vec<usize>> {
    let count = read_bounded_count(bytes, offset, 4)?;
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        let index = read_u32(bytes, offset)? as usize;
        if index >= limit {
            return None;
        }
        items.push(index);
    }
    Some(items)
}
