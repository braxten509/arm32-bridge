//! Codes the camera sees (QR and the like): `AVCaptureMetadataOutput`.
//!
//! Used by `super` for registration, by `super::frames` with each picture and by `super::preview` for a
//! code's place in a layer. Uses `graphics::core_image::barcodes` to read them.
//!
//! Main parts, in order: the kinds of codes, `register`, `look`, and the found objects.

use super::frames::{self, hand_over, Planes};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::core_image::barcodes::{read_codes, ReadCode};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::media::core_video::CmTime;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Each kind by AVFoundation's name and by Vision's.
const KINDS: [(&str, &str); 14] = [
    ("org.iso.QRCode", "VNBarcodeSymbologyQR"),
    ("org.iso.Aztec", "VNBarcodeSymbologyAztec"),
    ("org.iso.PDF417", "VNBarcodeSymbologyPDF417"),
    ("org.iso.DataMatrix", "VNBarcodeSymbologyDataMatrix"),
    ("org.iso.Code128", "VNBarcodeSymbologyCode128"),
    ("org.gs1.EAN-13", "VNBarcodeSymbologyEAN13"),
    ("org.gs1.EAN-8", "VNBarcodeSymbologyEAN8"),
    ("org.gs1.UPC-E", "VNBarcodeSymbologyUPCE"),
    ("org.iso.Code39", "VNBarcodeSymbologyCode39"),
    ("org.iso.Code39Mod43", "VNBarcodeSymbologyCode39Checksum"),
    ("com.intermec.Code93", "VNBarcodeSymbologyCode93"),
    ("org.ansi.Interleaved2of5", "VNBarcodeSymbologyI2of5"),
    ("org.gs1.ITF14", "VNBarcodeSymbologyITF14"),
    ("Codabar", "VNBarcodeSymbologyCodabar"),
];
const OUTPUT: &str = "AVCaptureMetadataOutput";
const FOUND: &str = "AVMetadataMachineReadableCodeObject";
const MESSAGE: &str = "captureOutput:didOutputMetadataObjects:fromConnection:";
/// The width a picture is read at, and the nanoseconds between two readings.
const READ_WIDTH: usize = 960;
const PAUSE: i64 = 200_000_000;
const LAST: &str = "lastReading";
/// Whether the listener was told of codes last, so that it hears once when they are gone.
const SEEN: &str = "codesSeen";
const CORNERS: [&str; 8] = ["ax", "ay", "bx", "by", "cx", "cy", "dx", "dy"];
const BOUNDS: [&str; 4] = ["boundsX", "boundsY", "boundsWidth", "boundsHeight"];
const AREA: [&str; 4] = ["areaX", "areaY", "areaWidth", "areaHeight"];

pub(super) fn register() {
    methods(
        runtime::class_named(OUTPUT),
        &[
            ("setMetadataObjectsDelegate:queue:", set_delegate as usize),
            ("metadataObjectsDelegate", frames::delegate as usize),
            ("metadataObjectsCallbackQueue", frames::queue_of as usize),
            ("availableMetadataObjectTypes", kinds as usize),
            ("rectOfInterest", area as usize),
            ("setRectOfInterest:", set_area as usize),
        ],
    );
}

/// Registers `AVMetadataObject`, `AVMetadataFaceObject`, and `AVMetadataMachineReadableCodeObject`.
///
/// Called unconditionally so metadata classes resolve even on hosts without a camera.
pub(super) fn register_metadata_classes() {
    let object = define_class("AVMetadataObject", "NSObject", 8);
    methods(
        object,
        &[
            ("type", kind as usize),
            ("bounds", bounds as usize),
            ("time", time as usize),
            ("duration", no_time as usize),
        ],
    );
    let face = define_class("AVMetadataFaceObject", "AVMetadataObject", 8);
    methods(
        face,
        &[
            ("faceID", face_id as usize),
            ("hasRollAngle", has_roll_angle as usize),
            ("rollAngle", roll_angle as usize),
            ("hasYawAngle", has_yaw_angle as usize),
            ("yawAngle", yaw_angle as usize),
        ],
    );
    let found = define_class(FOUND, "AVMetadataObject", 8);
    methods(found, &[("stringValue", text as usize), ("corners", corners as usize)]);
}

pub(super) fn is_code_output(output: Id) -> bool {
    runtime::is_kind_of(output, runtime::class_named(OUTPUT))
}

extern "C" fn set_delegate(this: Id, _: Sel, listener: Id, queue: Id) {
    frames::set_listener(this, listener, queue);
    super::session::output_changed(this);
}

/// The kinds there are once the output is part of a session with a camera.
extern "C" fn kinds(this: Id, _: Sel) -> Id {
    if super::session::connection_of(this) == 0 {
        return collections::array_autoreleased(&[]);
    }
    let names: Vec<Id> = KINDS.iter().map(|(name, _)| string::hand_out(name)).collect();
    collections::array_autoreleased(&names)
}

fn keep_rect(object: Id, keys: [&'static str; 4], rect: Rect) {
    let values = [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height];
    for (key, value) in keys.into_iter().zip(values) {
        property_set(object, key, value.to_bits());
    }
}

fn kept_rect(object: Id, keys: [&'static str; 4], usual: Rect) -> Rect {
    let value = |at: usize| property_get(object, keys[at]).map(f64::from_bits);
    match (value(0), value(1), value(2), value(3)) {
        (Some(x), Some(y), Some(width), Some(height)) => Rect::new(x, y, width, height),
        _ => usual,
    }
}

extern "C" fn area(this: Id, _: Sel) -> Rect {
    kept_rect(this, AREA, Rect::new(0.0, 0.0, 1.0, 1.0))
}

extern "C" fn set_area(this: Id, _: Sel, area: Rect) {
    keep_rect(this, AREA, area);
}

// ----- Reading -----

/// Reads the codes in a picture now and then, and tells the output's listener.
pub(super) fn look(output: Id, connection: Id, planes: &Planes, turned: i32, time: i64) {
    let last = property_get(output, LAST).map_or(i64::MIN / 2, |last| last as i64);
    if time - last < PAUSE {
        return;
    }
    property_set(output, LAST, time as u64);
    let wanted = property_get(output, "metadataObjectTypes").unwrap_or(0) as Id;
    let wanted: Vec<String> = match wanted {
        0 => Vec::new(),
        list => collections::array_items(list).into_iter().map(string::get).collect(),
    };
    let kinds = KINDS
        .iter()
        .filter(|(name, _)| wanted.iter().any(|wanted| wanted == name));
    let kinds: Vec<&str> = kinds.map(|&(_, vision)| vision).collect();
    if kinds.is_empty() {
        return;
    }
    let Some((values, width, height)) = frames::brightness(planes, turned, READ_WIDTH) else {
        return;
    };
    let area = area(output, 0);
    let share = |point: Point| Point {
        x: point.x / width as f64,
        y: point.y / height as f64,
    };
    let lies_within = |found: &ReadCode| {
        let middle = share(Point {
            x: found.corners.iter().map(|corner| corner.x).sum::<f64>() / 4.0,
            y: found.corners.iter().map(|corner| corner.y).sum::<f64>() / 4.0,
        });
        let (x, y) = (middle.x - area.origin.x, middle.y - area.origin.y);
        (0.0..=area.size.width).contains(&x) && (0.0..=area.size.height).contains(&y)
    };
    let found: Vec<Id> = read_codes(&values, width, height, &kinds)
        .into_iter()
        .filter(lies_within)
        .map(|found| make(&found, share, time))
        .collect();
    let had = property_get(output, SEEN).unwrap_or(0) != 0;
    property_set(output, SEEN, u64::from(!found.is_empty()));
    if had || !found.is_empty() {
        hand_over(output, connection, MESSAGE, collections::array_from(&found));
    }
    found.into_iter().for_each(counted::release);
}

fn make(found: &ReadCode, share: impl Fn(Point) -> Point, time: i64) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(FOUND));
    let kind = KINDS
        .iter()
        .find(|(_, vision)| *vision == found.kind)
        .map_or("", |(name, _)| name);
    property_set_object(object, "kind", string::hand_out(kind));
    property_set_new(object, "text", string::make(&found.text));
    property_set(object, "time", time as u64);
    place(object, found.corners.map(share));
    object
}

/// Writes down a code's corners and the box around them.
fn place(object: Id, corners: [Point; 4]) {
    for (keys, corner) in CORNERS.chunks_exact(2).zip(corners) {
        property_set(object, keys[0], corner.x.to_bits());
        property_set(object, keys[1], corner.y.to_bits());
    }
    let edges = |of: fn(&Point) -> f64| {
        let values = corners.iter().map(of);
        (values.clone().fold(f64::MAX, f64::min), values.fold(f64::MIN, f64::max))
    };
    let ((left, right), (top, bottom)) = (edges(|corner| corner.x), edges(|corner| corner.y));
    keep_rect(object, BOUNDS, Rect::new(left, top, right - left, bottom - top));
}

// ----- What was found -----

fn corners_of(object: Id) -> [Point; 4] {
    let value = |at: usize| property_get(object, CORNERS[at]).map_or(0.0, f64::from_bits);
    std::array::from_fn(|corner| Point {
        x: value(corner * 2),
        y: value(corner * 2 + 1),
    })
}

/// A copy of a found code whose places are turned by `turn`.
pub(super) fn moved(found: Id, turn: impl Fn(Point) -> Point) -> Id {
    if !runtime::is_kind_of(found, runtime::class_named(FOUND)) {
        return 0;
    }
    let object = runtime::alloc_instance(runtime::class_named(FOUND));
    for key in ["kind", "text"] {
        property_set_object(object, key, property_get(found, key).unwrap_or(0) as Id);
    }
    property_set(object, "time", property_get(found, "time").unwrap_or(0));
    place(object, corners_of(found).map(turn));
    counted::autorelease(object)
}

extern "C" fn kind(this: Id, _: Sel) -> Id {
    property_get(this, "kind").unwrap_or(0) as Id
}

extern "C" fn text(this: Id, _: Sel) -> Id {
    property_get(this, "text").unwrap_or(0) as Id
}

extern "C" fn bounds(this: Id, _: Sel) -> Rect {
    kept_rect(this, BOUNDS, Rect::default())
}

extern "C" fn time(this: Id, _: Sel) -> CmTime {
    CmTime::new(property_get(this, "time").unwrap_or(0) as i64, 1_000_000_000)
}

extern "C" fn no_time(_: Id, _: Sel) -> CmTime {
    CmTime::INVALID
}

extern "C" fn face_id(this: Id, _: Sel) -> isize {
    property_get(this, "faceID").unwrap_or(0) as isize
}

extern "C" fn has_roll_angle(this: Id, _: Sel) -> bool {
    property_get(this, "hasRollAngle").unwrap_or(0) != 0
}

extern "C" fn roll_angle(this: Id, _: Sel) -> f64 {
    property_get(this, "rollAngle").map_or(0.0, f64::from_bits)
}

extern "C" fn has_yaw_angle(this: Id, _: Sel) -> bool {
    property_get(this, "hasYawAngle").unwrap_or(0) != 0
}

extern "C" fn yaw_angle(this: Id, _: Sel) -> f64 {
    property_get(this, "yawAngle").map_or(0.0, f64::from_bits)
}

/// Each corner as a dictionary of "X" and "Y", as `CGPointCreateDictionaryRepresentation` writes one.
extern "C" fn corners(this: Id, _: Sel) -> Id {
    let made = corners_of(this).map(|corner| {
        let pairs = [("X", corner.x), ("Y", corner.y)]
            .map(|(name, value)| (string::hand_out(name), collections::number_float(value)));
        counted::autorelease(collections::dictionary_from(&pairs))
    });
    collections::array_autoreleased(&made)
}
