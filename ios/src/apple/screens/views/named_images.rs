//! Pictures and colors by name, out of an app's or another bundle's packed file or loose files.
//!
//! As on an iPhone, the packed file (`Assets.car`) is asked first, then loose files, and every named
//! picture is kept for good once found.
//!
//! Used by `super::register`, and by `screens::controls` through UIKit's own methods. Uses
//! `super::image`, `screens::traits`, `crate::apple::graphics::{asset_packs, drawing}`,
//! `crate::apple::core_data::string`, `crate::apple::shared` and `crate::loader::app_folder`.
//!
//! Main parts, in order: `register`, `named_image` with the packed and the loose lookup, the picture
//! methods, and the color methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::image::{app_has_file, image_changed, image_from_path, image_info, make_image, ImageInfo};
use super::{property_get, property_set_object};
use crate::apple::core_data::string;
use crate::apple::graphics::asset_packs::{self, Picture, Wanted};
use crate::apple::graphics::drawing;
use crate::apple::screens::controls::Insets;
use crate::apple::screens::traits;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::app_folder;

const DEFAULT_EXTENSION: &str = "png";
const PHONE: u16 = 1;

pub(super) fn register() {
    let image = runtime::class_named("UIImage");
    class_methods(
        image,
        &[
            ("imageNamed:", image_named as usize),
            (
                "imageNamed:inBundle:compatibleWithTraitCollection:",
                image_named_in_bundle as usize,
            ),
            (
                "imageNamed:inBundle:withConfiguration:",
                image_with_configuration as usize,
            ),
            (
                "imageNamed:inBundle:variableValue:withConfiguration:",
                image_with_value as usize,
            ),
        ],
    );
    methods(
        image,
        &[
            ("renderingMode", rendering_mode as usize),
            ("imageWithRenderingMode:", in_rendering_mode as usize),
            ("alignmentRectInsets", aligned as usize),
            ("imageWithAlignmentRectInsets:", with_aligned as usize),
        ],
    );
    class_methods(
        runtime::class_named("UIColor"),
        &[
            ("colorNamed:", color_named as usize),
            (
                "colorNamed:inBundle:compatibleWithTraitCollection:",
                color_named_in_bundle as usize,
            ),
        ],
    );
}

/// The picture called `name` in `folder`, kept for good; 0 when there is none.
fn named_image(folder: String, name: String, wanted: Wanted) -> Id {
    // UIKit keeps named images in its cache (which holds its own reference), and an app's pictures
    // don't change: a name seen before (found or not) is answered without looking again.
    static CACHE: Mutex<Option<HashMap<(String, String, Wanted), Id>>> = Mutex::new(None);
    let cache = || CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = (folder, name, wanted);
    if let Some(&image) = cache().get_or_insert_with(HashMap::new).get(&key) {
        return image;
    }
    let (folder, name, wanted) = &key;
    let image = match asset_packs::picture(folder, without_extension(name).0, wanted) {
        Some(picture) => packed_image(picture),
        None => loose_image(folder, name, wanted),
    };
    if image == 0 {
        crate::log!("imageNamed {name}: not in {folder}");
    }
    // Another thread may have made the same picture meanwhile: the first one stays.
    *cache().get_or_insert_with(HashMap::new).entry(key).or_insert(image)
}

/// Splits `name` before its extension, if it has one.
fn without_extension(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.contains('/') => (stem, Some(extension)),
        _ => (name, None),
    }
}

fn packed_image(picture: Picture) -> Id {
    let (caps, tile) = picture.caps.map_or((None, false), |(caps, tile)| (Some(caps), tile));
    make_image(ImageInfo {
        pixels: (picture.bitmap.width as u32, picture.bitmap.height as u32),
        scale: picture.scale,
        caps,
        tile,
        rendering_mode: picture.rendering_mode,
        aligned: picture.aligned,
        cg: OnceLock::from(drawing::make_image(picture.bitmap)),
        ..Default::default()
    })
}

/// A picture file of its own, in the size nearest to the screen's.
fn loose_image(folder: &str, name: &str, wanted: &Wanted) -> Id {
    // One picture per file, whichever name found it.
    static BY_FILE: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);
    let (stem, extension) = without_extension(name);
    let extension = extension.unwrap_or(DEFAULT_EXTENSION);
    let device = if wanted.device == PHONE { "~iphone" } else { "~ipad" };
    let scales: [&str; 3] = match wanted.scale {
        0 | 1 => ["", "@2x", "@3x"],
        2 => ["@2x", "", "@3x"],
        _ => ["@3x", "@2x", ""],
    };
    let mut candidates: Vec<String> = scales
        .iter()
        .flat_map(|scale| [device, ""].map(|device| format!("{folder}/{stem}{scale}{device}.{extension}")))
        .collect();
    candidates.push(format!("{folder}/{name}"));
    // A file only: an empty name would otherwise find the app's folder.
    let Some(path) = candidates.iter().find(|candidate| app_has_file(folder, candidate)) else {
        return 0;
    };
    let by_file = || BY_FILE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&image) = by_file().get_or_insert_with(HashMap::new).get(path) {
        return image;
    }
    match image_from_path(path) {
        0 => 0,
        image => *by_file()
            .get_or_insert_with(HashMap::new)
            .entry(path.clone())
            .or_insert(image),
    }
}

/// The folder of `bundle`'s files; the app's own when no bundle is given.
fn folder_of(bundle: Id) -> String {
    let own = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    match bundle {
        0 => app_folder(),
        _ if bundle == own => app_folder(),
        _ => string::get(runtime::send(bundle, "resourcePath", &[])),
    }
}

// ----- Pictures -----

extern "C" fn image_named(_: Class, _: Sel, name: Id) -> Id {
    match name {
        0 => 0,
        _ => named_image(app_folder(), string::get(name), traits::wanted(0)),
    }
}

extern "C" fn image_named_in_bundle(_: Class, _: Sel, name: Id, bundle: Id, collection: Id) -> Id {
    match name {
        0 => 0,
        _ => named_image(folder_of(bundle), string::get(name), traits::wanted(collection)),
    }
}

/// Only symbols can show an amount; the app's own pictures are the same for each.
extern "C" fn image_with_value(
    class: Class,
    selector: Sel,
    name: Id,
    bundle: Id,
    _value: f64,
    configuration: Id,
) -> Id {
    image_with_configuration(class, selector, name, bundle, configuration)
}

/// A configuration may carry traits; symbols' sizes and weights mean nothing to other pictures.
extern "C" fn image_with_configuration(class: Class, selector: Sel, name: Id, bundle: Id, configuration: Id) -> Id {
    let collection = match configuration {
        0 => 0,
        _ if runtime::responds(configuration, "traitCollection") => {
            runtime::send(configuration, "traitCollection", &[])
        }
        _ => 0,
    };
    image_named_in_bundle(class, selector, name, bundle, collection)
}

extern "C" fn rendering_mode(this: Id, _: Sel) -> i64 {
    image_info(this).map_or(0, |info| info.rendering_mode)
}

/// The picture in another mode, kept with the first one: apps ask for it again and again.
extern "C" fn in_rendering_mode(this: Id, _: Sel, mode: i64) -> Id {
    if this == 0 {
        return 0;
    }
    if rendering_mode(this, 0) == mode {
        return counted::autorelease(counted::retain(this));
    }
    let key = if mode == 0 {
        "automaticPicture"
    } else if mode == 1 {
        "originalPicture"
    } else {
        "templatePicture"
    };
    if let Some(known) = property_get(this, key).filter(|&known| known != 0) {
        return counted::autorelease(counted::retain(known as Id));
    }
    let made = image_changed(this, |info| info.rendering_mode = mode);
    property_set_object(this, key, made);
    made
}

extern "C" fn aligned(this: Id, _: Sel) -> Insets {
    let [top, left, bottom, right] = image_info(this).map_or([0.0; 4], |info| info.aligned);
    Insets {
        top,
        left,
        bottom,
        right,
    }
}

extern "C" fn with_aligned(this: Id, _: Sel, insets: Insets) -> Id {
    let made = image_changed(this, |info| {
        info.aligned = [insets.top, insets.left, insets.bottom, insets.right]
    });
    super::property_set(made, "customAligned", 1);
    made
}

// ----- Colors -----

extern "C" fn color_named(class: Class, selector: Sel, name: Id) -> Id {
    color_named_in_bundle(class, selector, name, 0, 0)
}

extern "C" fn color_named_in_bundle(_: Class, _: Sel, name: Id, bundle: Id, collection: Id) -> Id {
    if name == 0 {
        return 0;
    }
    let (folder, name) = (folder_of(bundle), string::get(name));
    let mut wanted = traits::wanted(collection);
    let mut look = |dark: bool| {
        wanted.dark = dark;
        asset_packs::color(&folder, &name, &wanted)
    };
    match (look(false), look(true)) {
        (Some(light), Some(dark)) => counted::autorelease(traits::dynamic_pair(light, dark)),
        (Some(one), None) | (None, Some(one)) => counted::autorelease(traits::dynamic_pair(one, one)),
        _ => 0,
    }
}
