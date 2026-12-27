//! The `MPSImage` kernels that sum an image up, and copies to and from matrices.
//!
//! Used by `super::register`. Uses `super::{arrays, images, kernel, picture, states}`.
//!
//! Statistics write their answers into the first pixels of the destination: minimum then maximum, or
//! mean then variance. Row reductions write one column and column reductions one row.
//!
//! Main parts, in order: the classes, reductions, statistics, integral images, the distance transform,
//! keypoints, and copies to and from matrices.

use super::arrays::{self, Table};
use super::image_filters::{gray_at, GRAY};
use super::images;
use super::kernel::{
    also_carry, keep_numbers, kernel_class, numbers, set_maker, set_real, start, whole, Filter, Maker,
};
use super::picture::{Edge, Picture, Surface};
use super::states;
use crate::apple::core_data::collections;
use crate::apple::graphics::metal::{self, MetalOrigin, MetalRegion, MetalSize};
use crate::apple::shared::described::Kind::{Single, Whole};
use crate::apple::shared::object::methods;
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Squared distance standing for "no pixel to measure to".
const FAR: f32 = 1e20;
/// `MPSDataLayoutHeightxWidthxFeatureChannels`.
const CHANNELS_LAST: usize = 0;

/// `clipRectSource`, `None` until set: all of the source.
static REGIONS: PerObject<Option<MetalRegion>> = PerObject::new();

/// `MPSImageKeypointRangeInfo`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct KeypointInfo {
    most: usize,
    least_value: f32,
}

pub(super) fn register() {
    let unary = "MPSUnaryImageKernel";
    let base = kernel_class("MPSImageReduceUnary", unary, &[]);
    methods(
        base,
        &[
            ("initWithDevice:", init as usize),
            ("clipRectSource", region_of as usize),
            ("setClipRectSource:", set_region as usize),
        ],
    );
    for (name, parent, maker) in [
        ("MPSImageReduceRowMin", "MPSImageReduceUnary", row_least as Maker),
        ("MPSImageReduceColumnMin", "MPSImageReduceUnary", column_least),
        ("MPSImageReduceRowMax", "MPSImageReduceUnary", row_most),
        ("MPSImageReduceColumnMax", "MPSImageReduceUnary", column_most),
        ("MPSImageReduceRowMean", "MPSImageReduceUnary", row_mean),
        ("MPSImageReduceColumnMean", "MPSImageReduceUnary", column_mean),
        ("MPSImageReduceRowSum", "MPSImageReduceUnary", row_sum),
        ("MPSImageReduceColumnSum", "MPSImageReduceUnary", column_sum),
    ] {
        set_maker(kernel_class(name, parent, &[]), maker);
    }
    for (name, maker) in [
        ("MPSImageStatisticsMinAndMax", least_and_most as Maker),
        ("MPSImageStatisticsMean", mean as Maker),
        ("MPSImageStatisticsMeanAndVariance", mean_and_variance),
    ] {
        let class = kernel_class(name, unary, &[]);
        methods(
            class,
            &[
                ("initWithDevice:", init as usize),
                ("clipRectSource", region_of as usize),
                ("setClipRectSource:", set_region as usize),
            ],
        );
        set_maker(class, maker);
    }
    let integral = kernel_class("MPSImageIntegral", unary, &[]);
    set_maker(integral, integral_filter);
    set_maker(kernel_class("MPSImageIntegralOfSquares", unary, &[]), squares_filter);

    let distance = kernel_class(
        "MPSImageEuclideanDistanceTransform",
        unary,
        &[("searchLimitRadius", Single(f32::MAX))],
    );
    methods(distance, &[("initWithDevice:", init_distance as usize)]);
    set_maker(distance, distance_filter);

    let keypoints = kernel_class("MPSImageFindKeypoints", "MPSKernel", &[]);
    methods(
        keypoints,
        &[
            ("initWithDevice:info:", init_keypoints as usize),
            (
                "encodeToCommandBuffer:sourceTexture:regions:numberOfRegions:keypointCountBuffer:keypointCountBufferOffset:keypointDataBuffer:keypointDataBufferOffset:",
                find_keypoints as usize,
            ),
        ],
    );

    let to_matrix = kernel_class(
        "MPSImageCopyToMatrix",
        "MPSKernel",
        &[("destinationMatrixBatchIndex", Whole(0)), ("dataLayout", Whole(0))],
    );
    methods(
        to_matrix,
        &[
            ("initWithDevice:dataLayout:", init_copy as usize),
            ("destinationMatrixOrigin", matrix_origin as usize),
            ("setDestinationMatrixOrigin:", set_matrix_origin as usize),
            (
                "encodeToCommandBuffer:sourceImage:destinationMatrix:",
                image_to_matrix as usize,
            ),
            (
                "encodeBatchToCommandBuffer:sourceImages:destinationMatrix:",
                images_to_matrix as usize,
            ),
        ],
    );
    let to_image = kernel_class(
        "MPSMatrixCopyToImage",
        "MPSKernel",
        &[("sourceMatrixBatchIndex", Whole(0)), ("dataLayout", Whole(0))],
    );
    methods(
        to_image,
        &[
            ("initWithDevice:dataLayout:", init_copy as usize),
            ("sourceMatrixOrigin", matrix_origin as usize),
            ("setSourceMatrixOrigin:", set_matrix_origin as usize),
            (
                "encodeToCommandBuffer:sourceMatrix:destinationImage:",
                matrix_to_image as usize,
            ),
            (
                "encodeBatchToCommandBuffer:sourceMatrix:destinationImages:",
                matrix_to_images as usize,
            ),
        ],
    );
    also_carry(|from, to| REGIONS.carry(from, to));
    runtime::on_object_finished(|object| {
        REGIONS.forget(object);
    });
}

extern "C" fn init(this: Id, _: Sel, device: Id) -> Id {
    start(this, device)
}

extern "C" fn region_of(this: Id, _: Sel) -> MetalRegion {
    kept_region(this).unwrap_or(MetalRegion {
        origin: MetalOrigin::default(),
        size: MetalSize {
            width: usize::MAX,
            height: usize::MAX,
            depth: usize::MAX,
        },
    })
}

extern "C" fn set_region(this: Id, _: Sel, region: MetalRegion) {
    REGIONS.set(this, Some(region));
}

fn kept_region(kernel: Id) -> Option<MetalRegion> {
    REGIONS.read(kernel, |region| *region).flatten()
}

/// The source rectangle a kernel sums up: left, top, width and height.
fn inside(region: Option<MetalRegion>, source: &Picture) -> [usize; 4] {
    let Some(region) = region else {
        return [0, 0, source.width, source.height];
    };
    let left = region.origin.x.min(source.width);
    let top = region.origin.y.min(source.height);
    [
        left,
        top,
        region.size.width.min(source.width - left),
        region.size.height.min(source.height - top),
    ]
}

/// Folds each row (or column) of the source rectangle into one number.
fn reduce(kernel: Id, rows: bool, combine: fn(Vec<f32>) -> f32) -> Filter {
    let region = kept_region(kernel);
    Box::new(move |sources, output, _| {
        let source = &sources[0];
        let [left, top, width, height] = inside(region, source);
        output.fill(|image, x, y, pixel| {
            for (channel, value) in pixel.iter_mut().enumerate() {
                let found: Vec<f32> = if rows {
                    (0..width)
                        .map(|across| {
                            source.sample(image, (left + across) as isize, (top + y) as isize, channel, Edge::Zero)
                        })
                        .collect()
                } else {
                    (0..height)
                        .map(|down| {
                            source.sample(image, (left + x) as isize, (top + down) as isize, channel, Edge::Zero)
                        })
                        .collect()
                };
                *value = combine(found);
            }
        });
    })
}

fn least_of(found: Vec<f32>) -> f32 {
    found.into_iter().fold(f32::INFINITY, f32::min)
}

fn most_of(found: Vec<f32>) -> f32 {
    found.into_iter().fold(f32::NEG_INFINITY, f32::max)
}

fn sum_of(found: Vec<f32>) -> f32 {
    found.into_iter().sum()
}

fn mean_of(found: Vec<f32>) -> f32 {
    let count = found.len().max(1) as f32;
    sum_of(found) / count
}

fn row_least(kernel: Id) -> Filter {
    reduce(kernel, true, least_of)
}

fn column_least(kernel: Id) -> Filter {
    reduce(kernel, false, least_of)
}

fn row_most(kernel: Id) -> Filter {
    reduce(kernel, true, most_of)
}

fn column_most(kernel: Id) -> Filter {
    reduce(kernel, false, most_of)
}

fn row_mean(kernel: Id) -> Filter {
    reduce(kernel, true, mean_of)
}

fn column_mean(kernel: Id) -> Filter {
    reduce(kernel, false, mean_of)
}

fn row_sum(kernel: Id) -> Filter {
    reduce(kernel, true, sum_of)
}

fn column_sum(kernel: Id) -> Filter {
    reduce(kernel, false, sum_of)
}

/// Writes `answers(values)` into the first pixels, one channel at a time.
fn statistics(kernel: Id, answers: fn(&[f32]) -> Vec<f32>) -> Filter {
    let region = kept_region(kernel);
    Box::new(move |sources, output, _| {
        let source = &sources[0];
        let [left, top, width, height] = inside(region, source);
        for image in 0..output.images {
            for channel in 0..output.channels.min(source.channels) {
                let values: Vec<f32> = (0..width * height)
                    .map(|index| source.get(image, left + index % width, top + index / width, channel))
                    .collect();
                for (x, answer) in answers(&values).into_iter().take(output.width).enumerate() {
                    output.set(image, x, 0, channel, answer);
                }
            }
        }
    })
}

fn average(values: &[f32]) -> f32 {
    let total: f64 = values.iter().map(|&value| f64::from(value)).sum();
    (total / values.len().max(1) as f64) as f32
}

fn least_and_most(kernel: Id) -> Filter {
    statistics(kernel, |values| {
        vec![least_of(values.to_vec()), most_of(values.to_vec())]
    })
}

fn mean(kernel: Id) -> Filter {
    statistics(kernel, |values| vec![average(values)])
}

fn mean_and_variance(kernel: Id) -> Filter {
    statistics(kernel, |values| {
        let middle = average(values);
        let spread: Vec<f32> = values.iter().map(|value| (value - middle) * (value - middle)).collect();
        vec![middle, average(&spread)]
    })
}

/// Each pixel: the sum of everything above and to the left of it, itself included.
fn integral(power: i32) -> Filter {
    Box::new(move |sources, output, frame| {
        let (source, offset, edge) = (&sources[0], frame.offset[0], frame.edge[0]);
        for image in 0..output.images {
            for channel in 0..output.channels {
                let mut above = vec![0.0f64; output.width];
                for y in 0..output.height {
                    let mut across = 0.0f64;
                    for (x, column) in above.iter_mut().enumerate() {
                        let at_x = x as isize + offset[0];
                        let at_y = y as isize + offset[1];
                        let value = source.sample(image, at_x, at_y, channel, edge);
                        across += f64::from(value).powi(power);
                        *column += across;
                        output.set(image, x, y, channel, *column as f32);
                    }
                }
            }
        }
    })
}

fn integral_filter(_kernel: Id) -> Filter {
    integral(1)
}

fn squares_filter(_kernel: Id) -> Filter {
    integral(2)
}

extern "C" fn init_distance(this: Id, _: Sel, device: Id) -> Id {
    start(this, device);
    set_real(this, "searchLimitRadius", f32::MAX);
    this
}

/// The squared distance transform of one line (Felzenszwalb and Huttenlocher's lower envelope).
fn nearest_along(line: &[f32]) -> Vec<f32> {
    let count = line.len();
    let mut parabolas = vec![0usize; count];
    let mut bounds = vec![0.0f32; count + 1];
    let mut last = 0;
    bounds[0] = f32::NEG_INFINITY;
    bounds[1] = f32::INFINITY;
    let crossing = |first: usize, second: usize| {
        let (from, to) = (first as f32, second as f32);
        ((line[second] + to * to) - (line[first] + from * from)) / (2.0 * (to - from))
    };
    for place in 1..count {
        let mut meet = crossing(parabolas[last], place);
        while meet <= bounds[last] && last > 0 {
            last -= 1;
            meet = crossing(parabolas[last], place);
        }
        last += 1;
        parabolas[last] = place;
        bounds[last] = meet;
        bounds[last + 1] = f32::INFINITY;
    }
    let mut current = 0;
    (0..count)
        .map(|place| {
            while bounds[current + 1] < place as f32 {
                current += 1;
            }
            let from = parabolas[current];
            let apart = place as f32 - from as f32;
            apart * apart + line[from]
        })
        .collect()
}

/// Each pixel: how far the nearest pixel above 0 is, no further than the search limit.
fn distance_filter(kernel: Id) -> Filter {
    let limit = super::kernel::real(kernel, "searchLimitRadius", f32::MAX);
    Box::new(move |sources, output, frame| {
        let (source, offset, edge) = (&sources[0], frame.offset[0], frame.edge[0]);
        let (width, height) = (output.width, output.height);
        for image in 0..output.images {
            let mut squared: Vec<f32> = (0..width * height)
                .map(|index| {
                    let at_x = (index % width) as isize + offset[0];
                    let at_y = (index / width) as isize + offset[1];
                    if gray_at(source, image, at_x, at_y, edge, &GRAY) > 0.0 {
                        0.0
                    } else {
                        FAR
                    }
                })
                .collect();
            for x in 0..width {
                let column: Vec<f32> = (0..height).map(|y| squared[y * width + x]).collect();
                for (y, value) in nearest_along(&column).into_iter().enumerate() {
                    squared[y * width + x] = value;
                }
            }
            for row in squared.chunks_exact_mut(width) {
                let found = nearest_along(row);
                row.copy_from_slice(&found);
            }
            for (index, value) in squared.iter().enumerate() {
                let distance = value.sqrt().min(limit);
                for channel in 0..output.channels {
                    output.set(image, index % width, index / width, channel, distance);
                }
            }
        }
    })
}

extern "C" fn init_keypoints(this: Id, _: Sel, device: Id, info: *const KeypointInfo) -> Id {
    start(this, device);
    if !info.is_null() {
        // SAFETY: the game's description of what to find.
        let info = unsafe { *info };
        property_set(this, "maximumKeypoints", info.most as u64);
        set_real(this, "minimumColorValue", info.least_value);
    }
    this
}

#[allow(clippy::too_many_arguments)]
extern "C" fn find_keypoints(
    this: Id,
    _: Sel,
    command_buffer: Id,
    source: Id,
    regions: *const MetalRegion,
    region_count: usize,
    counts: Id,
    counts_offset: usize,
    points: Id,
    points_offset: usize,
) {
    if regions.is_null() {
        return;
    }
    // SAFETY: the game gives this many regions.
    let regions: Vec<MetalRegion> = (0..region_count).map(|index| unsafe { *regions.add(index) }).collect();
    let most = whole(this, "maximumKeypoints", 0);
    let least = super::kernel::real(this, "minimumColorValue", 0.0);
    states::record(command_buffer, &[], &[counts, points], &[source], move || {
        let Some(surface) = Surface::of_texture(source) else {
            return;
        };
        let picture = surface.read();
        for (index, region) in regions.iter().enumerate() {
            let [left, top, width, height] = inside(Some(*region), &picture);
            let mut found = Vec::new();
            let mut count = 0u32;
            for y in top..top + height {
                for x in left..left + width {
                    let value = picture.get(0, x, y, 0);
                    if value >= least && (count as usize) < most {
                        // A pair of 16-bit coordinates, then the pixel's value.
                        found.extend_from_slice(&(x as u16).to_le_bytes());
                        found.extend_from_slice(&(y as u16).to_le_bytes());
                        found.extend_from_slice(&value.to_le_bytes());
                        count += 1;
                    }
                }
            }
            metal::write_buffer_bytes(counts, counts_offset + index * 4, &count.to_le_bytes());
            metal::write_buffer_bytes(points, points_offset + index * most * 8, &found);
        }
    });
}

extern "C" fn init_copy(this: Id, _: Sel, device: Id, layout: usize) -> Id {
    start(this, device);
    property_set(this, "dataLayout", layout as u64);
    this
}

extern "C" fn matrix_origin(this: Id, _: Sel) -> MetalOrigin {
    let kept = numbers(this, "transform");
    let read = |index: usize| kept.get(index).map_or(0, |&value| value as usize);
    MetalOrigin {
        x: read(0),
        y: read(1),
        z: read(2),
    }
}

extern "C" fn set_matrix_origin(this: Id, _: Sel, origin: MetalOrigin) {
    keep_numbers(
        this,
        "transform",
        vec![origin.x as f32, origin.y as f32, origin.z as f32],
    );
}

/// The order an image's numbers take in one row of a matrix.
fn in_order(picture: &Picture, layout: usize) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
    let count = picture.width * picture.height * picture.channels;
    let (width, height, channels) = (picture.width, picture.height, picture.channels);
    (0..count).map(move |index| {
        if layout == CHANNELS_LAST {
            let pixel = index / channels;
            (pixel % width, pixel / width, index % channels)
        } else {
            let pixel = index % (width * height);
            (pixel % width, pixel / width, index / (width * height))
        }
    })
}

/// Writes each image as one row of the matrix, from the origin on.
fn copy_images(kernel: Id, command_buffer: Id, sources: Vec<Id>, matrix: Id) {
    let table = Table::of_matrix(matrix);
    let origin = matrix_origin(kernel, 0);
    let batch = whole(kernel, "destinationMatrixBatchIndex", 0);
    let layout = whole(kernel, "dataLayout", CHANNELS_LAST);
    let surfaces: Vec<Surface> = sources.iter().filter_map(|&image| images::surface(image)).collect();
    let held: Vec<Id> = surfaces.iter().map(|surface| surface.texture).collect();
    states::record(command_buffer, &[], &[table.buffer], &held, move || {
        let mut row = origin.x;
        for surface in &surfaces {
            let picture = surface.read();
            for image in 0..picture.images {
                let values: Vec<f32> = in_order(&picture, layout)
                    .map(|(x, y, channel)| picture.get(image, x, y, channel))
                    .collect();
                table.write_block(batch + origin.z, row, origin.y, &values, 1, values.len());
                row += 1;
            }
        }
    });
    sources.iter().for_each(|&image| images::note_read(image));
}

/// Fills each image from one row of the matrix.
fn fill_images(kernel: Id, command_buffer: Id, matrix: Id, destinations: Vec<Id>) {
    let table = Table::of_matrix(matrix);
    let origin = matrix_origin(kernel, 0);
    let batch = whole(kernel, "sourceMatrixBatchIndex", 0);
    let layout = whole(kernel, "dataLayout", CHANNELS_LAST);
    let surfaces: Vec<Surface> = destinations
        .iter()
        .filter_map(|&image| images::surface(image))
        .collect();
    let held: Vec<Id> = surfaces.iter().map(|surface| surface.texture).collect();
    states::record(command_buffer, &[table.buffer], &[], &held, move || {
        let values = table.read(batch + origin.z);
        let mut row = origin.x;
        for surface in &surfaces {
            let mut picture = Picture::new(surface.width, surface.height, surface.channels, surface.images);
            for image in 0..surface.images {
                let start = (row * table.columns + origin.y).min(values.len());
                let places: Vec<_> = in_order(&picture, layout).collect();
                for ((x, y, channel), &value) in places.into_iter().zip(&values[start..]) {
                    picture.set(image, x, y, channel, value);
                }
                row += 1;
            }
            surface.write(&picture, 0, 0);
        }
    });
    arrays::note_read(matrix);
}

extern "C" fn image_to_matrix(this: Id, _: Sel, command_buffer: Id, source: Id, matrix: Id) {
    copy_images(this, command_buffer, vec![source], matrix);
}

extern "C" fn images_to_matrix(this: Id, _: Sel, command_buffer: Id, sources: Id, matrix: Id) {
    copy_images(this, command_buffer, collections::array_items(sources), matrix);
}

extern "C" fn matrix_to_image(this: Id, _: Sel, command_buffer: Id, matrix: Id, destination: Id) {
    fill_images(this, command_buffer, matrix, vec![destination]);
}

extern "C" fn matrix_to_images(this: Id, _: Sel, command_buffer: Id, matrix: Id, destinations: Id) {
    fill_images(this, command_buffer, matrix, collections::array_items(destinations));
}
