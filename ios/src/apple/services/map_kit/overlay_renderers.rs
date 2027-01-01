//! MapKit overlay CoreGraphics path renderers and tile overlay renderer.
//!
//! Used by `super::overlays`. Uses `super::{overlays, TileOverlayPath, WORLD_SIDE}`,
//! `core_data::{collections, data, string}`, `graphics::{drawing, geometry}`,
//! `shared::{counted, properties}`, `apple_objects::runtime`, `apple_system::mach`, and `loader`.
//!
//! Main parts, in order: tile bitmap cache, renderer origin/point/rect conversion,
//! CoreGraphics drawing helpers, path/circle/polygon/polyline renderers, and tile overlay drawing.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use super::overlays::overlay_of;
use super::{TileOverlayPath, WORLD_SIDE};
use crate::apple::core_data::data;
use crate::apple::graphics::drawing::{color_rgba, decode, draw_image_in, make_image_shared, Bitmap};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader, BLOCK_HAS_COPY_DISPOSE};
use crate::loader::symbols;

type TileKey = (Id, isize, isize, isize);

const MAX_CACHED_TILES: usize = 128;
const MAX_TILE_DATA_BYTES: usize = 16 * 1024 * 1024;
const MAX_TILE_DIMENSION: usize = 2048;

#[derive(Default)]
struct TileCacheState {
    entries: HashMap<TileKey, Arc<Bitmap>>,
    order: VecDeque<TileKey>,
    in_flight: HashSet<TileKey>,
}

impl TileCacheState {
    fn insert(&mut self, key: TileKey, bitmap: Arc<Bitmap>) {
        if !self.entries.contains_key(&key) {
            while self.entries.len() >= MAX_CACHED_TILES {
                if let Some(oldest) = self.order.pop_front() {
                    self.entries.remove(&oldest);
                } else {
                    break;
                }
            }
            self.order.push_back(key);
        }
        self.entries.insert(key, bitmap);
    }

    fn evict_overlay(&mut self, overlay: Id) {
        self.entries.retain(|&(owner, _, _, _), _| owner != overlay);
        self.order.retain(|&(owner, _, _, _)| owner != overlay);
        self.in_flight.retain(|&(owner, _, _, _)| owner != overlay);
    }
}

static TILE_CACHE: Mutex<Option<TileCacheState>> = Mutex::new(None);

/// Removes all cached and in-flight tile entries belonging to `overlay`.
pub(super) fn evict_overlay_tiles(overlay: Id) {
    if let Some(cache) = TILE_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        cache.evict_overlay(overlay);
    }
}

fn renderer_origin(renderer: Id) -> Point {
    let overlay = property_get(renderer, "overlay").unwrap_or(0) as Id;
    overlay_of(overlay).map_or_else(Point::default, |data| data.bounding_rect.origin)
}

pub(super) extern "C" fn renderer_point_for_map_point(this: Id, _: Sel, map_point: Point) -> Point {
    let origin = renderer_origin(this);
    Point {
        x: map_point.x - origin.x,
        y: map_point.y - origin.y,
    }
}

pub(super) extern "C" fn renderer_map_point_for_point(this: Id, _: Sel, point: Point) -> Point {
    let origin = renderer_origin(this);
    Point {
        x: point.x + origin.x,
        y: point.y + origin.y,
    }
}

pub(super) extern "C" fn renderer_rect_for_map_rect(this: Id, _: Sel, map_rect: Rect) -> Rect {
    let origin = renderer_origin(this);
    Rect::new(
        map_rect.origin.x - origin.x,
        map_rect.origin.y - origin.y,
        map_rect.size.width,
        map_rect.size.height,
    )
}

pub(super) extern "C" fn renderer_map_rect_for_rect(this: Id, _: Sel, rect: Rect) -> Rect {
    let origin = renderer_origin(this);
    Rect::new(
        rect.origin.x + origin.x,
        rect.origin.y + origin.y,
        rect.size.width,
        rect.size.height,
    )
}

pub(super) extern "C" fn renderer_can_draw(_: Id, _: Sel, _map_rect: Rect, _zoom_scale: f64) -> bool {
    true
}

fn cg_call<F>(symbol: &str) -> Option<F> {
    let (address, _) = symbols::lookup(symbol)?;
    Some(unsafe { std::mem::transmute_copy(&address) })
}

fn apply_cg_color(context: Id, color_object: Id, fill: bool, alpha_scale: f64) {
    let Some(rgba) = color_rgba(color_object) else { return };
    let symbol = if fill {
        "_CGContextSetRGBFillColor"
    } else {
        "_CGContextSetRGBStrokeColor"
    };
    if let Some(setter) = cg_call::<extern "C" fn(Id, f64, f64, f64, f64)>(symbol) {
        setter(
            context,
            rgba[0],
            rgba[1],
            rgba[2],
            (rgba[3] * alpha_scale).clamp(0.0, 1.0),
        );
    }
}

fn draw_points_path(context: Id, origin: Point, points: &[Point], close: bool) {
    if points.is_empty() {
        return;
    }
    let Some(move_to) = cg_call::<extern "C" fn(Id, f64, f64)>("_CGContextMoveToPoint") else {
        return;
    };
    let Some(line_to) = cg_call::<extern "C" fn(Id, f64, f64)>("_CGContextAddLineToPoint") else {
        return;
    };
    move_to(context, points[0].x - origin.x, points[0].y - origin.y);
    for point in points.iter().skip(1) {
        line_to(context, point.x - origin.x, point.y - origin.y);
    }
    if close {
        if let Some(close_path) = cg_call::<extern "C" fn(Id)>("_CGContextClosePath") {
            close_path(context);
        }
    }
}

pub(super) extern "C" fn path_apply_stroke(this: Id, _: Sel, context: Id, zoom_scale: f64) {
    let alpha = property_get(this, "alpha").map_or(1.0, f64::from_bits);
    let stroke_color = property_get(this, "strokeColor").unwrap_or(0) as Id;
    if stroke_color != 0 {
        apply_cg_color(context, stroke_color, false, alpha);
    }
    let width = property_get(this, "lineWidth").map_or(0.0, f64::from_bits);
    let effective = if width > 0.0 {
        width / zoom_scale.max(1.0e-6)
    } else {
        2.0 / zoom_scale.max(1.0e-6)
    };
    if let Some(set_width) = cg_call::<extern "C" fn(Id, f64)>("_CGContextSetLineWidth") {
        set_width(context, effective);
    }
}

pub(super) extern "C" fn path_apply_fill(this: Id, _: Sel, context: Id, _zoom_scale: f64) {
    let alpha = property_get(this, "alpha").map_or(1.0, f64::from_bits);
    let fill_color = property_get(this, "fillColor").unwrap_or(0) as Id;
    if fill_color != 0 {
        apply_cg_color(context, fill_color, true, alpha);
    }
}

pub(super) extern "C" fn path_stroke(_: Id, _: Sel, path: Id, context: Id) {
    if path != 0 {
        if let Some(add_path) = cg_call::<extern "C" fn(Id, Id)>("_CGContextAddPath") {
            add_path(context, path);
        }
    }
    if let Some(stroke) = cg_call::<extern "C" fn(Id)>("_CGContextStrokePath") {
        stroke(context);
    }
}

pub(super) extern "C" fn path_fill(_: Id, _: Sel, path: Id, context: Id) {
    if path != 0 {
        if let Some(add_path) = cg_call::<extern "C" fn(Id, Id)>("_CGContextAddPath") {
            add_path(context, path);
        }
    }
    if let Some(fill) = cg_call::<extern "C" fn(Id)>("_CGContextEOFillPath") {
        fill(context);
    }
}

pub(super) extern "C" fn renderer_draw(this: Id, _: Sel, map_rect: Rect, zoom_scale: f64, context: Id) {
    if context == 0 {
        return;
    }
    let overlay = property_get(this, "overlay").unwrap_or(0) as Id;
    if overlay == 0 {
        return;
    }
    if runtime::is_kind_of(overlay, runtime::class_named("MKTileOverlay")) {
        draw_tile_overlay(overlay, map_rect, zoom_scale, context);
        return;
    }
    let Some(data) = overlay_of(overlay) else { return };
    let origin = data.bounding_rect.origin;
    let fill_color = property_get(this, "fillColor").unwrap_or(0) as Id;
    let stroke_color = property_get(this, "strokeColor").unwrap_or(0) as Id;
    let is_circle = runtime::is_kind_of(overlay, runtime::class_named("MKCircle"));
    let is_polygon = runtime::is_kind_of(overlay, runtime::class_named("MKPolygon"));
    let is_multi_polygon = runtime::is_kind_of(overlay, runtime::class_named("MKMultiPolygon"));
    let is_multi_polyline = runtime::is_kind_of(overlay, runtime::class_named("MKMultiPolyline"));

    let add_geometry = || {
        if let Some(begin) = cg_call::<extern "C" fn(Id)>("_CGContextBeginPath") {
            begin(context);
        }
        if is_circle {
            if let Some(add_ellipse) = cg_call::<extern "C" fn(Id, Rect)>("_CGContextAddEllipseInRect") {
                add_ellipse(
                    context,
                    Rect::new(0.0, 0.0, data.bounding_rect.size.width, data.bounding_rect.size.height),
                );
            }
        } else if is_polygon {
            draw_points_path(context, origin, &data.points, true);
            for &hole in &data.interior_polygons {
                if let Some(hole_data) = overlay_of(hole) {
                    draw_points_path(context, origin, &hole_data.points, true);
                }
            }
        } else if is_multi_polygon || is_multi_polyline {
            for &child in &data.children {
                if let Some(child_data) = overlay_of(child) {
                    draw_points_path(context, origin, &child_data.points, is_multi_polygon);
                }
            }
        } else {
            draw_points_path(context, origin, &data.points, false);
        }
    };

    if fill_color != 0 && (is_circle || is_polygon || is_multi_polygon) {
        add_geometry();
        path_apply_fill(this, 0, context, zoom_scale);
        if let Some(fill) = cg_call::<extern "C" fn(Id)>("_CGContextEOFillPath") {
            fill(context);
        }
    }
    if stroke_color != 0 {
        add_geometry();
        path_apply_stroke(this, 0, context, zoom_scale);
        if let Some(stroke) = cg_call::<extern "C" fn(Id)>("_CGContextStrokePath") {
            stroke(context);
        }
    }
}

fn draw_tile_overlay(overlay: Id, map_rect: Rect, zoom_scale: f64, context: Id) {
    let min_z = property_get(overlay, "minimumZ").unwrap_or(0) as isize;
    let max_z = property_get(overlay, "maximumZ").unwrap_or(21) as isize;
    let z = ((zoom_scale.max(1.0 / WORLD_SIDE).log2() + 20.0).round() as isize).clamp(min_z, max_z.max(min_z));
    let tiles_across = 1isize.checked_shl(z.clamp(0, 20) as u32).unwrap_or(1);
    let tile_world = WORLD_SIDE / tiles_across as f64;
    let min_x = (map_rect.origin.x / tile_world).floor().max(0.0) as isize;
    let max_x = ((map_rect.origin.x + map_rect.size.width) / tile_world)
        .floor()
        .min((tiles_across - 1) as f64) as isize;
    let min_y = (map_rect.origin.y / tile_world).floor().max(0.0) as isize;
    let max_y = ((map_rect.origin.y + map_rect.size.height) / tile_world)
        .floor()
        .min((tiles_across - 1) as f64) as isize;

    for tile_y in min_y..=max_y.min(min_y + 16) {
        for tile_x in min_x..=max_x.min(min_x + 16) {
            let key = (overlay, tile_x, tile_y, z);
            let (cached, already_loading) = {
                let mut guard = TILE_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let cache = guard.get_or_insert_with(TileCacheState::default);
                if let Some(existing) = cache.entries.get(&key).cloned() {
                    (Some(existing), false)
                } else if cache.in_flight.contains(&key) {
                    (None, true)
                } else {
                    cache.in_flight.insert(key);
                    (None, false)
                }
            };
            let bitmap = match cached {
                Some(existing) => Some(existing),
                None if already_loading => None,
                None => fetch_tile_bitmap(
                    overlay,
                    key,
                    TileOverlayPath {
                        x: tile_x,
                        y: tile_y,
                        z,
                        content_scale_factor: 1.0,
                    },
                ),
            };
            if let Some(bitmap) = bitmap {
                let image = make_image_shared(bitmap);
                if image != 0 {
                    let dest = Rect::new(
                        tile_x as f64 * tile_world,
                        tile_y as f64 * tile_world,
                        tile_world,
                        tile_world,
                    );
                    draw_image_in(context, dest, image);
                    counted::release(image);
                }
            }
        }
    }
}

struct TileFetchTarget {
    key: TileKey,
    immediate: Mutex<Option<Arc<Bitmap>>>,
}

#[repr(C)]
struct TileResultBlock {
    header: BlockHeader,
    target: *const TileFetchTarget,
}

extern "C" fn tile_result_copy(destination: *mut BlockHeader, source: *mut BlockHeader) {
    unsafe {
        let source_pointer = (*(source as *const TileResultBlock)).target;
        if !source_pointer.is_null() {
            Arc::increment_strong_count(source_pointer);
        }
        (*(destination as *mut TileResultBlock)).target = source_pointer;
    }
}

extern "C" fn tile_result_dispose(block: *mut BlockHeader) {
    unsafe {
        let pointer = (*(block as *mut TileResultBlock)).target;
        (*(block as *mut TileResultBlock)).target = std::ptr::null();
        if !pointer.is_null() {
            drop(Arc::from_raw(pointer));
        }
    }
}

extern "C" fn tile_result_invoke(block: *mut TileResultBlock, image_data: Id, _error: Id) {
    let target_pointer = unsafe { (*block).target };
    if target_pointer.is_null() {
        return;
    }
    let target = unsafe { &*target_pointer };
    let decoded = if image_data != 0 {
        let bytes = data::bytes(image_data);
        if bytes.len() <= MAX_TILE_DATA_BYTES {
            decode(&bytes)
                .map(|(bitmap, _)| bitmap)
                .filter(|bitmap| bitmap.width <= MAX_TILE_DIMENSION && bitmap.height <= MAX_TILE_DIMENSION)
                .map(Arc::new)
        } else {
            None
        }
    } else {
        None
    };
    {
        let mut guard = TILE_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let cache = guard.get_or_insert_with(TileCacheState::default);
        cache.in_flight.remove(&target.key);
        if let Some(ref bitmap) = decoded {
            cache.insert(target.key, Arc::clone(bitmap));
        }
    }
    if let Some(bitmap) = decoded {
        *target.immediate.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(bitmap);
    }
}

fn tile_result_descriptor() -> *const [usize; 4] {
    static DESCRIPTOR: std::sync::OnceLock<[usize; 4]> = std::sync::OnceLock::new();
    DESCRIPTOR.get_or_init(|| {
        [
            0,
            std::mem::size_of::<TileResultBlock>(),
            tile_result_copy as usize,
            tile_result_dispose as usize,
        ]
    }) as *const [usize; 4]
}

fn fetch_tile_bitmap(overlay: Id, key: TileKey, path: TileOverlayPath) -> Option<Arc<Bitmap>> {
    let load_sel = runtime::sel("loadTileAtPath:result:");
    let Some(implementation) = runtime::imp_for(overlay, load_sel) else {
        if let Some(cache) = TILE_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
        {
            cache.in_flight.remove(&key);
        }
        return None;
    };
    let target = Arc::new(TileFetchTarget {
        key,
        immediate: Mutex::new(None),
    });
    let mut stack_block = TileResultBlock {
        header: BlockHeader {
            isa: crate::apple_system::mach::stack_block_class(),
            flags: BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: tile_result_invoke as usize,
            descriptor: tile_result_descriptor(),
        },
        target: Arc::as_ptr(&target),
    };
    let heap_block = block_copy(&mut stack_block.header as *mut BlockHeader);
    if heap_block.is_null() {
        if let Some(cache) = TILE_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
        {
            cache.in_flight.remove(&key);
        }
        return None;
    }
    let call: extern "C" fn(Id, Sel, TileOverlayPath, usize) = unsafe { std::mem::transmute(implementation) };
    call(overlay, load_sel, path, heap_block as usize);
    block_release(heap_block);
    let immediate = target
        .immediate
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    immediate
}

pub(super) extern "C" fn gradient_set_colors(this: Id, _: Sel, colors: Id, locations: Id) {
    property_set_object(this, "colors", colors);
    property_set_object(this, "locations", locations);
}
