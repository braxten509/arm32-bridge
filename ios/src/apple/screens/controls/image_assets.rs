//! `UIImageAsset`, `UIImageReader` with its configuration, and `UISymbolContentTransition`.
//!
//! Used by `super::register_late`. Uses `screens::views`, `graphics::drawing`, `core_data`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, traits as numbers, the asset's pictures, saving an asset, the reader,
//! and the symbol transition.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::drawn_at_size;
use crate::apple::graphics::geometry::Size;
use crate::apple::screens::views::{image_changed, image_points};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Flag, Pair, Real, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_SIZE: usize = 8;
const ASSET: &str = "UIImageAsset";
/// What a picture was registered for: style, idiom, the two size classes, contrast and scale.
const UNSPECIFIED: [f64; 6] = [0.0, -1.0, 0.0, 0.0, -1.0, 0.0];
const WHOLE_TRAITS: [&str; 5] = [
    "userInterfaceStyle",
    "userInterfaceIdiom",
    "horizontalSizeClass",
    "verticalSizeClass",
    "accessibilityContrast",
];

#[derive(Clone, Copy)]
struct Entry {
    image: Id,
    traits: [f64; 6],
}

#[derive(Default)]
struct Assets {
    entries: HashMap<Id, Vec<Entry>>,
    /// Which asset each picture belongs to; not held, so the two don't keep each other.
    of_image: HashMap<Id, Id>,
}

static ASSETS: Mutex<Option<Assets>> = Mutex::new(None);

fn assets() -> MutexGuard<'static, Option<Assets>> {
    ASSETS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

const READERS: &[Described] = &[
    Described {
        name: "UIImageReaderConfiguration",
        properties: &[
            ("prefersHighDynamicRange", Flag(false)),
            ("preparesImagesForDisplay", Flag(false)),
            ("preferredThumbnailSize", Pair("thumbnailHeight")),
            ("pixelsPerInch", Real(0.0)),
        ],
        ..BARE
    },
    Described {
        name: "UIImageReader",
        properties: &[("configuration", Strong)],
        of_class: &[("readerWithConfiguration:", Make(&["configuration"]))],
        ..BARE
    },
    Described {
        name: "UISymbolContentTransition",
        properties: &[("contentTransition", Strong), ("options", Strong)],
        of_class: &[
            ("transitionWithContentTransition:", Make(&["contentTransition"])),
            (
                "transitionWithContentTransition:options:",
                Make(&["contentTransition", "options"]),
            ),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    runtime::on_object_finished(forget);
    let asset = define_class(ASSET, "NSObject", OBJECT_SIZE);
    class_methods(asset, &[("supportsSecureCoding", yes as usize)]);
    methods(
        asset,
        &[
            ("registerImage:withTraitCollection:", register_traits as usize),
            ("registerImage:withConfiguration:", register_configuration as usize),
            ("unregisterImageWithTraitCollection:", unregister_traits as usize),
            ("unregisterImageWithConfiguration:", unregister_configuration as usize),
            ("imageWithTraitCollection:", image_for_traits as usize),
            ("imageWithConfiguration:", image_for_configuration as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", init_with_coder as usize),
        ],
    );
    methods(runtime::class_named("UIImage"), &[("imageAsset", image_asset as usize)]);
    describe(READERS);
    let reader = runtime::class_named("UIImageReader");
    class_methods(reader, &[("defaultReader", default_reader as usize)]);
    methods(
        reader,
        &[
            ("imageWithContentsOfFileURL:", read_file as usize),
            ("imageWithData:", read_data as usize),
            (
                "imageWithContentsOfFileURL:completionHandler:",
                read_file_later as usize,
            ),
            ("imageWithData:completionHandler:", read_data_later as usize),
            ("imageWithContentsOfFileURL:completion:", read_file_later as usize),
            ("imageWithData:completion:", read_data_later as usize),
        ],
    );
}

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

// ----- Traits -----

fn traits_of(collection: Id) -> [f64; 6] {
    let mut traits = UNSPECIFIED;
    if collection == 0 {
        return traits;
    }
    for (place, name) in WHOLE_TRAITS.into_iter().enumerate() {
        if runtime::responds(collection, name) {
            traits[place] = runtime::send(collection, name, &[]) as isize as f64;
        }
    }
    traits[5] = ask::<f64>(collection, "displayScale");
    traits
}

fn configuration_traits(configuration: Id) -> [f64; 6] {
    let collection = match configuration {
        0 => 0,
        configuration => runtime::send(configuration, "traitCollection", &[]),
    };
    traits_of(collection)
}

// ----- Pictures -----

fn put(asset: Id, image: Id, traits: [f64; 6]) {
    if image == 0 {
        return;
    }
    counted::retain(image);
    let mut table = assets();
    let table = table.get_or_insert_with(Assets::default);
    table.of_image.insert(image, asset);
    let entries = table.entries.entry(asset).or_default();
    let old = entries
        .iter()
        .position(|entry| entry.traits == traits)
        .map(|place| entries.remove(place));
    entries.push(Entry { image, traits });
    if let Some(old) = old {
        counted::release(old.image);
    }
}

fn take(asset: Id, traits: [f64; 6]) {
    let old = assets().as_mut().and_then(|table| {
        let entries = table.entries.get_mut(&asset)?;
        let place = entries.iter().position(|entry| entry.traits == traits)?;
        Some(entries.remove(place))
    });
    if let Some(old) = old {
        counted::release(old.image);
    }
}

extern "C" fn register_traits(this: Id, _: Sel, image: Id, collection: Id) {
    put(this, image, traits_of(collection));
}

extern "C" fn register_configuration(this: Id, _: Sel, image: Id, configuration: Id) {
    put(this, image, configuration_traits(configuration));
}

extern "C" fn unregister_traits(this: Id, _: Sel, collection: Id) {
    take(this, traits_of(collection));
}

extern "C" fn unregister_configuration(this: Id, _: Sel, configuration: Id) {
    take(this, configuration_traits(configuration));
}

/// The registered picture that agrees with the most of what is asked, and contradicts none of it.
fn best(asset: Id, wanted: [f64; 6]) -> Id {
    let entries = assets()
        .as_ref()
        .and_then(|table| table.entries.get(&asset))
        .cloned()
        .unwrap_or_default();
    let score = |entry: &Entry| -> Option<usize> {
        let mut agreed = 0;
        for place in 0..UNSPECIFIED.len() {
            let own = entry.traits[place];
            if own == UNSPECIFIED[place] || wanted[place] == UNSPECIFIED[place] {
                continue;
            }
            if own != wanted[place] {
                return None;
            }
            agreed += 1;
        }
        Some(agreed)
    };
    entries
        .iter()
        .filter_map(|entry| score(entry).map(|agreed| (agreed, entry.image)))
        .max_by_key(|&(agreed, _)| agreed)
        .map(|(_, image)| image)
        .or_else(|| entries.first().map(|entry| entry.image))
        .unwrap_or(0)
}

fn handed_out(image: Id) -> Id {
    if image == 0 {
        0
    } else {
        counted::autorelease(counted::retain(image))
    }
}

extern "C" fn image_for_traits(this: Id, _: Sel, collection: Id) -> Id {
    handed_out(best(this, traits_of(collection)))
}

extern "C" fn image_for_configuration(this: Id, _: Sel, configuration: Id) -> Id {
    handed_out(best(this, configuration_traits(configuration)))
}

/// A picture's asset, made for it the first time it is asked.
extern "C" fn image_asset(this: Id, _: Sel) -> Id {
    let known = assets().as_ref().and_then(|table| table.of_image.get(&this).copied());
    if let Some(known) = known {
        return known;
    }
    let asset = runtime::alloc_instance(runtime::class_named(ASSET));
    // The picture holds its own asset here, as nothing else would.
    property_set_object(this, "ownAsset", asset);
    counted::release(asset);
    let mut table = assets();
    let table = table.get_or_insert_with(Assets::default);
    table.of_image.insert(this, asset);
    asset
}

// ----- Saving -----

fn put_object(coder: Id, key: &str, value: Id) {
    runtime::send(coder, "encodeObject:forKey:", &[value, string::hand_out(key)]);
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    let entries = assets()
        .as_ref()
        .and_then(|table| table.entries.get(&this))
        .cloned()
        .unwrap_or_default();
    let images: Vec<Id> = entries.iter().map(|entry| entry.image).collect();
    let numbers: Vec<Id> = entries
        .iter()
        .flat_map(|entry| entry.traits)
        .map(|value| counted::autorelease(collections::number_float(value)))
        .collect();
    put_object(coder, "UIImageAssetImages", collections::array_autoreleased(&images));
    put_object(coder, "UIImageAssetTraits", collections::array_autoreleased(&numbers));
}

fn decoded(coder: Id, key: &str) -> Vec<Id> {
    let classes = ["NSArray", "NSNumber", "UIImage"].map(runtime::class_named);
    let classes = collections::array_autoreleased(&classes);
    let classes = runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[classes]);
    let arguments = [classes, string::hand_out(key)];
    let list = runtime::send(coder, "decodeObjectOfClasses:forKey:", &arguments);
    if collections::is_array(list) {
        collections::array_items(list)
    } else {
        Vec::new()
    }
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let images = decoded(coder, "UIImageAssetImages");
    let numbers = decoded(coder, "UIImageAssetTraits");
    for (image, values) in images.into_iter().zip(numbers.chunks_exact(UNSPECIFIED.len())) {
        let mut traits = UNSPECIFIED;
        for (place, &value) in traits.iter_mut().zip(values) {
            *place = collections::number_as_f64(value);
        }
        put(this, image, traits);
    }
    this
}

// ----- The reader -----

extern "C" fn default_reader(class: Class, _: Sel) -> Id {
    static MADE: Mutex<Id> = Mutex::new(0);
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if *made == 0 {
        *made = runtime::alloc_instance(class);
    }
    *made
}

/// The picture as the reader's configuration asks: at its resolution and no larger than its thumbnail.
fn configured(reader: Id, image: Id) -> Id {
    let configuration = property_get(reader, "configuration").unwrap_or(0) as Id;
    if image == 0 || configuration == 0 {
        return image;
    }
    let per_inch = property_get(configuration, "pixelsPerInch").map_or(0.0, f64::from_bits);
    let image = if per_inch > 0.0 {
        image_changed(image, |info| info.scale = per_inch / 72.0)
    } else {
        image
    };
    let number = |key| property_get(configuration, key).map_or(0.0, f64::from_bits);
    let (wide, high) = (number("preferredThumbnailSize"), number("thumbnailHeight"));
    let from = image_points(image);
    let scale = crate::apple::shared::asking::ask::<f64>(image, "scale");
    if wide <= 0.0 || high <= 0.0 || from.width <= 0.0 || from.height <= 0.0 || scale <= 0.0 {
        return image;
    }
    // The thumbnail size counts pixels.
    let part = (wide / (from.width * scale)).min(high / (from.height * scale)).min(1.0);
    drawn_at_size(
        image,
        Size {
            width: (from.width * part).max(1.0),
            height: (from.height * part).max(1.0),
        },
    )
}

fn image_from(class_message: &str, argument: Id) -> Id {
    if argument == 0 {
        return 0;
    }
    runtime::send(runtime::class_named("UIImage"), class_message, &[argument])
}

fn from_file(reader: Id, url: Id) -> Id {
    let path = match url {
        0 => 0,
        url => runtime::send(url, "path", &[]),
    };
    configured(reader, image_from("imageWithContentsOfFile:", path))
}

fn from_data(reader: Id, bytes: Id) -> Id {
    if bytes != 0 && data::bytes(bytes).is_empty() {
        return 0;
    }
    configured(reader, image_from("imageWithData:", bytes))
}

extern "C" fn read_file(this: Id, _: Sel, url: Id) -> Id {
    from_file(this, url)
}

extern "C" fn read_data(this: Id, _: Sel, bytes: Id) -> Id {
    from_data(this, bytes)
}

/// Reads on the main thread, where pictures are made, and tells the block afterwards.
extern "C" fn read_file_later(this: Id, _: Sel, url: Id, completion: usize) {
    done_blocks::tell(completion, &[from_file(this, url)]);
}

extern "C" fn read_data_later(this: Id, _: Sel, bytes: Id, completion: usize) {
    done_blocks::tell(completion, &[from_data(this, bytes)]);
}

fn forget(object: Id) {
    let old = {
        let mut table = assets();
        let Some(table) = table.as_mut() else { return };
        table.of_image.remove(&object);
        let old = table.entries.remove(&object).unwrap_or_default();
        table.of_image.retain(|_, &mut asset| asset != object);
        old
    };
    for entry in old {
        counted::release(entry.image);
    }
}
