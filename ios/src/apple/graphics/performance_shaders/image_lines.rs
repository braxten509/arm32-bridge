//! `MPSImageEDLines`: straight line segments found in a picture.
//!
//! Used by `super::register`. Uses `super::{image_filters, image_geometry, kernel, picture, states}`.
//!
//! The picture is smoothed, its ridges of strong change are followed pixel by pixel into chains, and
//! each chain is cut into runs that stay close to a straight line. Runs long enough are kept, longest
//! first, drawn white into the destination, and their ends written to the buffer.
//!
//! The buffer holds the count of lines, then at 8 bytes each line's two ends as pairs of floats.
//!
//! Main parts, in order: the class, following chains, fitting lines, and encoding.

use super::image_filters::{canny_edges, gray_picture, GRAY};
use super::kernel::{kernel_class, real, set_real, start, whole};
use super::picture::{Edge, Picture, Surface};
use super::states;
use crate::apple::graphics::metal;
use crate::apple::shared::described::Kind::{Single, Whole};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{Id, Sel};

type Point = (f32, f32);
type Line = (Point, Point);

/// What decides which lines count.
#[derive(Clone, Copy)]
struct Limits {
    sigma: f32,
    shortest: usize,
    most: usize,
    /// Chains start only on every such row and column: the scan interval of edge drawing.
    detail: usize,
    change: f32,
    error: f32,
    merge: f32,
}

pub(super) fn register() {
    let lines = kernel_class(
        "MPSImageEDLines",
        "MPSKernel",
        &[
            ("gaussianSigma", Single(2.0)),
            ("minLineLength", Whole(32)),
            ("maxLines", Whole(256)),
            ("detailRatio", Whole(32)),
            ("gradientThreshold", Single(0.2)),
            ("lineErrorThreshold", Single(1.0)),
            ("mergeLocalityThreshold", Single(4.0)),
        ],
    );
    methods(
        lines,
        &[
            (
                "initWithDevice:gaussianSigma:minLineLength:maxLines:detailRatio:gradientThreshold:lineErrorThreshold:mergeLocalityThreshold:",
                init as usize,
            ),
            (
                "encodeToCommandBuffer:sourceTexture:destinationTexture:endpointBuffer:endpointOffset:",
                encode as usize,
            ),
        ],
    );
}

#[allow(clippy::too_many_arguments)]
extern "C" fn init(
    this: Id,
    _: Sel,
    device: Id,
    shortest: u16,
    most: usize,
    detail: u16,
    sigma: f32,
    change: f32,
    error: f32,
    merge: f32,
) -> Id {
    start(this, device);
    property_set(this, "minLineLength", u64::from(shortest));
    property_set(this, "maxLines", most as u64);
    property_set(this, "detailRatio", u64::from(detail));
    set_real(this, "gaussianSigma", sigma);
    set_real(this, "gradientThreshold", change);
    set_real(this, "lineErrorThreshold", error);
    set_real(this, "mergeLocalityThreshold", merge);
    this
}

/// Chains of neighboring edge pixels; each pixel is used once.
///
/// A chain starts at a pixel on every `detail`th row or column, so edges that cross none are left out.
fn chains(edges: &mut [bool], width: usize, height: usize, detail: usize) -> Vec<Vec<Point>> {
    let detail = detail.max(1);
    let mut all = Vec::new();
    for first in 0..edges.len() {
        let anchor = (first % width).is_multiple_of(detail) || (first / width).is_multiple_of(detail);
        if !anchor || !edges[first] {
            continue;
        }
        edges[first] = false;
        let mut chain = vec![((first % width) as f32, (first / width) as f32)];
        // Follow from the first pixel one way, turn around, and follow the other.
        for turn in 0..2 {
            let (mut x, mut y) = (first % width, first / width);
            loop {
                let next = [(1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (-1, 1), (-1, -1), (1, -1)]
                    .into_iter()
                    .filter_map(|(across, down): (isize, isize)| {
                        let at_x = x.checked_add_signed(across).filter(|&at| at < width)?;
                        let at_y = y.checked_add_signed(down).filter(|&at| at < height)?;
                        edges[at_y * width + at_x].then_some((at_x, at_y))
                    })
                    .next();
                let Some((at_x, at_y)) = next else { break };
                edges[at_y * width + at_x] = false;
                chain.push((at_x as f32, at_y as f32));
                (x, y) = (at_x, at_y);
            }
            if turn == 0 {
                chain.reverse();
            }
        }
        all.push(chain);
    }
    all
}

/// The distance of `point` from the line through `from` and `to`.
fn distance(point: Point, from: Point, to: Point) -> f32 {
    let (along_x, along_y) = (to.0 - from.0, to.1 - from.1);
    let length = (along_x * along_x + along_y * along_y).sqrt();
    if length <= f32::EPSILON {
        return ((point.0 - from.0).powi(2) + (point.1 - from.1).powi(2)).sqrt();
    }
    ((point.0 - from.0) * along_y - (point.1 - from.1) * along_x).abs() / length
}

/// Cuts a chain where it strays furthest until every run is straight enough.
fn cut(chain: &[Point], limits: &Limits, found: &mut Vec<Line>) {
    if chain.len() < limits.shortest.max(2) {
        return;
    }
    let (from, to) = (chain[0], chain[chain.len() - 1]);
    let furthest = chain
        .iter()
        .enumerate()
        .map(|(index, &point)| (index, distance(point, from, to)))
        .max_by(|first, second| first.1.total_cmp(&second.1));
    match furthest {
        Some((index, apart)) if apart > limits.error && index > 0 && index < chain.len() - 1 => {
            cut(&chain[..=index], limits, found);
            cut(&chain[index..], limits, found);
        }
        _ => found.push((from, to)),
    }
}

fn length_of(line: &Line) -> f32 {
    ((line.1 .0 - line.0 .0).powi(2) + (line.1 .1 - line.0 .1).powi(2)).sqrt()
}

/// Joins runs that continue one another: ends close together and both on one line.
fn merge(mut lines: Vec<Line>, limits: &Limits) -> Vec<Line> {
    let near = |first: Point, second: Point| length_of(&(first, second)) <= limits.merge;
    let mut index = 0;
    while index < lines.len() {
        let current = lines[index];
        let joined = (index + 1..lines.len()).find_map(|other| {
            let next = lines[other];
            let pairs = [
                (current.1, next.0, current.0, next.1),
                (current.0, next.1, next.0, current.1),
                (current.1, next.1, current.0, next.0),
                (current.0, next.0, current.1, next.1),
            ];
            pairs.into_iter().find_map(|(end, start, from, to)| {
                let straight = distance(end, from, to) <= limits.error && distance(start, from, to) <= limits.error;
                (near(end, start) && straight).then_some((other, (from, to)))
            })
        });
        match joined {
            Some((other, line)) => {
                lines[index] = line;
                lines.remove(other);
            }
            None => index += 1,
        }
    }
    lines
}

fn find_lines(gray: &Picture, limits: &Limits) -> Vec<Line> {
    let mut edges = canny_edges(gray, limits.sigma, limits.change, limits.change);
    let mut found = Vec::new();
    for chain in chains(&mut edges, gray.width, gray.height, limits.detail) {
        cut(&chain, limits, &mut found);
    }
    let mut lines = merge(found, limits);
    lines.retain(|line| length_of(line) >= limits.shortest as f32);
    lines.sort_by(|first, second| length_of(second).total_cmp(&length_of(first)));
    lines.truncate(limits.most);
    lines
}

fn draw(picture: &mut Picture, line: &Line) {
    let steps = length_of(line).ceil().max(1.0) as usize;
    for step in 0..=steps {
        let along = step as f32 / steps as f32;
        let x = (line.0 .0 + (line.1 .0 - line.0 .0) * along).round() as usize;
        let y = (line.0 .1 + (line.1 .1 - line.0 .1) * along).round() as usize;
        if x < picture.width && y < picture.height {
            for channel in 0..picture.channels {
                picture.set(0, x, y, channel, 1.0);
            }
        }
    }
}

extern "C" fn encode(this: Id, _: Sel, command_buffer: Id, source: Id, destination: Id, endpoints: Id, offset: usize) {
    let limits = Limits {
        sigma: real(this, "gaussianSigma", 2.0),
        shortest: whole(this, "minLineLength", 32),
        most: whole(this, "maxLines", 256),
        detail: whole(this, "detailRatio", 32),
        change: real(this, "gradientThreshold", 0.2),
        error: real(this, "lineErrorThreshold", 1.0),
        merge: real(this, "mergeLocalityThreshold", 4.0),
    };
    states::record(command_buffer, &[], &[endpoints], &[source, destination], move || {
        let Some(surface) = Surface::of_texture(source) else {
            return;
        };
        let picture = surface.read();
        let gray = gray_picture(&picture, 0, picture.width, picture.height, [0, 0], Edge::Clamp, &GRAY);
        let lines = find_lines(&gray, &limits);
        let mut bytes = (lines.len() as u32).to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0; 4]);
        for (from, to) in &lines {
            for value in [from.0, from.1, to.0, to.1] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        metal::write_buffer_bytes(endpoints, offset, &bytes);
        if let Some(target) = Surface::of_texture(destination) {
            let mut drawn = Picture::new(target.width, target.height, 4, 1);
            drawn.fill(|_, _, _, pixel| {
                if let Some(alpha) = pixel.get_mut(3) {
                    *alpha = 1.0;
                }
            });
            lines.iter().for_each(|line| draw(&mut drawn, line));
            target.write(&drawn, 0, 0);
        }
    });
}
