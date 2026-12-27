//! MapKit geodesic subdivision, ellipsoid scale math, and `MKTileOverlay` methods.
//!
//! Used by `super::overlays`. Uses `super::{call_nsobject_dealloc, coordinate_for, map_point_for,
//! overlay_renderers, Coordinate, TileOverlayPath, MAP_ERROR_DOMAIN, MAP_ERROR_SERVER_FAILURE,
//! WORLD_SIDE}`, `core_data::{data, string}`, `graphics::geometry::{Point, Rect, Size}`,
//! `shared::{counted, properties}`, `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: WGS-84 ellipsoid scale helper, spherical geodesic subdivision, and
//! `MKTileOverlay` template/loading/teardown handlers.

use std::f64::consts::PI;

use super::overlay_renderers::evict_overlay_tiles;
use super::{
    call_nsobject_dealloc, map_point_for, Coordinate, TileOverlayPath, MAP_ERROR_DOMAIN, MAP_ERROR_SERVER_FAILURE,
    WORLD_SIDE,
};
use crate::apple::core_data::{data, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const EQUATOR_RADIUS_METERS: f64 = 6_378_137.0;
const WGS84_FLATNESS: f64 = 1.0 / 298.257_223_563;
const MAX_TILE_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Meters per `MKMapPoint` at `latitude`, matching Apple's WGS-84 ellipsoid scale.
pub(super) fn meters_per_map_point_at(latitude: f64) -> f64 {
    let eccentricity_squared = WGS84_FLATNESS * (2.0 - WGS84_FLATNESS);
    let radians = latitude.clamp(-89.9, 89.9).to_radians();
    let share = 1.0 - eccentricity_squared * radians.sin().powi(2);
    let north_radius = EQUATOR_RADIUS_METERS * (1.0 - eccentricity_squared) / share.powf(1.5);
    (2.0 * PI * north_radius * radians.cos().abs()) / WORLD_SIDE
}

/// Spherical great-circle subdivision between consecutive WGS-84 coordinates.
pub(super) fn subdivide_geodesic(coords: &[Coordinate]) -> Vec<Point> {
    if coords.len() < 2 {
        return coords.iter().copied().map(map_point_for).collect();
    }
    let mut output = Vec::new();
    for pair in coords.windows(2) {
        let lat1 = pair[0].latitude.to_radians();
        let lon1 = pair[0].longitude.to_radians();
        let lat2 = pair[1].latitude.to_radians();
        let lon2 = pair[1].longitude.to_radians();
        let cos_angle = (lat1.sin() * lat2.sin() + lat1.cos() * lat2.cos() * (lon2 - lon1).cos()).clamp(-1.0, 1.0);
        let angle = cos_angle.acos();
        let steps = ((angle.to_degrees() * 2.0).ceil() as usize).clamp(2, 64);
        for step in 0..steps {
            let fraction = step as f64 / steps as f64;
            let coord = if angle < 1.0e-6 {
                Coordinate {
                    latitude: pair[0].latitude + (pair[1].latitude - pair[0].latitude) * fraction,
                    longitude: pair[0].longitude + (pair[1].longitude - pair[0].longitude) * fraction,
                }
            } else {
                let sin_total = angle.sin();
                let weight_one = ((1.0 - fraction) * angle).sin() / sin_total;
                let weight_two = (fraction * angle).sin() / sin_total;
                let vx = weight_one * lat1.cos() * lon1.cos() + weight_two * lat2.cos() * lon2.cos();
                let vy = weight_one * lat1.cos() * lon1.sin() + weight_two * lat2.cos() * lon2.sin();
                let vz = weight_one * lat1.sin() + weight_two * lat2.sin();
                Coordinate {
                    latitude: vz.atan2(vx.hypot(vy)).to_degrees(),
                    longitude: vy.atan2(vx).to_degrees(),
                }
            };
            output.push(map_point_for(coord));
        }
    }
    if let Some(&last) = coords.last() {
        output.push(map_point_for(last));
    }
    output
}

pub(super) extern "C" fn tile_init_template(this: Id, _: Sel, template: Id) -> Id {
    property_set_object(this, "URLTemplate", template);
    property_set(this, "tileSizeW", 256.0f64.to_bits());
    property_set(this, "tileSizeH", 256.0f64.to_bits());
    this
}

pub(super) extern "C" fn tile_size(this: Id, _: Sel) -> Size {
    Size {
        width: property_get(this, "tileSizeW").map_or(256.0, f64::from_bits),
        height: property_get(this, "tileSizeH").map_or(256.0, f64::from_bits),
    }
}

pub(super) extern "C" fn tile_set_size(this: Id, _: Sel, size: Size) {
    property_set(this, "tileSizeW", size.width.to_bits());
    property_set(this, "tileSizeH", size.height.to_bits());
}

pub(super) extern "C" fn tile_url_for_path(this: Id, _: Sel, path: TileOverlayPath) -> Id {
    let template = string::get(property_get(this, "URLTemplate").unwrap_or(0) as Id);
    if template.is_empty() {
        return 0;
    }
    let scale = path.content_scale_factor.max(1.0).round() as isize;
    let filled = template
        .replace("{x}", &path.x.to_string())
        .replace("{y}", &path.y.to_string())
        .replace("{z}", &path.z.to_string())
        .replace("{scale}", &scale.to_string());
    let text = counted::autorelease(string::make(&filled));
    runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[text])
}

pub(super) extern "C" fn tile_load_path(this: Id, _: Sel, path: TileOverlayPath, result_block: usize) {
    if result_block == 0 {
        return;
    }
    let url_sel = runtime::sel("URLForTilePath:");
    let url = match runtime::imp_for(this, url_sel) {
        Some(implementation) => {
            let call: extern "C" fn(Id, Sel, TileOverlayPath) -> Id = unsafe { std::mem::transmute(implementation) };
            call(this, url_sel, path)
        }
        None => 0,
    };
    let mut tile_data: Id = 0;
    let mut error_object: Id = 0;
    if url != 0 && runtime::send(url, "isFileURL", &[]) & 0xFF != 0 {
        let file_path = string::get(runtime::send(url, "path", &[]));
        match std::fs::metadata(&file_path) {
            Ok(meta) if meta.len() > MAX_TILE_FILE_BYTES => {
                error_object = counted::autorelease(crate::apple::services::extras::error(
                    MAP_ERROR_DOMAIN,
                    MAP_ERROR_SERVER_FAILURE,
                    "Tile image file exceeds size limit",
                ));
            }
            Ok(_) => match std::fs::read(&file_path) {
                Ok(bytes) => tile_data = counted::autorelease(data::make(&bytes)),
                Err(failure) => {
                    error_object = counted::autorelease(crate::apple::services::extras::error(
                        MAP_ERROR_DOMAIN,
                        MAP_ERROR_SERVER_FAILURE,
                        &failure.to_string(),
                    ));
                }
            },
            Err(failure) => {
                error_object = counted::autorelease(crate::apple::services::extras::error(
                    MAP_ERROR_DOMAIN,
                    MAP_ERROR_SERVER_FAILURE,
                    &failure.to_string(),
                ));
            }
        }
    } else {
        error_object = counted::autorelease(crate::apple::services::extras::error(
            MAP_ERROR_DOMAIN,
            MAP_ERROR_SERVER_FAILURE,
            "Map tile network loading is unavailable offline",
        ));
    }
    let invoke = unsafe { (*(result_block as *const BlockHeader)).invoke };
    let call: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
    call(result_block, tile_data, error_object);
}

pub(super) extern "C" fn tile_coordinate(_: Id, _: Sel) -> Coordinate {
    Coordinate {
        latitude: 0.0,
        longitude: 0.0,
    }
}

pub(super) extern "C" fn tile_bounding_rect(_: Id, _: Sel) -> Rect {
    Rect::new(0.0, 0.0, WORLD_SIDE, WORLD_SIDE)
}

pub(super) extern "C" fn tile_dealloc(this: Id, _: Sel) {
    evict_overlay_tiles(this);
    call_nsobject_dealloc(this);
}
