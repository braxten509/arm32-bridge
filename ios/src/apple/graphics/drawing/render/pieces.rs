//! The pieces a control without parts of its own is drawn from.
//!
//! Used by `screens::{controls, pickers}`, which make them, and by the drawing of views. Uses
//! `drawing`'s text look and `geometry`.
//!
//! Main parts, in order: `Piece`.

use crate::apple::graphics::drawing::TextLook;
use crate::apple::graphics::geometry::Rect;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::Id;

/// The last `UIImage` of each thing the phone app draws itself, for pictures the app makes of its views.
static LAST_PICTURES: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);

/// The property of a layer that shows something the phone app draws itself: its path in the list.
const PHONE_PICTURE: &str = "phonePicture";

/// The property of a layer that shows such a thing behind its own contents, as ARKit's views do the camera.
const PHONE_BACKDROP: &str = "phoneBackdrop";

/// Whether any layer has one, so that drawing the others costs nothing.
static HAS_PHONE_PICTURES: AtomicBool = AtomicBool::new(false);

/// Has the phone app draw `path` where a layer is; an empty path ends that.
pub fn set_phone_picture(layer: Id, path: &str) {
    if !path.is_empty() {
        HAS_PHONE_PICTURES.store(true, Ordering::Relaxed);
    }
    let text = if path.is_empty() { 0 } else { string::hand_out(path) };
    property_set_object(layer, PHONE_PICTURE, text);
}

/// Has the phone app draw `path` where a layer is, behind the layer's own contents; an empty path ends that.
pub fn set_phone_backdrop(layer: Id, path: &str) {
    if !path.is_empty() {
        HAS_PHONE_PICTURES.store(true, Ordering::Relaxed);
    }
    let text = if path.is_empty() { 0 } else { string::hand_out(path) };
    property_set_object(layer, PHONE_BACKDROP, text);
}

/// The path of what the phone app draws behind a layer's contents.
pub fn phone_backdrop(layer: Id) -> Option<String> {
    if !HAS_PHONE_PICTURES.load(Ordering::Relaxed) {
        return None;
    }
    property_get(layer, PHONE_BACKDROP)
        .filter(|&text| text != 0)
        .map(|text| string::get(text as Id))
}

/// The path of what the phone app draws where a layer is.
pub fn phone_picture(layer: Id) -> Option<String> {
    if !HAS_PHONE_PICTURES.load(Ordering::Relaxed) {
        return None;
    }
    property_get(layer, PHONE_PICTURE)
        .filter(|&text| text != 0)
        .map(|text| string::get(text as Id))
}

/// Keeps `picture` as what `Piece::File` of `path` looks like; 0 forgets it.
pub fn keep_picture(path: &str, picture: Id) {
    if picture != 0 {
        counted::retain(picture);
    }
    let mut pictures = LAST_PICTURES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let pictures = pictures.get_or_insert_with(HashMap::new);
    let before = match picture {
        0 => pictures.remove(path),
        picture => pictures.insert(path.to_string(), picture),
    };
    if let Some(before) = before {
        counted::release(before);
    }
}

/// What `keep_picture` keeps for `path`, or 0.
pub fn picture_of(path: &str) -> Id {
    let pictures = LAST_PICTURES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    pictures
        .as_ref()
        .and_then(|pictures| pictures.get(path))
        .copied()
        .unwrap_or(0)
}

/// Something a control without parts of its own shows, in its own points.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Color([f64; 4], Rect),
    /// A round dot filling the rectangle.
    Dot([f64; 4], Rect),
    Text(TextLook, Rect),
    /// A `UIImage` over the rectangle, stretched as its caps say.
    Picture(Id, Rect),
    /// Something the phone app draws itself, by the path it goes by in the list of pictures.
    File(String, Rect),
}
