//! Baking ambient occlusion and light maps by casting rays against a mesh and the objects around it.
//!
//! Used by `MDLMesh`'s generating methods. Uses `super::mesh`, `super::lights_cameras` and the runtime.
//!
//! Main parts, in order: the triangles in world space, a box tree over them, what one point receives, and
//! shading a mesh's vertices or the pixels of a texture.

use super::lights_cameras::{light_for_baking, BakedLight};
use super::mesh::{mesh_submeshes, read_mesh_attribute_vec4, read_mesh_positions, read_submesh_triangles};
use super::{from_float4x4, Float4x4};
use crate::apple::core_data::collections;
use crate::apple::shared::properties::property_get;
use crate::apple::shared::vector_groups::ask_vectors;
use crate::apple_objects::runtime::{self, Id};

type Point = [f32; 3];
type Matrix = [[f32; 4]; 4];

/// `MDLLightType` values.
const AMBIENT: usize = 1;
const DIRECTIONAL: usize = 2;
const SPOT: usize = 3;
/// Triangles a leaf of the tree holds at most.
const LEAF: usize = 4;
/// The most pixels along one side of a baked texture.
const MOST_PIXELS: usize = 4096;
const WORKERS: usize = 6;
/// Turns between one ray and the next, in radians (the golden angle).
const TURN: f32 = 2.399_963;

fn plus(first: Point, second: Point) -> Point {
    [first[0] + second[0], first[1] + second[1], first[2] + second[2]]
}

fn minus(first: Point, second: Point) -> Point {
    [first[0] - second[0], first[1] - second[1], first[2] - second[2]]
}

fn times(first: Point, factor: f32) -> Point {
    [first[0] * factor, first[1] * factor, first[2] * factor]
}

fn dot(first: Point, second: Point) -> f32 {
    first[0] * second[0] + first[1] * second[1] + first[2] * second[2]
}

fn cross(first: Point, second: Point) -> Point {
    [
        first[1] * second[2] - first[2] * second[1],
        first[2] * second[0] - first[0] * second[2],
        first[0] * second[1] - first[1] * second[0],
    ]
}

fn unit(first: Point) -> Point {
    let length = dot(first, first).sqrt();
    if length > 1e-12 {
        times(first, 1.0 / length)
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// The matrix of an object's transform, or the identity.
fn matrix_of(object: Id) -> Matrix {
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let transform = property_get(object, "transform").unwrap_or(0) as Id;
    if transform == 0 {
        return identity;
    }
    let selector = runtime::sel("matrix");
    let Some(implementation) = runtime::imp_for(transform, selector) else {
        return identity;
    };
    // SAFETY: `matrix` takes the object and the selector and answers a `matrix_float4x4`.
    let columns = unsafe { ask_vectors(implementation, transform, selector, 0.0) };
    from_float4x4(Float4x4 { columns })
}

fn moved(matrix: &Matrix, point: Point, weight: f32) -> Point {
    let mut out = [0.0; 3];
    for (row, value) in out.iter_mut().enumerate() {
        *value =
            matrix[0][row] * point[0] + matrix[1][row] * point[1] + matrix[2][row] * point[2] + matrix[3][row] * weight;
    }
    out
}

/// A mesh's vertices and triangles in world space.
struct Shape {
    positions: Vec<Point>,
    normals: Vec<Point>,
    triangles: Vec<[usize; 3]>,
}

fn shape_of(mesh: Id) -> Shape {
    let matrix = matrix_of(mesh);
    let positions: Vec<Point> = read_mesh_positions(mesh)
        .into_iter()
        .map(|point| moved(&matrix, point, 1.0))
        .collect();
    let count = positions.len();
    let mut triangles = Vec::new();
    for submesh in collections::array_items(mesh_submeshes(mesh, 0)) {
        for corners in read_submesh_triangles(submesh) {
            let corners = corners.map(|corner| corner as usize);
            if corners.iter().all(|&corner| corner < count) {
                triangles.push(corners);
            }
        }
    }
    let given = read_mesh_attribute_vec4(mesh, "normal");
    let normals = if given.len() == count {
        given
            .iter()
            .map(|quad| unit(moved(&matrix, [quad[0], quad[1], quad[2]], 0.0)))
            .collect()
    } else {
        // Each vertex takes the faces around it, larger ones weighing more.
        let mut sums = vec![[0.0; 3]; count];
        for corners in &triangles {
            let [first, second, third] = corners.map(|corner| positions[corner]);
            let face = cross(minus(second, first), minus(third, first));
            for &corner in corners {
                sums[corner] = plus(sums[corner], face);
            }
        }
        sums.into_iter().map(unit).collect()
    };
    Shape {
        positions,
        normals,
        triangles,
    }
}

/// A box around some triangles, with two smaller boxes or a few triangles inside.
struct Node {
    low: Point,
    high: Point,
    /// The second child's place; the first follows the node. 0 for a leaf.
    second: usize,
    first: usize,
    count: usize,
}

struct Tree {
    nodes: Vec<Node>,
    triangles: Vec<[Point; 3]>,
}

impl Tree {
    fn new(mut triangles: Vec<[Point; 3]>) -> Tree {
        let mut nodes = Vec::new();
        let count = triangles.len();
        build(&mut nodes, &mut triangles, 0, count);
        Tree { nodes, triangles }
    }

    /// The distance to the nearest triangle hit nearer than `limit`.
    fn hit(&self, from: Point, toward: Point, limit: f32) -> Option<f32> {
        let mut nearest = limit;
        let mut found = false;
        let mut waiting = vec![0];
        while let Some(place) = waiting.pop() {
            let Some(node) = self.nodes.get(place) else {
                continue;
            };
            if !crosses_box(node, from, toward, nearest) {
                continue;
            }
            if node.second != 0 {
                waiting.push(place + 1);
                waiting.push(node.second);
                continue;
            }
            for triangle in &self.triangles[node.first..node.first + node.count] {
                if let Some(distance) = crosses_triangle(triangle, from, toward) {
                    if distance < nearest {
                        nearest = distance;
                        found = true;
                    }
                }
            }
        }
        found.then_some(nearest)
    }
}

fn build(nodes: &mut Vec<Node>, triangles: &mut [[Point; 3]], first: usize, count: usize) {
    let mut low = [f32::INFINITY; 3];
    let mut high = [f32::NEG_INFINITY; 3];
    for corner in triangles[first..first + count].iter().flatten() {
        for axis in 0..3 {
            low[axis] = low[axis].min(corner[axis]);
            high[axis] = high[axis].max(corner[axis]);
        }
    }
    let place = nodes.len();
    nodes.push(Node {
        low,
        high,
        second: 0,
        first,
        count,
    });
    if count <= LEAF {
        return;
    }
    let spans = minus(high, low);
    let axis = (1..3).fold(0, |best, axis| if spans[axis] > spans[best] { axis } else { best });
    let half = count / 2;
    triangles[first..first + count].select_nth_unstable_by(half, |one, other| {
        let middle = |triangle: &[Point; 3]| triangle[0][axis] + triangle[1][axis] + triangle[2][axis];
        middle(one).total_cmp(&middle(other))
    });
    build(nodes, triangles, first, half);
    nodes[place].second = nodes.len();
    build(nodes, triangles, first + half, count - half);
}

fn crosses_box(node: &Node, from: Point, toward: Point, limit: f32) -> bool {
    let (mut enter, mut leave) = (0.0f32, limit);
    for axis in 0..3 {
        let inverse = 1.0 / toward[axis];
        let near = (node.low[axis] - from[axis]) * inverse;
        let far = (node.high[axis] - from[axis]) * inverse;
        enter = enter.max(near.min(far));
        leave = leave.min(near.max(far));
    }
    enter <= leave
}

/// Möller and Trumbore's test; the distance along the ray, if it hits.
fn crosses_triangle(triangle: &[Point; 3], from: Point, toward: Point) -> Option<f32> {
    let [corner, second, third] = *triangle;
    let (edge, other) = (minus(second, corner), minus(third, corner));
    let across = cross(toward, other);
    let determinant = dot(edge, across);
    if determinant.abs() < 1e-12 {
        return None;
    }
    let inverse = 1.0 / determinant;
    let offset = minus(from, corner);
    let along_first = dot(offset, across) * inverse;
    let turned = cross(offset, edge);
    let along_second = dot(toward, turned) * inverse;
    let distance = dot(other, turned) * inverse;
    (along_first >= 0.0 && along_second >= 0.0 && along_first + along_second <= 1.0 && distance > 0.0)
        .then_some(distance)
}

/// What a surface point is shaded by.
pub(super) enum Shading {
    /// How open the point is, by this many rays; a far hit hides less, by the attenuation.
    Openness { rays: usize, attenuation: f32 },
    /// The light the point receives from these lights.
    Lights(Vec<Id>),
}

/// Light in the form the shading needs: where it is and where it points.
struct Source {
    light: BakedLight,
    place: Point,
    aim: Point,
}

struct Scene {
    tree: Tree,
    /// How far a ray starts off its surface.
    lift: f32,
    sources: Vec<Source>,
    rays: usize,
    attenuation: f32,
    lit: bool,
}

impl Scene {
    fn new(target: &Shape, mesh: Id, objects: Id, shading: &Shading) -> Scene {
        let corners = |shape: &Shape| {
            shape
                .triangles
                .iter()
                .map(|triangle| triangle.map(|corner| shape.positions[corner]))
                .collect::<Vec<_>>()
        };
        let mut triangles = corners(target);
        let mut others = if objects == 0 {
            Vec::new()
        } else {
            collections::array_items(objects)
        };
        others.retain(|&object| object != mesh && runtime::is_kind_of(object, runtime::class_named("MDLMesh")));
        for object in others {
            triangles.extend(corners(&shape_of(object)));
        }
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for point in &target.positions {
            for axis in 0..3 {
                low[axis] = low[axis].min(point[axis]);
                high[axis] = high[axis].max(point[axis]);
            }
        }
        let size = minus(high, low);
        let lift = (dot(size, size).sqrt() * 1e-4).max(1e-6);
        let (sources, rays, attenuation, lit) = match shading {
            Shading::Openness { rays, attenuation } => (Vec::new(), (*rays).clamp(1, 1024), *attenuation, false),
            Shading::Lights(lights) => {
                let sources = lights
                    .iter()
                    .map(|&light| {
                        let matrix = matrix_of(light);
                        Source {
                            light: light_for_baking(light),
                            place: moved(&matrix, [0.0; 3], 1.0),
                            aim: unit(moved(&matrix, [0.0, 0.0, -1.0], 0.0)),
                        }
                    })
                    .collect();
                (sources, 0, 0.0, true)
            }
        };
        Scene {
            tree: Tree::new(triangles),
            lift,
            sources,
            rays,
            attenuation,
            lit,
        }
    }

    fn shade(&self, point: Point, normal: Point) -> Point {
        let from = plus(point, times(normal, self.lift));
        if self.lit {
            return self.lit_by(from, normal);
        }
        let open = self.openness(from, normal);
        [open; 3]
    }

    fn openness(&self, from: Point, normal: Point) -> f32 {
        let helper = if normal[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let right = unit(cross(helper, normal));
        let ahead = cross(normal, right);
        let mut hidden = 0.0;
        for ray in 0..self.rays {
            // More rays near the normal, as a matte surface takes light.
            let share = (ray as f32 + 0.5) / self.rays as f32;
            let out = share.sqrt();
            let (sine, cosine) = (ray as f32 * TURN).sin_cos();
            let toward = plus(
                plus(times(right, out * cosine), times(ahead, out * sine)),
                times(normal, (1.0 - share).sqrt()),
            );
            if let Some(distance) = self.tree.hit(from, toward, f32::INFINITY) {
                hidden += 1.0 / (1.0 + self.attenuation.max(0.0) * distance);
            }
        }
        (1.0 - hidden / self.rays as f32).clamp(0.0, 1.0)
    }

    fn lit_by(&self, from: Point, normal: Point) -> Point {
        let mut total = [0.0; 3];
        for source in &self.sources {
            let light = &source.light;
            let strength = times(light.color, light.lumens / 1000.0);
            if light.kind == AMBIENT {
                total = plus(total, strength);
                continue;
            }
            let (toward, distance, mut share) = if light.kind == DIRECTIONAL {
                (times(source.aim, -1.0), f32::INFINITY, 1.0)
            } else {
                let away = minus(source.place, from);
                let distance = dot(away, away).sqrt();
                let span = light.attenuation_end - light.attenuation_start;
                let share = if span > 0.0 {
                    1.0 - ((distance - light.attenuation_start) / span).clamp(0.0, 1.0)
                } else {
                    1.0 / (1.0 + distance * distance)
                };
                (unit(away), distance, share)
            };
            if light.kind == SPOT {
                let inside = -dot(toward, source.aim);
                let outer = (light.outer_cone_angle.to_radians() / 2.0).cos();
                let inner = (light.inner_cone_angle.to_radians() / 2.0).cos();
                share *= ((inside - outer) / (inner - outer).max(1e-4)).clamp(0.0, 1.0);
            }
            share *= dot(normal, toward).max(0.0);
            if share > 0.0 && self.tree.hit(from, toward, distance).is_none() {
                total = plus(total, times(strength, share));
            }
        }
        total
    }

    /// Shades each point, on several cores.
    fn shade_all(&self, points: &[(Point, Point)]) -> Vec<Point> {
        let mut out = vec![[0.0; 3]; points.len()];
        let share = points.len().div_ceil(WORKERS).max(1);
        std::thread::scope(|scope| {
            for (points, out) in points.chunks(share).zip(out.chunks_mut(share)) {
                scope.spawn(move || {
                    for (&(point, normal), value) in points.iter().zip(out) {
                        *value = self.shade(point, normal);
                    }
                });
            }
        });
        out
    }
}

/// Each vertex's shade, as red, green, blue and alpha.
pub(super) fn vertex_colors(mesh: Id, objects: Id, shading: &Shading) -> Vec<[f32; 4]> {
    let shape = shape_of(mesh);
    let scene = Scene::new(&shape, mesh, objects, shading);
    let points: Vec<(Point, Point)> = shape
        .positions
        .iter()
        .copied()
        .zip(shape.normals.iter().copied())
        .collect();
    scene
        .shade_all(&points)
        .into_iter()
        .map(|[red, green, blue]| [red, green, blue, 1.0])
        .collect()
}

/// RGBA bytes of a texture laid out by the mesh's texture coordinates; `None` when it has none.
pub(super) fn texture_pixels(
    mesh: Id,
    objects: Id,
    shading: &Shading,
    coordinates: &str,
    width: usize,
    height: usize,
) -> Option<Vec<u8>> {
    let shape = shape_of(mesh);
    let mut places = read_mesh_attribute_vec4(mesh, coordinates);
    if places.len() != shape.positions.len() {
        places = read_mesh_attribute_vec4(mesh, "textureCoordinate");
    }
    if places.len() != shape.positions.len() || places.is_empty() {
        return None;
    }
    let (width, height) = (width.clamp(1, MOST_PIXELS), height.clamp(1, MOST_PIXELS));
    let scene = Scene::new(&shape, mesh, objects, shading);
    let mut pixels = Vec::new();
    let mut points = Vec::new();
    let mut taken = vec![false; width * height];
    for triangle in &shape.triangles {
        let corners = triangle.map(|corner| [places[corner][0] * width as f32, places[corner][1] * height as f32]);
        let [first, second, third] = corners;
        let area = (second[0] - first[0]) * (third[1] - first[1]) - (third[0] - first[0]) * (second[1] - first[1]);
        if area.abs() < 1e-8 {
            continue;
        }
        let low = |axis: usize| corners.iter().map(|at| at[axis]).fold(f32::INFINITY, f32::min);
        let high = |axis: usize| corners.iter().map(|at| at[axis]).fold(f32::NEG_INFINITY, f32::max);
        let columns = low(0).floor().max(0.0) as usize..(high(0).ceil().max(0.0) as usize).min(width);
        let rows = low(1).floor().max(0.0) as usize..(high(1).ceil().max(0.0) as usize).min(height);
        for y in rows {
            for x in columns.clone() {
                let (at_x, at_y) = (x as f32 + 0.5, y as f32 + 0.5);
                let weight = |from: [f32; 2], to: [f32; 2]| {
                    ((to[0] - from[0]) * (at_y - from[1]) - (at_x - from[0]) * (to[1] - from[1])) / area
                };
                let weights = [weight(second, third), weight(third, first), weight(first, second)];
                if weights.iter().any(|&share| share < -1e-4) || taken[y * width + x] {
                    continue;
                }
                taken[y * width + x] = true;
                let mix = |values: &[Point]| {
                    (0..3).fold([0.0; 3], |sum, index| {
                        plus(sum, times(values[triangle[index]], weights[index]))
                    })
                };
                pixels.push(y * width + x);
                points.push((mix(&shape.positions), unit(mix(&shape.normals))));
            }
        }
    }
    let mut bytes = vec![0u8; width * height * 4];
    for (&pixel, color) in pixels.iter().zip(scene.shade_all(&points)) {
        for (channel, value) in color.iter().enumerate() {
            bytes[pixel * 4 + channel] = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        bytes[pixel * 4 + 3] = 255;
    }
    spread_edges(&mut bytes, &mut taken, width, height);
    Some(bytes)
}

/// Gives the empty pixels beside a shaded one its color, so sampling near a seam finds no black.
fn spread_edges(bytes: &mut [u8], taken: &mut [bool], width: usize, height: usize) {
    let shaded = taken.to_vec();
    for y in 0..height {
        for x in 0..width {
            if shaded[y * width + x] {
                continue;
            }
            let beside = [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)];
            let found = beside
                .into_iter()
                .find(|&(across, down)| across < width && down < height && shaded[down * width + across]);
            if let Some((across, down)) = found {
                let from = (down * width + across) * 4;
                bytes.copy_within(from..from + 4, (y * width + x) * 4);
                taken[y * width + x] = true;
            }
        }
    }
}
