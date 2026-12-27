//! MapKit `MKGeoJSONDecoder`, `MKGeoJSONFeature`, and `MKDistanceFormatter`.
//!
//! Used by `super::register`. Uses `super::overlays`, `core_data::{collections, data, string}`,
//! `services::extras`, `shared::{counted, described, object, properties}`, and `apple_objects`.
//!
//! Main parts, in order: class tables, `register`, RFC 7946 GeoJSON decoding into `MK*` overlays
//! and features, and metric/imperial `MKDistanceFormatter` formatting and parsing.

use super::overlays::{make_multipoint_from_coords, make_polygon_from_coords, make_polyline_from_coords};
use super::{Coordinate, MAP_ERROR_DECODING_FAILED, MAP_ERROR_DOMAIN};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const METERS_PER_MILE: f64 = 1609.344;
const METERS_PER_FOOT: f64 = 0.3048;
const METERS_PER_YARD: f64 = 0.9144;
const UNITS_METRIC: isize = 1;
const UNITS_IMPERIAL: isize = 2;
const UNITS_IMPERIAL_YARDS: isize = 3;
const STYLE_ABBREVIATED: isize = 1;
const STYLE_FULL: isize = 2;
const MAX_GEOJSON_BYTES: usize = 32 * 1024 * 1024;
const MAX_GEOJSON_DEPTH: usize = 32;
const MAX_GEOJSON_COORDS: usize = 1_000_000;

const CLASSES: &[Described] = &[
    Described {
        name: "MKGeoJSONDecoder",
        ..BARE
    },
    Described {
        name: "MKGeoJSONFeature",
        properties: &[
            ("identifier", Kind::Copied),
            ("properties", Kind::Copied),
            ("geometry", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "MKDistanceFormatter",
        parent: "NSFormatter",
        properties: &[
            ("locale", Kind::Copied),
            ("units", Kind::Whole(0)),
            ("unitStyle", Kind::Whole(0)),
        ],
        ..BARE
    },
];

/// Registers `MKGeoJSONDecoder`, `MKGeoJSONFeature`, and `MKDistanceFormatter`.
pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("MKGeoJSONDecoder"),
        &[("geoJSONObjectsWithData:error:", decode_geojson as usize)],
    );
    methods(
        runtime::class_named("MKDistanceFormatter"),
        &[
            ("stringFromDistance:", format_distance as usize),
            ("distanceFromString:", parse_distance as usize),
        ],
    );
}

fn json_object_from_data(raw_data: Id, error_out: *mut Id) -> Id {
    let json_class = runtime::class_named("NSJSONSerialization");
    runtime::send(
        json_class,
        "JSONObjectWithData:options:error:",
        &[raw_data, 0, error_out as usize],
    )
}

fn dict_lookup(dictionary: Id, key_name: &str) -> Id {
    if dictionary == 0 {
        return 0;
    }
    let key = counted::autorelease(string::make(key_name));
    runtime::send(dictionary, "objectForKey:", &[key])
}

fn read_coordinate(array: Id) -> Option<Coordinate> {
    let items = collections::array_items(array);
    if items.len() < 2 {
        return None;
    }
    Some(Coordinate {
        longitude: collections::number_as_f64(items[0]),
        latitude: collections::number_as_f64(items[1]),
    })
}

fn read_ring(array: Id, budget: &mut usize) -> Result<Vec<Coordinate>, String> {
    let items = collections::array_items(array);
    if items.len() > *budget {
        return Err("GeoJSON coordinate limit exceeded".to_string());
    }
    *budget -= items.len();
    let mut ring = Vec::with_capacity(items.len());
    for item in items {
        let Some(coord) = read_coordinate(item) else {
            return Err("Invalid GeoJSON coordinate".to_string());
        };
        ring.push(coord);
    }
    Ok(ring)
}

fn make_point_annotation(coordinate: Coordinate) -> Id {
    let annotation = counted::autorelease(runtime::alloc_instance(runtime::class_named("MKPointAnnotation")));
    property_set(annotation, "coordinate", coordinate.latitude.to_bits());
    property_set(annotation, "longitude", coordinate.longitude.to_bits());
    annotation
}

fn decode_geometry(object: Id, depth: usize, budget: &mut usize) -> Result<Vec<Id>, String> {
    if depth >= MAX_GEOJSON_DEPTH {
        return Err("GeoJSON nesting depth exceeded".to_string());
    }
    if !collections::is_dictionary(object) {
        return Err("GeoJSON geometry must be an object".to_string());
    }
    let kind = string::get(dict_lookup(object, "type"));
    let coordinates = dict_lookup(object, "coordinates");
    match kind.as_str() {
        "Point" => {
            if *budget == 0 {
                return Err("GeoJSON coordinate limit exceeded".to_string());
            }
            *budget -= 1;
            let Some(coord) = read_coordinate(coordinates) else {
                return Err("Invalid GeoJSON Point coordinates".to_string());
            };
            Ok(vec![make_point_annotation(coord)])
        }
        "MultiPoint" => {
            let coords = read_ring(coordinates, budget)?;
            Ok(vec![make_multipoint_from_coords(&coords)])
        }
        "LineString" => {
            let coords = read_ring(coordinates, budget)?;
            Ok(vec![make_polyline_from_coords(&coords)])
        }
        "MultiLineString" => {
            let mut lines = Vec::new();
            for ring in collections::array_items(coordinates) {
                lines.push(make_polyline_from_coords(&read_ring(ring, budget)?));
            }
            let list = counted::autorelease(collections::array_from(&lines));
            let multi = runtime::send(
                runtime::alloc_instance(runtime::class_named("MKMultiPolyline")),
                "initWithPolylines:",
                &[list],
            );
            Ok(vec![counted::autorelease(multi)])
        }
        "Polygon" => {
            let mut rings = Vec::new();
            for ring in collections::array_items(coordinates) {
                rings.push(read_ring(ring, budget)?);
            }
            let Some((outer, holes)) = rings.split_first() else {
                return Err("GeoJSON Polygon has no exterior ring".to_string());
            };
            let interior_objects: Vec<Id> = holes
                .iter()
                .map(|hole| make_polygon_from_coords(hole, Vec::new()))
                .collect();
            Ok(vec![make_polygon_from_coords(outer, interior_objects)])
        }
        "MultiPolygon" => {
            let mut polygons = Vec::new();
            for poly_rings in collections::array_items(coordinates) {
                let mut rings = Vec::new();
                for ring in collections::array_items(poly_rings) {
                    rings.push(read_ring(ring, budget)?);
                }
                let Some((outer, holes)) = rings.split_first() else {
                    return Err("GeoJSON MultiPolygon element has no exterior ring".to_string());
                };
                let interior_objects: Vec<Id> = holes
                    .iter()
                    .map(|hole| make_polygon_from_coords(hole, Vec::new()))
                    .collect();
                polygons.push(make_polygon_from_coords(outer, interior_objects));
            }
            let list = counted::autorelease(collections::array_from(&polygons));
            let multi = runtime::send(
                runtime::alloc_instance(runtime::class_named("MKMultiPolygon")),
                "initWithPolygons:",
                &[list],
            );
            Ok(vec![counted::autorelease(multi)])
        }
        "GeometryCollection" => {
            let geometries = dict_lookup(object, "geometries");
            if geometries == 0 {
                return Err("GeoJSON GeometryCollection missing geometries".to_string());
            }
            let mut output = Vec::new();
            for item in collections::array_items(geometries) {
                output.extend(decode_geometry(item, depth + 1, budget)?);
            }
            Ok(output)
        }
        _ => Err(format!("Unsupported GeoJSON type '{kind}'")),
    }
}

fn decode_feature(object: Id, depth: usize, budget: &mut usize) -> Result<Id, String> {
    if depth >= MAX_GEOJSON_DEPTH {
        return Err("GeoJSON nesting depth exceeded".to_string());
    }
    if !collections::is_dictionary(object) {
        return Err("GeoJSON Feature must be an object".to_string());
    }
    let props = dict_lookup(object, "properties");
    if props == 0 {
        return Err("GeoJSON Feature missing required 'properties' member".to_string());
    }
    let geometry = dict_lookup(object, "geometry");
    if geometry == 0 {
        return Err("GeoJSON Feature missing required 'geometry' member".to_string());
    }
    let feature = counted::autorelease(runtime::alloc_instance(runtime::class_named("MKGeoJSONFeature")));
    let id_value = dict_lookup(object, "id");
    if id_value != 0 && !runtime::is_kind_of(id_value, runtime::class_named("NSNull")) {
        let text = if runtime::is_kind_of(id_value, runtime::class_named("NSString")) {
            id_value
        } else {
            runtime::send(id_value, "description", &[])
        };
        property_set_object(feature, "identifier", text);
    }
    if collections::is_dictionary(props) {
        let mut ignored: Id = 0;
        let encoded = runtime::send(
            runtime::class_named("NSJSONSerialization"),
            "dataWithJSONObject:options:error:",
            &[props, 0, &mut ignored as *mut Id as usize],
        );
        if encoded != 0 {
            property_set_object(feature, "properties", encoded);
        }
    } else if !runtime::is_kind_of(props, runtime::class_named("NSNull")) {
        return Err("GeoJSON Feature 'properties' must be an object or null".to_string());
    }
    let shapes = if runtime::is_kind_of(geometry, runtime::class_named("NSNull")) {
        Vec::new()
    } else {
        decode_geometry(geometry, depth + 1, budget)?
    };
    property_set_object(
        feature,
        "geometry",
        counted::autorelease(collections::array_from(&shapes)),
    );
    Ok(feature)
}

fn write_decode_error(error_out: *mut Id, message: &str) {
    if !error_out.is_null() {
        unsafe {
            *error_out = counted::autorelease(extras::error(MAP_ERROR_DOMAIN, MAP_ERROR_DECODING_FAILED, message));
        }
    }
}

extern "C" fn decode_geojson(_: Id, _: Sel, raw_data: Id, error_out: *mut Id) -> Id {
    let raw = if raw_data == 0 {
        Vec::new()
    } else {
        data::bytes(raw_data)
    };
    if raw.is_empty() || raw.len() > MAX_GEOJSON_BYTES {
        write_decode_error(error_out, "GeoJSON data is empty or exceeds size limit");
        return 0;
    }
    let parsed = json_object_from_data(raw_data, error_out);
    if parsed == 0 {
        return 0;
    }
    if !collections::is_dictionary(parsed) {
        write_decode_error(error_out, "GeoJSON root must be a JSON object");
        return 0;
    }
    let kind = string::get(dict_lookup(parsed, "type"));
    let mut budget = MAX_GEOJSON_COORDS;
    let decoded = match kind.as_str() {
        "FeatureCollection" => {
            let features = dict_lookup(parsed, "features");
            if features == 0 {
                Err("GeoJSON FeatureCollection missing 'features'".to_string())
            } else {
                let mut list = Vec::new();
                for item in collections::array_items(features) {
                    match decode_feature(item, 1, &mut budget) {
                        Ok(feature) => list.push(feature),
                        Err(message) => {
                            write_decode_error(error_out, &message);
                            return 0;
                        }
                    }
                }
                Ok(list)
            }
        }
        "Feature" => decode_feature(parsed, 1, &mut budget).map(|feature| vec![feature]),
        _ => decode_geometry(parsed, 1, &mut budget),
    };
    match decoded {
        Ok(results) => counted::autorelease(collections::array_from(&results)),
        Err(message) => {
            write_decode_error(error_out, &message);
            0
        }
    }
}

fn format_one_decimal_or_whole(value: f64) -> String {
    let rounded_tenth = (value * 10.0).round() / 10.0;
    if rounded_tenth.abs() >= 10.0 || (rounded_tenth - rounded_tenth.round()).abs() < 1.0e-6 {
        format!("{:.0}", rounded_tenth.round())
    } else {
        format!("{rounded_tenth:.1}")
    }
}

extern "C" fn format_distance(this: Id, _: Sel, meters: f64) -> Id {
    let units = property_get(this, "units").unwrap_or(0) as isize;
    let style = property_get(this, "unitStyle").unwrap_or(0) as isize;
    let full = style == STYLE_FULL;
    let use_imperial = units == UNITS_IMPERIAL || units == UNITS_IMPERIAL_YARDS;
    let text = if use_imperial {
        let miles = meters / METERS_PER_MILE;
        if miles.abs() >= 0.1 {
            let suffix = if full {
                if (miles - 1.0).abs() < 0.05 {
                    "mile"
                } else {
                    "miles"
                }
            } else {
                "mi"
            };
            format!("{} {suffix}", format_one_decimal_or_whole(miles))
        } else if units == UNITS_IMPERIAL_YARDS {
            let raw_yards = meters / METERS_PER_YARD;
            let yards = if raw_yards.abs() >= 50.0 {
                (raw_yards / 50.0).round() * 50.0
            } else {
                raw_yards.round()
            };
            let suffix = if full { "yards" } else { "yd" };
            format!("{yards:.0} {suffix}")
        } else {
            let raw_feet = meters / METERS_PER_FOOT;
            let feet = if raw_feet.abs() >= 100.0 {
                (raw_feet / 50.0).round() * 50.0
            } else {
                raw_feet.round()
            };
            let suffix = if full { "feet" } else { "ft" };
            format!("{feet:.0} {suffix}")
        }
    } else if meters.abs() >= 1000.0 || (units == UNITS_METRIC && meters.abs() >= 1000.0) {
        let km = meters / 1000.0;
        let suffix = if full { "kilometers" } else { "km" };
        format!("{} {suffix}", format_one_decimal_or_whole(km))
    } else {
        let rounded = meters.round();
        let suffix = if full {
            if (rounded - 1.0).abs() < 0.5 {
                "meter"
            } else {
                "meters"
            }
        } else {
            let _ = style == STYLE_ABBREVIATED;
            "m"
        };
        format!("{rounded:.0} {suffix}")
    };
    counted::autorelease(string::make(&text))
}

extern "C" fn parse_distance(_: Id, _: Sel, text_object: Id) -> f64 {
    let text = string::get(text_object).trim().to_lowercase();
    let mut parts = text.split_whitespace();
    let Some(number_text) = parts.next() else {
        return 0.0;
    };
    let clean: String = number_text.chars().filter(|ch| *ch != ',').collect();
    let Ok(value) = clean.parse::<f64>() else {
        return 0.0;
    };
    let unit = parts.next().unwrap_or("m");
    match unit {
        "km" | "kilometer" | "kilometers" | "kilometre" | "kilometres" => value * 1000.0,
        "mi" | "mile" | "miles" => value * METERS_PER_MILE,
        "ft" | "foot" | "feet" => value * METERS_PER_FOOT,
        "yd" | "yard" | "yards" => value * METERS_PER_YARD,
        _ => value,
    }
}
