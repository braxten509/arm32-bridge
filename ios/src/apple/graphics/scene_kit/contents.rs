//! Pictures that a game can give a part of a material, whatever object they come in.
//!
//! Used by `super::material` and `super::skies`. Uses `crate::apple::graphics::{drawing, sprite_kit}`.
//!
//! Main parts, in order: `picture_in`, and pictures named by their files.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{self, Bitmap};
use crate::apple::graphics::sprite_kit;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// The picture in an image, a texture of the 2D kit, a layer that shows one, or a file's name or address.
pub(super) fn picture_in(contents: Id) -> Option<Arc<Bitmap>> {
    let is = |class: &str| runtime::is_kind_of(contents, runtime::class_named(class));
    if contents == 0 {
        return None;
    }
    let image = if is("UIImage") {
        drawing::image_cg(contents)
    } else if is("CGImage") {
        contents
    } else if string::is_string(contents) {
        image_of_file(&string::get(contents))
    } else if is("NSURL") {
        image_of_file(&string::get(runtime::send(contents, "path", &[])))
    } else if is("SKTexture") {
        return sprite_kit::picture_of_texture(contents).filter(|bitmap| can_cover(bitmap));
    } else if is("CALayer") {
        match runtime::send(contents, "contents", &[]) {
            shown if shown != 0 && runtime::is_kind_of(shown, runtime::class_named("CGImage")) => shown,
            _ => 0,
        }
    } else {
        0
    };
    if image == 0 {
        return None;
    }
    drawing::image_bitmap(image).filter(|bitmap| can_cover(bitmap))
}

fn can_cover(bitmap: &Bitmap) -> bool {
    bitmap.width > 0 && bitmap.height > 0 && bitmap.layout().is_some()
}

/// The images of files by their paths; 0 for those that can't be read. A material asks again for every frame.
static FILES: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);

fn image_of_file(path: &str) -> Id {
    let class = runtime::class_named("UIImage");
    let known = |files: &Mutex<Option<HashMap<String, Id>>>| {
        let files = files.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        files.as_ref().and_then(|files| files.get(path).copied())
    };
    if let Some(image) = known(&FILES) {
        return image;
    }
    let finder = match path.starts_with('/') {
        true => "imageWithContentsOfFile:",
        false => "imageNamed:",
    };
    let image = runtime::send(class, finder, &[counted::autorelease(string::make(path))]);
    let image = if image == 0 {
        0
    } else {
        drawing::image_cg(counted::retain(image))
    };
    if image == 0 {
        crate::log!("SceneKit: no picture {path} for a material");
    }
    let mut files = FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    files.get_or_insert_with(HashMap::new).insert(path.to_string(), image);
    image
}
