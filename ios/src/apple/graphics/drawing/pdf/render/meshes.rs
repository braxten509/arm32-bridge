//! PDF shading types 4 to 7: triangles, lattices and curved patches, all drawn as triangles.
//!
//! Used by `shadings`. Uses `values`, `colors` and `functions`.
//!
//! Main parts, in order: reading packed vertices, one triangle, the triangle meshes, and the
//! patches with their edges.

use std::ops::Range;

use super::colors::ColorSpace;
use super::functions::Function;
use super::shadings::Samples;
use super::values::Book;
use crate::apple::graphics::drawing::pdf::parser::PdfValue;
use crate::apple::graphics::geometry::{self, Transform};

/// Each side of a patch is cut into this many parts.
const PATCH_STEPS: usize = 24;
/// A mesh with more triangles than this stops there.
const MOST_TRIANGLES: usize = 1 << 18;

type Point = (f64, f64);

#[derive(Clone)]
struct Vertex {
    place: Point,
    color: Vec<f64>,
}

/// The stream of a mesh, read a few bits at a time.
struct Packed<'a> {
    bytes: &'a [u8],
    bit: usize,
    coordinate_bits: u32,
    component_bits: u32,
    flag_bits: u32,
    ranges: Vec<f64>,
    to_device: Transform,
}

impl Packed<'_> {
    fn number(&mut self, bits: u32) -> Option<u64> {
        let mut value = 0;
        for _ in 0..bits {
            let byte = self.bytes.get(self.bit / 8)?;
            value = value << 1 | u64::from(byte >> (7 - self.bit % 8) & 1);
            self.bit += 1;
        }
        Some(value)
    }

    fn ranged(&mut self, bits: u32, pair: usize) -> Option<f64> {
        let raw = self.number(bits)? as f64;
        let (low, high) = (*self.ranges.get(2 * pair)?, *self.ranges.get(2 * pair + 1)?);
        Some(low + raw * (high - low) / ((1u64 << bits) - 1) as f64)
    }

    fn flag(&mut self) -> Option<u64> {
        self.number(self.flag_bits).map(|flag| flag & 3)
    }

    fn point(&mut self) -> Option<Point> {
        let x = self.ranged(self.coordinate_bits, 0)?;
        let y = self.ranged(self.coordinate_bits, 1)?;
        Some(geometry::apply(self.to_device, x, y))
    }

    fn color(&mut self) -> Option<Vec<f64>> {
        let parts = self.ranges.len().saturating_sub(4) / 2;
        (0..parts)
            .map(|part| self.ranged(self.component_bits, 2 + part))
            .collect()
    }

    /// Records start on whole bytes.
    fn align(&mut self) {
        self.bit = self.bit.next_multiple_of(8);
    }
}

struct Target<'a> {
    samples: &'a mut Samples,
    function: Option<&'a Function>,
    space: &'a ColorSpace,
    drawn: usize,
}

impl Target<'_> {
    fn triangle(&mut self, corners: [&Vertex; 3]) {
        let [a, b, c] = corners.map(|corner| corner.place);
        let area = (b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1);
        self.drawn += 1;
        if area.abs() < 1e-9 || self.drawn > MOST_TRIANGLES {
            return;
        }
        let edge = |value: f64, limits: &Range<usize>| (value.max(0.0) as usize).clamp(limits.start, limits.end);
        let (across, up) = (&self.samples.across, &self.samples.up);
        let left = edge(a.0.min(b.0).min(c.0).floor(), across);
        let right = edge(a.0.max(b.0).max(c.0).ceil(), across);
        let low = edge(a.1.min(b.1).min(c.1).floor(), up);
        let high = edge(a.1.max(b.1).max(c.1).ceil(), up);
        let side = |from: Point, to: Point, at: Point| {
            ((to.0 - from.0) * (at.1 - from.1) - (at.0 - from.0) * (to.1 - from.1)) / area
        };
        for y in low..high {
            for x in left..right {
                let at = (x as f64 + 0.5, y as f64 + 0.5);
                let weights = [side(b, c, at), side(c, a, at), side(a, b, at)];
                if weights.iter().any(|&weight| weight < -1e-6) {
                    continue;
                }
                let parts = corners[0].color.len();
                let color: Vec<f64> = (0..parts)
                    .map(|part| (0..3).map(|corner| weights[corner] * corners[corner].color[part]).sum())
                    .collect();
                let color = match self.function {
                    Some(function) => self.space.rgb(&function.apply(&color)),
                    None => self.space.rgb(&color),
                };
                self.samples.put(x, y, color);
            }
        }
    }
}

/// Paints the mesh that the stream `value` holds.
pub(super) fn paint_mesh<'a>(
    samples: &mut Samples,
    book: Book<'a>,
    value: &'a PdfValue,
    function: Option<&Function>,
    space: &ColorSpace,
    to_device: Transform,
) {
    let Some((entries, data)) = book.stream(value) else {
        return;
    };
    let setting = |key: &str| book.number(book.get(entries, key)).unwrap_or(0.0) as u32;
    let mut packed = Packed {
        bytes: &data.bytes,
        bit: 0,
        coordinate_bits: setting("BitsPerCoordinate").min(32),
        component_bits: setting("BitsPerComponent").min(16),
        flag_bits: setting("BitsPerFlag").min(8),
        ranges: book.numbers(book.get(entries, "Decode")),
        to_device,
    };
    if packed.coordinate_bits == 0 || packed.component_bits == 0 {
        return;
    }
    let mut target = Target {
        samples,
        function,
        space,
        drawn: 0,
    };
    match setting("ShadingType") {
        4 => free_triangles(&mut packed, &mut target),
        5 => lattice(&mut packed, &mut target, setting("VerticesPerRow") as usize),
        kind => patches(&mut packed, &mut target, kind == 7),
    }
}

fn vertex(packed: &mut Packed<'_>) -> Option<Vertex> {
    let vertex = Vertex {
        place: packed.point()?,
        color: packed.color()?,
    };
    packed.align();
    Some(vertex)
}

fn free_triangles(packed: &mut Packed<'_>, target: &mut Target<'_>) {
    let mut last: Option<[Vertex; 3]> = None;
    while let Some(flag) = packed.flag() {
        let Some(new) = vertex(packed) else { break };
        let corners = match (flag, &last) {
            (1, Some([_, b, c])) => [b.clone(), c.clone(), new],
            (2, Some([a, _, c])) => [a.clone(), c.clone(), new],
            _ => {
                let (Some(_), Some(second)) = (packed.flag(), vertex(packed)) else {
                    break;
                };
                let (Some(_), Some(third)) = (packed.flag(), vertex(packed)) else {
                    break;
                };
                [new, second, third]
            }
        };
        target.triangle([&corners[0], &corners[1], &corners[2]]);
        last = Some(corners);
    }
}

fn lattice(packed: &mut Packed<'_>, target: &mut Target<'_>, per_row: usize) {
    if per_row < 2 {
        return;
    }
    let mut above: Vec<Vertex> = Vec::new();
    loop {
        let row: Option<Vec<Vertex>> = (0..per_row.min(1 << 16)).map(|_| vertex(packed)).collect();
        let Some(row) = row else { break };
        for place in 0..above.len().saturating_sub(1) {
            target.triangle([&above[place], &above[place + 1], &row[place]]);
            target.triangle([&above[place + 1], &row[place + 1], &row[place]]);
        }
        above = row;
    }
}

/// One patch: its points by row and column of the 4 by 4 net, and the colors of its corners.
struct Patch {
    net: [[Point; 4]; 4],
    /// At (0,0), (0,3), (3,3) and (3,0).
    colors: [Vec<f64>; 4],
}

/// The net places of a patch's points in the order the stream gives them.
const ORDER: [(usize, usize); 16] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (0, 3),
    (1, 3),
    (2, 3),
    (3, 3),
    (3, 2),
    (3, 1),
    (3, 0),
    (2, 0),
    (1, 0),
    (1, 1),
    (1, 2),
    (2, 2),
    (2, 1),
];

/// The four inner points of a Coons patch, which its twelve edge points fix.
fn inner_points(net: &mut [[Point; 4]; 4]) {
    let mix = |terms: &[(f64, Point)]| {
        let sum = terms.iter().fold((0.0, 0.0), |sum, (weight, point)| {
            (sum.0 + weight * point.0, sum.1 + weight * point.1)
        });
        (sum.0 / 9.0, sum.1 / 9.0)
    };
    let at = *net;
    for (row, column) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
        // The nearest corner, the far one, and their neighbours along the edges.
        let (near_row, near_column) = (if row == 1 { 0 } else { 3 }, if column == 1 { 0 } else { 3 });
        let (far_row, far_column) = (3 - near_row, 3 - near_column);
        net[row][column] = mix(&[
            (-4.0, at[near_row][near_column]),
            (6.0, at[near_row][column]),
            (6.0, at[row][near_column]),
            (-2.0, at[near_row][far_column]),
            (-2.0, at[far_row][near_column]),
            (3.0, at[far_row][column]),
            (3.0, at[row][far_column]),
            (-1.0, at[far_row][far_column]),
        ]);
    }
}

fn curve(points: [Point; 4], fraction: f64) -> Point {
    let inverse = 1.0 - fraction;
    let weights = [
        inverse * inverse * inverse,
        3.0 * inverse * inverse * fraction,
        3.0 * inverse * fraction * fraction,
        fraction * fraction * fraction,
    ];
    let terms = weights.iter().zip(points);
    terms.fold((0.0, 0.0), |sum, (weight, point)| {
        (sum.0 + weight * point.0, sum.1 + weight * point.1)
    })
}

fn draw_patch(patch: &Patch, target: &mut Target<'_>) {
    let [first, second, third, fourth] = &patch.colors;
    let row_of = |step: usize| {
        let down = step as f64 / PATCH_STEPS as f64;
        let controls = patch.net.map(|row| curve(row, down));
        (0..=PATCH_STEPS)
            .map(|across_step| {
                let across = across_step as f64 / PATCH_STEPS as f64;
                // Row 0 holds the first color at its start and the second at its end.
                let color = (0..first.len())
                    .map(|part| {
                        let near = first[part] + (second[part] - first[part]) * down;
                        let far = fourth[part] + (third[part] - fourth[part]) * down;
                        near + (far - near) * across
                    })
                    .collect();
                Vertex {
                    place: curve(controls, across),
                    color,
                }
            })
            .collect::<Vec<_>>()
    };
    let mut above = row_of(0);
    for step in 1..=PATCH_STEPS {
        let row = row_of(step);
        for place in 0..PATCH_STEPS {
            target.triangle([&above[place], &above[place + 1], &row[place]]);
            target.triangle([&above[place + 1], &row[place + 1], &row[place]]);
        }
        above = row;
    }
}

fn patches(packed: &mut Packed<'_>, target: &mut Target<'_>, tensor: bool) {
    let mut last: Option<Patch> = None;
    while let Some(flag) = packed.flag() {
        let mut patch = Patch {
            net: [[(0.0, 0.0); 4]; 4],
            colors: Default::default(),
        };
        let mut points = 0;
        let mut colors = 0;
        if flag != 0 {
            let Some(before) = &last else { break };
            // The shared side: four edge points and two colors of the patch before.
            let first = flag as usize * 3;
            for place in 0..4 {
                let (row, column) = ORDER[(first + place) % 12];
                let (own_row, own_column) = ORDER[place];
                patch.net[own_row][own_column] = before.net[row][column];
            }
            patch.colors[0].clone_from(&before.colors[flag as usize]);
            patch.colors[1].clone_from(&before.colors[(flag as usize + 1) % 4]);
            (points, colors) = (4, 2);
        }
        let count = if tensor { 16 } else { 12 };
        for &(row, column) in &ORDER[points..count] {
            let Some(point) = packed.point() else { return };
            patch.net[row][column] = point;
        }
        for place in colors..4 {
            let Some(color) = packed.color() else { return };
            patch.colors[place] = color;
        }
        packed.align();
        if !tensor {
            inner_points(&mut patch.net);
        }
        draw_patch(&patch, target);
        last = Some(patch);
    }
}
