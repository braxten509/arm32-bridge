//! MapKit's and Core Location's C functions: places, map points, map rectangles, distances, and regions.
//!
//! Used by `crate::apple::register`. Uses `crate::apple::{core_data::system_version, graphics::geometry}` and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: C layouts, `register`, the shape of the Earth, points, distances, regions,
//! rectangles, and road widths. The numbers follow what Apple's own functions gave when measured.

use std::f64::consts::PI;

use crate::apple::core_data::system_version::newer_rules;
use crate::apple::graphics::geometry::{Point, Rect, NULL_RECT};
use crate::loader::symbols::Registry;

/// Map points along each side of the whole world.
const SIDE: f64 = 268_435_456.0;
/// Places nearer to a pole than this land on its edge of the map.
const MOST_LATITUDE: f64 = 85.0;
const NOWHERE: Point = Point { x: -1.0, y: -1.0 };
/// Longest distance from the middle of the Earth (WGS 84), and how flat it is.
const EQUATOR_RADIUS: f64 = 6_378_137.0;
const FLATNESS: f64 = 1.0 / 298.257_223_563;
/// Distances between map points are taken on a ball whose size goes by the first point's latitude, which
/// iOS 26 and later read the same in the south as in the north.
const BALL_RADIUS: f64 = 6_378_160.0;
const BALL_CHANGE: f64 = 21_000.0;
/// How wide roads are drawn, from the closest zoom out, each half as close as the one before.
const ROAD_WIDTHS: [f64; 15] = [
    21.0, 16.0, 15.0, 12.0, 11.0, 9.0, 7.0, 6.0, 6.0, 4.0, 4.0, 3.0, 3.0, 3.0, 2.0,
];
const EDGE_LEFT: u32 = 0;
const EDGE_TOP: u32 = 1;
const EDGE_RIGHT: u32 = 2;

/// `CLLocationCoordinate2D`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    latitude: f64,
    longitude: f64,
}

/// `MKCoordinateRegion`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Region {
    center: Place,
    latitude_span: f64,
    longitude_span: f64,
}

/// Registers the functions.
pub fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CLLocationCoordinate2DMake", make_place as usize),
        ("CLLocationCoordinate2DIsValid", is_on_earth as usize),
        ("MKMapPointForCoordinate", point_of as usize),
        ("MKCoordinateForMapPoint", place_of as usize),
        ("MKMetersPerMapPointAtLatitude", meters_per_point as usize),
        ("MKMapPointsPerMeterAtLatitude", points_per_meter as usize),
        ("MKMetersBetweenMapPoints", meters_between as usize),
        ("MKCoordinateRegionMakeWithDistance", region_with_distance as usize),
        ("MKCoordinateRegionForMapRect", region_of as usize),
        ("MKMapRectUnion", union as usize),
        ("MKMapRectIntersection", intersection as usize),
        ("MKMapRectInset", inset as usize),
        ("MKMapRectOffset", offset as usize),
        ("MKMapRectDivide", divide as usize),
        ("MKMapRectContainsPoint", contains_point as usize),
        ("MKMapRectContainsRect", contains_rect as usize),
        ("MKMapRectIntersectsRect", intersects as usize),
        ("MKMapRectSpans180thMeridian", spans_date_line as usize),
        ("MKMapRectRemainder", remainder as usize),
        ("MKRoadWidthAtZoomScale", road_width as usize),
    ] {
        registry.function(name, function);
    }
}

// ----- The shape of the Earth -----

fn squareness() -> f64 {
    FLATNESS * (2.0 - FLATNESS)
}

/// How strongly the ground bends from north to south, as the radius of a circle.
fn north_radius(latitude: f64) -> f64 {
    let share = 1.0 - squareness() * latitude.to_radians().sin().powi(2);
    EQUATOR_RADIUS * (1.0 - squareness()) / share.powf(1.5)
}

/// The same from west to east.
fn east_radius(latitude: f64) -> f64 {
    EQUATOR_RADIUS / (1.0 - squareness() * latitude.to_radians().sin().powi(2)).sqrt()
}

// ----- Points -----

fn row_of(latitude: f64) -> f64 {
    let sine = latitude.clamp(-MOST_LATITUDE, MOST_LATITUDE).to_radians().sin();
    (0.5 - ((1.0 + sine) / (1.0 - sine)).ln() / (4.0 * PI)) * SIDE
}

fn latitude_of(row: f64) -> f64 {
    (2.0 * (PI - 2.0 * PI * row / SIDE).exp().atan() - PI / 2.0).to_degrees()
}

extern "C" fn make_place(latitude: f64, longitude: f64) -> Place {
    Place { latitude, longitude }
}

extern "C" fn is_on_earth(place: Place) -> bool {
    place.latitude.abs() <= 90.0 && place.longitude.abs() <= 180.0
}

extern "C" fn point_of(place: Place) -> Point {
    if !is_on_earth(place) {
        return NOWHERE;
    }
    Point {
        x: (place.longitude + 180.0) / 360.0 * SIDE,
        y: row_of(place.latitude),
    }
}

extern "C" fn place_of(point: Point) -> Place {
    let around = point.x / SIDE * 360.0;
    let longitude = if (0.0..=360.0).contains(&around) {
        around
    } else {
        around.rem_euclid(360.0)
    };
    Place {
        latitude: latitude_of(point.y),
        longitude: longitude - 180.0,
    }
}

// ----- Distances -----

/// Taken over the one degree around the latitude.
extern "C" fn meters_per_point(latitude: f64) -> f64 {
    let south = point_of(Place {
        latitude: latitude - 0.5,
        longitude: 0.0,
    });
    let north = point_of(Place {
        latitude: latitude + 0.5,
        longitude: 0.0,
    });
    north_radius(latitude) * 1f64.to_radians() / (south.y - north.y).abs()
}

extern "C" fn points_per_meter(latitude: f64) -> f64 {
    1.0 / meters_per_point(latitude)
}

extern "C" fn meters_between(first: Point, second: Point) -> f64 {
    let (first, second) = (place_of(first), place_of(second));
    let (north, other_north) = (first.latitude.to_radians(), second.latitude.to_radians());
    let half_around = (second.longitude - first.longitude).to_radians() / 2.0;
    let share =
        ((other_north - north) / 2.0).sin().powi(2) + north.cos() * other_north.cos() * half_around.sin().powi(2);
    let leaning = match newer_rules() {
        true => north.sin().abs(),
        false => north.sin(),
    };
    2.0 * share.sqrt().min(1.0).asin() * (BALL_RADIUS - BALL_CHANGE * leaning)
}

// ----- Regions -----

extern "C" fn region_with_distance(center: Place, high: f64, wide: f64) -> Region {
    let around = east_radius(center.latitude) * center.latitude.to_radians().cos();
    Region {
        center,
        latitude_span: (high / north_radius(center.latitude)).to_degrees(),
        longitude_span: (wide / around).to_degrees(),
    }
}

extern "C" fn region_of(rect: Rect) -> Region {
    let (left, top) = (rect.origin.x, rect.origin.y);
    let (wide, high) = (rect.size.width, rect.size.height);
    Region {
        center: place_of(Point {
            x: left + wide / 2.0,
            y: top + high / 2.0,
        }),
        latitude_span: latitude_of(top) - latitude_of(top + high),
        longitude_span: wide / SIDE * 360.0,
    }
}

// ----- Rectangles -----

fn is_null(rect: &Rect) -> bool {
    rect.origin.x.is_infinite() || rect.origin.y.is_infinite()
}

/// The left, top, right, and bottom edges.
fn edges(rect: &Rect) -> [f64; 4] {
    let (left, top) = (rect.origin.x, rect.origin.y);
    [left, top, left + rect.size.width, top + rect.size.height]
}

fn between([left, top, right, bottom]: [f64; 4]) -> Rect {
    Rect::new(left, top, right - left, bottom - top)
}

extern "C" fn union(first: Rect, second: Rect) -> Rect {
    if is_null(&first) {
        return second;
    }
    if is_null(&second) {
        return first;
    }
    let (one, other) = (edges(&first), edges(&second));
    between([
        one[0].min(other[0]),
        one[1].min(other[1]),
        one[2].max(other[2]),
        one[3].max(other[3]),
    ])
}

extern "C" fn intersection(first: Rect, second: Rect) -> Rect {
    let (one, other) = (edges(&first), edges(&second));
    let shared = [
        one[0].max(other[0]),
        one[1].max(other[1]),
        one[2].min(other[2]),
        one[3].min(other[3]),
    ];
    if is_null(&first) || is_null(&second) || shared[0] >= shared[2] || shared[1] >= shared[3] {
        return NULL_RECT;
    }
    between(shared)
}

extern "C" fn inset(rect: Rect, across: f64, down: f64) -> Rect {
    if is_null(&rect) {
        return rect;
    }
    let [left, top, right, bottom] = edges(&rect);
    between([left + across, top + down, right - across, bottom - down])
}

extern "C" fn offset(rect: Rect, across: f64, down: f64) -> Rect {
    if is_null(&rect) {
        return rect;
    }
    Rect::new(
        rect.origin.x + across,
        rect.origin.y + down,
        rect.size.width,
        rect.size.height,
    )
}

/// Cuts a slice off one edge, and gives it and what is left.
extern "C" fn divide(rect: Rect, slice: *mut Rect, rest: *mut Rect, amount: f64, edge: u32) {
    let [left, top, right, bottom] = edges(&rect);
    let across = amount.clamp(0.0, rect.size.width.max(0.0));
    let down = amount.clamp(0.0, rect.size.height.max(0.0));
    let (cut, kept) = match edge {
        EDGE_LEFT => ([left, top, left + across, bottom], [left + across, top, right, bottom]),
        EDGE_TOP => ([left, top, right, top + down], [left, top + down, right, bottom]),
        EDGE_RIGHT => (
            [right - across, top, right, bottom],
            [left, top, right - across, bottom],
        ),
        _ => ([left, bottom - down, right, bottom], [left, top, right, bottom - down]),
    };
    for (place, part) in [(slice, cut), (rest, kept)] {
        if !place.is_null() {
            unsafe { *place = between(part) };
        }
    }
}

extern "C" fn contains_point(rect: Rect, point: Point) -> bool {
    let [left, top, right, bottom] = edges(&rect);
    (left..=right).contains(&point.x) && (top..=bottom).contains(&point.y)
}

extern "C" fn contains_rect(rect: Rect, other: Rect) -> bool {
    union(rect, other) == rect
}

extern "C" fn intersects(first: Rect, second: Rect) -> bool {
    !is_null(&intersection(first, second))
}

extern "C" fn spans_date_line(rect: Rect) -> bool {
    let [left, _, right, _] = edges(&rect);
    left < 0.0 || right > SIDE
}

/// The part past the edge of the world, at the other edge, where it really is.
extern "C" fn remainder(rect: Rect) -> Rect {
    let [left, top, right, bottom] = edges(&rect);
    if right > SIDE {
        between([(left - SIDE).max(0.0), top, right - SIDE, bottom])
    } else if left < 0.0 {
        between([left + SIDE, top, (right + SIDE).min(SIDE), bottom])
    } else {
        NULL_RECT
    }
}

// ----- Roads -----

extern "C" fn road_width(zoom: f64) -> f64 {
    let step = (-zoom.log2()).round().clamp(0.0, (ROAD_WIDTHS.len() - 1) as f64);
    ROAD_WIDTHS[step as usize] / zoom
}
