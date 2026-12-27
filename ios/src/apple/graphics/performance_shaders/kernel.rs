//! `MPSKernel`, `MPSUnaryImageKernel` and `MPSBinaryImageKernel`: what every image filter shares.
//!
//! Used by every kernel file here. Uses `super::{picture, images}`, `graphics::metal` to run the work in
//! its turn on the command buffer, and `apple::shared` for the classes.
//!
//! A kernel class gives a `Maker`: from the kernel's settings at the time of encoding it builds the
//! `Filter` that later computes the destination from the sources.
//!
//! Main parts, in order: `Frame`, the types of filters, class definition, the settings every kernel keeps,
//! encoding, and the methods of the base classes with their copying and archiving.

use std::sync::{Arc, Mutex, PoisonError};

use rustc_hash::FxHashMap;

use super::images;
use super::picture::{Edge, Picture, Surface};
use super::states;
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::metal::{self, MetalRegion, MetalSize};
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::properties::{property_get, property_set, property_set_object, stored_properties};
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

mod copying;
use copying::*;

/// How a filter's output lies against its sources.
#[derive(Clone, Copy, Default)]
pub(super) struct Frame {
    /// The source place read for the first pixel written, for the first and second source.
    pub offset: [[isize; 2]; 2],
    pub edge: [Edge; 2],
    /// Where the rectangle written begins in the destination.
    pub corner: [usize; 2],
    pub destination: [usize; 2],
    /// Whether the primary source or destination is a single-channel (monochrome) surface.
    pub source_monochrome: bool,
    pub destination_monochrome: bool,
}

/// Computes the destination rectangle from the sources.
pub(super) type Filter = Box<dyn Fn(&[Picture], &mut Picture, &Frame) + Send + Sync>;
/// Builds a kernel's filter from its settings.
pub(super) type Maker = fn(Id) -> Filter;

/// `MPSOffset`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Offset {
    pub x: isize,
    pub y: isize,
    pub z: isize,
}

/// `MPSRegion`: an origin and a size in `double`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct RealRegion {
    pub origin: [f64; 3],
    pub size: [f64; 3],
}

#[derive(Default, Clone, Copy)]
struct Places {
    offset: Offset,
    secondary_offset: Offset,
    /// `None` until set: all of the destination (`MPSRectNoClip`).
    clip: Option<MetalRegion>,
}

static PLACES: PerObject<Places> = PerObject::new();
/// The lists of numbers kernels keep: weights, matrices, colors.
static NUMBERS: PerObject<FxHashMap<&'static str, Arc<Vec<f32>>>> = PerObject::new();
static MAKERS: Mutex<Option<FxHashMap<Class, Maker>>> = Mutex::new(None);

/// What the kernel files keep besides, to be copied along with a kernel.
static CARRIERS: Mutex<Vec<fn(Id, Id)>> = Mutex::new(Vec::new());

/// Has copies of kernels also get what `carrier` copies.
pub(super) fn also_carry(carrier: fn(Id, Id)) {
    CARRIERS.lock().unwrap_or_else(PoisonError::into_inner).push(carrier);
}

/// Every class this framework defines has one of these, so copying and ending work alike.
pub(super) fn kernel_class(
    name: &'static str,
    parent: &'static str,
    properties: &'static [(&'static str, Kind)],
) -> Class {
    describe(&[Described {
        name,
        parent,
        properties,
        ..BARE
    }]);
    let class = runtime::class_named(name);
    type_ids::bind_counted_class(class);
    if !properties.is_empty() {
        methods(
            class,
            &[
                ("copyWithZone:", copy as usize),
                ("mutableCopyWithZone:", copy as usize),
            ],
        );
    }
    class
}

/// Has `class` (and what builds on it) compute with the filters `maker` builds.
pub(super) fn set_maker(class: Class, maker: Maker) {
    MAKERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(FxHashMap::default)
        .insert(class, maker);
}

fn maker_of(kernel: Id) -> Option<Maker> {
    let mut class = runtime::lock().class_of(kernel);
    let makers = MAKERS.lock().unwrap_or_else(PoisonError::into_inner);
    let makers = makers.as_ref()?;
    while class != 0 {
        if let Some(&maker) = makers.get(&class) {
            return Some(maker);
        }
        class = runtime::lock()
            .classes
            .get(&class)
            .map_or(0, |record| record.superclass);
    }
    None
}

/// Keeps a list of numbers for `kernel` under `key`.
pub(super) fn keep_numbers(kernel: Id, key: &'static str, numbers: Vec<f32>) {
    NUMBERS.with(kernel, |lists| {
        lists.insert(key, Arc::new(numbers));
    });
}

/// The list kept under `key`, empty when none was.
pub(super) fn numbers(kernel: Id, key: &'static str) -> Arc<Vec<f32>> {
    NUMBERS
        .read(kernel, |lists| lists.get(key).cloned())
        .flatten()
        .unwrap_or_default()
}

/// Reads `count` floats a game keeps at `pointer`.
pub(super) fn floats_at(pointer: *const f32, count: usize) -> Vec<f32> {
    if pointer.is_null() {
        return Vec::new();
    }
    // SAFETY: the method's caller gives `count` numbers.
    (0..count)
        .map(|index| unsafe { pointer.add(index).read_unaligned() })
        .collect()
}

pub(super) fn whole(object: Id, key: &'static str, usual: usize) -> usize {
    property_get(object, key).map_or(usual, |value| value as usize)
}

/// A `float` setting, kept as the described classes keep them.
pub(super) fn real(object: Id, key: &'static str, usual: f32) -> f32 {
    property_get(object, key).map_or(usual, |bits| f64::from_bits(bits) as f32)
}

pub(super) fn set_real(object: Id, key: &'static str, value: f32) {
    property_set(object, key, f64::from(value).to_bits());
}

/// Ends the start every kernel's `init…` shares: counts the kernel and keeps its device.
pub(super) fn start(this: Id, device: Id) -> Id {
    if this == 0 {
        return 0;
    }
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    property_set_object(this, "device", device);
    this
}

/// How far a kernel reads around a pixel, for `sourceRegionForDestinationSize:`.
pub(super) fn set_reach(kernel: Id, across: usize, down: usize) {
    property_set(kernel, "reachAcross", across as u64);
    property_set(kernel, "reachDown", down as u64);
}

/// The part of the destination a kernel writes.
pub(super) fn clipped(kernel: Id, width: usize, height: usize) -> (usize, usize, usize, usize) {
    let clip = PLACES.read(kernel, |places| places.clip).flatten();
    let Some(clip) = clip else {
        return (0, 0, width, height);
    };
    let left = clip.origin.x.min(width);
    let top = clip.origin.y.min(height);
    (
        left,
        top,
        clip.size.width.min(width - left),
        clip.size.height.min(height - top),
    )
}

/// The kernel's offset and, for two sources, the second one's.
pub(super) fn offsets(kernel: Id) -> [[isize; 2]; 2] {
    PLACES
        .read(kernel, |places| {
            [
                [places.offset.x, places.offset.y],
                [places.secondary_offset.x, places.secondary_offset.y],
            ]
        })
        .unwrap_or_default()
}

fn is_monochrome(surface: &Surface) -> bool {
    if surface.channels <= 1 {
        return true;
    }
    surface.channels == 4 && super::texels::Layout::of(surface.format).is_some_and(|layout| layout.channels() == 1)
}

fn frame(kernel: Id, corner: [usize; 2], destination: [usize; 2], sources: &[Surface], target: &Surface) -> Frame {
    Frame {
        corner,
        destination,
        offset: offsets(kernel),
        edge: [
            Edge::from_mode(whole(kernel, "edgeMode", whole(kernel, "primaryEdgeMode", 0))),
            Edge::from_mode(whole(kernel, "secondaryEdgeMode", 0)),
        ],
        source_monochrome: sources.first().is_some_and(is_monochrome),
        destination_monochrome: is_monochrome(target),
    }
}

/// Records a kernel's work: the sources are read and the destination written when its turn comes.
pub(super) fn encode(kernel: Id, command_buffer: Id, sources: Vec<Surface>, destination: Surface) {
    let Some(maker) = maker_of(kernel) else {
        return;
    };
    let (left, top, width, height) = clipped(kernel, destination.width, destination.height);
    if width == 0 || height == 0 {
        return;
    }
    let filter = maker(kernel);
    let frame = frame(
        kernel,
        [left, top],
        [destination.width, destination.height],
        &sources,
        &destination,
    );
    let mut held: Vec<Id> = sources.iter().map(|source| source.texture).collect();
    held.push(destination.texture);
    states::record(command_buffer, &[], &[], &held, move || {
        let pictures: Vec<Picture> = sources.iter().map(Surface::read).collect();
        let mut output = Picture::new(width, height, destination.channels, destination.images);
        filter(&pictures, &mut output, &frame);
        destination.write(&output, left, top);
    });
}

/// Encodes from images, one after another for those that are several.
pub(super) fn encode_images(kernel: Id, command_buffer: Id, sources: &[Id], destination: Id) {
    let surfaces: Vec<Surface> = sources.iter().filter_map(|&image| images::surface(image)).collect();
    let Some(mut destination_surface) = images::surface(destination) else {
        return;
    };
    if surfaces.len() != sources.len() {
        return;
    }
    let images_count = surfaces
        .iter()
        .map(|surface| surface.images)
        .fold(destination_surface.images, usize::min);
    destination_surface.images = images_count.max(1);
    encode(kernel, command_buffer, surfaces, destination_surface);
    sources.iter().for_each(|&image| images::note_read(image));
}

fn encode_textures(kernel: Id, command_buffer: Id, sources: &[Id], destination: Id) {
    let surfaces: Vec<Surface> = sources
        .iter()
        .filter_map(|&texture| Surface::of_texture(texture))
        .collect();
    match Surface::of_texture(destination) {
        Some(destination) if surfaces.len() == sources.len() => encode(kernel, command_buffer, surfaces, destination),
        _ => {}
    }
}

pub(super) fn register() {
    let kernel = kernel_class("MPSKernel", "NSObject", &[]);
    methods(
        kernel,
        &[
            ("init", init as usize),
            ("initWithDevice:", init_with_device as usize),
            ("initWithCoder:", init_with_coder_alone as usize),
            ("initWithCoder:device:", init_with_coder as usize),
            ("encodeWithCoder:", encode_with_coder as usize),
            ("copyWithZone:", copy as usize),
            ("copyWithZone:device:", copy_for_device as usize),
            ("device", device as usize),
            ("label", label as usize),
            ("setLabel:", set_label as usize),
            ("options", options as usize),
            ("setOptions:", set_options as usize),
        ],
    );
    class_methods(kernel, &[("supportsSecureCoding", class_yes as usize)]);
    let unary = kernel_class("MPSUnaryImageKernel", "MPSKernel", &[]);
    methods(
        unary,
        &[
            ("offset", offset as usize),
            ("setOffset:", set_offset as usize),
            ("clipRect", clip as usize),
            ("setClipRect:", set_clip as usize),
            ("edgeMode", edge_mode as usize),
            ("setEdgeMode:", set_edge_mode as usize),
            ("sourceRegionForDestinationSize:", source_region as usize),
            (
                "encodeToCommandBuffer:sourceTexture:destinationTexture:",
                unary_textures as usize,
            ),
            (
                "encodeToCommandBuffer:inPlaceTexture:fallbackCopyAllocator:",
                unary_in_place as usize,
            ),
            (
                "encodeToCommandBuffer:sourceImage:destinationImage:",
                unary_images as usize,
            ),
            (
                "encodeBatchToCommandBuffer:sourceImages:destinationImages:",
                unary_batch as usize,
            ),
        ],
    );
    let binary = kernel_class("MPSBinaryImageKernel", "MPSKernel", &[]);
    methods(
        binary,
        &[
            ("primaryOffset", offset as usize),
            ("setPrimaryOffset:", set_offset as usize),
            ("secondaryOffset", secondary_offset as usize),
            ("setSecondaryOffset:", set_secondary_offset as usize),
            ("primaryEdgeMode", primary_edge_mode as usize),
            ("setPrimaryEdgeMode:", set_primary_edge_mode as usize),
            ("secondaryEdgeMode", secondary_edge_mode as usize),
            ("setSecondaryEdgeMode:", set_secondary_edge_mode as usize),
            ("clipRect", clip as usize),
            ("setClipRect:", set_clip as usize),
            ("primarySourceRegionForDestinationSize:", source_region as usize),
            ("secondarySourceRegionForDestinationSize:", source_region as usize),
            (
                "encodeToCommandBuffer:primaryTexture:secondaryTexture:destinationTexture:",
                binary_textures as usize,
            ),
            (
                "encodeToCommandBuffer:inPlacePrimaryTexture:secondaryTexture:fallbackCopyAllocator:",
                binary_in_first as usize,
            ),
            (
                "encodeToCommandBuffer:primaryTexture:inPlaceSecondaryTexture:fallbackCopyAllocator:",
                binary_in_second as usize,
            ),
            (
                "encodeToCommandBuffer:primaryImage:secondaryImage:destinationImage:",
                binary_images as usize,
            ),
            (
                "encodeBatchToCommandBuffer:primaryImages:secondaryImages:destinationImages:",
                binary_batch as usize,
            ),
        ],
    );
    runtime::on_object_finished(|object| {
        PLACES.forget(object);
        NUMBERS.forget(object);
    });
}

pub(super) fn keep_offset(kernel: Id, value: Offset) {
    PLACES.with(kernel, |places| places.offset = value);
}

pub(super) fn keep_clip(kernel: Id, region: MetalRegion) {
    PLACES.with(kernel, |places| places.clip = Some(region));
}

/// The clip rectangle, or `MPSRectNoClip` while none is set.
pub(super) fn clip_of(kernel: Id) -> MetalRegion {
    PLACES
        .read(kernel, |places| places.clip)
        .flatten()
        .unwrap_or(MetalRegion {
            origin: Default::default(),
            size: MetalSize {
                width: usize::MAX,
                height: usize::MAX,
                depth: usize::MAX,
            },
        })
}

extern "C" fn class_yes(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    start(this, metal::system_default_device())
}

extern "C" fn init_with_device(this: Id, _: Sel, device: Id) -> Id {
    start(this, device)
}

extern "C" fn device(this: Id, _: Sel) -> Id {
    property_get(this, "device").unwrap_or(0) as Id
}

extern "C" fn label(this: Id, _: Sel) -> Id {
    property_get(this, "label").unwrap_or(0) as Id
}

extern "C" fn set_label(this: Id, _: Sel, text: Id) {
    property_set_object(this, "label", text);
}

extern "C" fn options(this: Id, _: Sel) -> usize {
    whole(this, "options", 0)
}

extern "C" fn set_options(this: Id, _: Sel, value: usize) {
    property_set(this, "options", value as u64);
}

extern "C" fn offset(this: Id, _: Sel) -> Offset {
    PLACES.read(this, |places| places.offset).unwrap_or_default()
}

extern "C" fn set_offset(this: Id, _: Sel, value: Offset) {
    PLACES.with(this, |places| places.offset = value);
}

extern "C" fn secondary_offset(this: Id, _: Sel) -> Offset {
    PLACES.read(this, |places| places.secondary_offset).unwrap_or_default()
}

extern "C" fn set_secondary_offset(this: Id, _: Sel, value: Offset) {
    PLACES.with(this, |places| places.secondary_offset = value);
}

extern "C" fn clip(this: Id, _: Sel) -> MetalRegion {
    clip_of(this)
}

extern "C" fn set_clip(this: Id, _: Sel, value: MetalRegion) {
    keep_clip(this, value);
}

extern "C" fn edge_mode(this: Id, _: Sel) -> usize {
    whole(this, "edgeMode", 0)
}

extern "C" fn set_edge_mode(this: Id, _: Sel, mode: usize) {
    property_set(this, "edgeMode", mode as u64);
}

extern "C" fn primary_edge_mode(this: Id, _: Sel) -> usize {
    whole(this, "primaryEdgeMode", 0)
}

extern "C" fn set_primary_edge_mode(this: Id, _: Sel, mode: usize) {
    property_set(this, "primaryEdgeMode", mode as u64);
}

extern "C" fn secondary_edge_mode(this: Id, _: Sel) -> usize {
    whole(this, "secondaryEdgeMode", 0)
}

extern "C" fn set_secondary_edge_mode(this: Id, _: Sel, mode: usize) {
    property_set(this, "secondaryEdgeMode", mode as u64);
}

extern "C" fn source_region(this: Id, _: Sel, size: MetalSize) -> RealRegion {
    let [across, down] = [whole(this, "reachAcross", 0), whole(this, "reachDown", 0)];
    let offset = offset(this, 0);
    RealRegion {
        origin: [
            (offset.x - across as isize) as f64,
            (offset.y - down as isize) as f64,
            offset.z as f64,
        ],
        size: [
            (size.width + 2 * across) as f64,
            (size.height + 2 * down) as f64,
            size.depth as f64,
        ],
    }
}

extern "C" fn unary_textures(this: Id, _: Sel, command_buffer: Id, source: Id, destination: Id) {
    encode_textures(this, command_buffer, &[source], destination);
}

/// The source is read whole before anything is written, so working in place needs no copy.
extern "C" fn unary_in_place(this: Id, _: Sel, command_buffer: Id, texture: *mut Id, _allocator: usize) -> bool {
    if texture.is_null() {
        return false;
    }
    // SAFETY: the caller passes where its texture is.
    let texture = unsafe { *texture };
    encode_textures(this, command_buffer, &[texture], texture);
    true
}

extern "C" fn unary_images(this: Id, _: Sel, command_buffer: Id, source: Id, destination: Id) {
    encode_images(this, command_buffer, &[source], destination);
}

extern "C" fn unary_batch(this: Id, _: Sel, command_buffer: Id, sources: Id, destinations: Id) {
    let destinations = collections::array_items(destinations);
    for (source, destination) in collections::array_items(sources).into_iter().zip(destinations) {
        encode_images(this, command_buffer, &[source], destination);
    }
}

extern "C" fn binary_textures(this: Id, _: Sel, command_buffer: Id, first: Id, second: Id, destination: Id) {
    encode_textures(this, command_buffer, &[first, second], destination);
}

extern "C" fn binary_in_first(
    this: Id,
    _: Sel,
    command_buffer: Id,
    first: *mut Id,
    second: Id,
    _allocator: usize,
) -> bool {
    if first.is_null() {
        return false;
    }
    // SAFETY: the caller passes where its texture is.
    let first = unsafe { *first };
    encode_textures(this, command_buffer, &[first, second], first);
    true
}

extern "C" fn binary_in_second(
    this: Id,
    _: Sel,
    command_buffer: Id,
    first: Id,
    second: *mut Id,
    _allocator: usize,
) -> bool {
    if second.is_null() {
        return false;
    }
    // SAFETY: the caller passes where its texture is.
    let second = unsafe { *second };
    encode_textures(this, command_buffer, &[first, second], second);
    true
}

extern "C" fn binary_images(this: Id, _: Sel, command_buffer: Id, first: Id, second: Id, destination: Id) {
    encode_images(this, command_buffer, &[first, second], destination);
}

extern "C" fn binary_batch(this: Id, _: Sel, command_buffer: Id, firsts: Id, seconds: Id, destinations: Id) {
    let seconds = collections::array_items(seconds);
    let destinations = collections::array_items(destinations);
    let pairs = collections::array_items(firsts).into_iter().zip(seconds);
    for ((first, second), destination) in pairs.zip(destinations) {
        encode_images(this, command_buffer, &[first, second], destination);
    }
}
