//! `PHPickerFilter`: which kinds of pictures and videos the photo picker offers.
//!
//! Used by `super::register` and `super::picker`. Uses `crate::apple::shared` and
//! `crate::apple::core_data::collections`.
//!
//! Main parts, in order: `register`, the fixed filters, the combined ones, and `kinds_of`.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::described::add_properties;
use crate::apple::shared::described::Kind;
use crate::apple::shared::object::{class_methods, define_class};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The two kinds Android's picker tells apart.
pub(super) const IMAGES: u64 = 1;
pub(super) const VIDEOS: u64 = 2;
const EVERY_KIND: u64 = IMAGES | VIDEOS;

/// Each fixed filter: what it may match, and which kind it matches as a whole.
const FIXED: [(&str, u64, u64); 14] = [
    ("imagesFilter", IMAGES, IMAGES),
    ("videosFilter", VIDEOS, VIDEOS),
    ("livePhotosFilter", IMAGES, 0),
    ("depthEffectPhotosFilter", IMAGES, 0),
    ("burstsFilter", IMAGES, 0),
    ("panoramasFilter", IMAGES, 0),
    ("screenshotsFilter", IMAGES, 0),
    ("screenRecordingsFilter", VIDEOS, 0),
    ("slomoVideosFilter", VIDEOS, 0),
    ("timelapseVideosFilter", VIDEOS, 0),
    ("cinematicVideosFilter", VIDEOS, 0),
    ("spatialMediaFilter", EVERY_KIND, 0),
    ("landscapeAspectRatioFilter", EVERY_KIND, 0),
    ("portraitAspectRatioFilter", EVERY_KIND, 0),
];

const PROPERTIES: &[(&str, Kind)] = &[("may", Kind::Whole(0)), ("whole", Kind::Whole(0))];

/// The one object of each fixed filter, so asking twice gives the same one.
static MADE: Mutex<Option<HashMap<&'static str, Id>>> = Mutex::new(None);

pub(super) fn register() {
    let class = define_class("PHPickerFilter", "NSObject", 8);
    add_properties(class, PROPERTIES);
    let fixed: Vec<(&str, usize)> = FIXED.iter().map(|(name, ..)| (*name, fixed as usize)).collect();
    class_methods(class, &fixed);
    class_methods(
        class,
        &[
            ("playbackStyleFilter:", playback as usize),
            ("anyFilterMatchingSubfilters:", any_of as usize),
            ("allFilterMatchingSubfilters:", all_of as usize),
            ("notFilterOfSubfilter:", not as usize),
        ],
    );
}

/// A new filter, owned by the caller.
fn filter(may: u64, whole: u64) -> Id {
    let filter = runtime::alloc_instance(runtime::class_named("PHPickerFilter"));
    property_set(filter, "may", may);
    property_set(filter, "whole", whole);
    filter
}

/// What a filter may match; no filter at all matches everything.
pub(super) fn kinds_of(object: Id) -> u64 {
    match object {
        0 => EVERY_KIND,
        object => property_get(object, "may").unwrap_or(EVERY_KIND),
    }
}

fn whole_of(object: Id) -> u64 {
    property_get(object, "whole").unwrap_or(0)
}

extern "C" fn fixed(_this: Class, selector: Sel) -> Id {
    let asked = runtime::lock().sel_name(selector).to_string();
    let Some(&(name, may, whole)) = FIXED.iter().find(|(name, ..)| *name == asked) else {
        return 0;
    };
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&kept) = made.get_or_insert_with(HashMap::new).get(name) {
        return kept;
    }
    let object = filter(may, whole);
    made.get_or_insert_with(HashMap::new).insert(name, object);
    object
}

/// `PHAssetPlaybackStyle`: pictures are 1 to 3, videos 4 and 5.
extern "C" fn playback(_this: Class, _: Sel, style: isize) -> Id {
    let (may, whole) = match style {
        1..=3 => (IMAGES, 0),
        4 | 5 => (VIDEOS, 0),
        _ => (0, 0),
    };
    counted::autorelease(filter(may, whole))
}

fn members(list: Id) -> Vec<Id> {
    match list {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

extern "C" fn any_of(_this: Class, _: Sel, list: Id) -> Id {
    let (may, whole) = members(list).into_iter().fold((0, 0), |(may, whole), member| {
        (may | kinds_of(member), whole | whole_of(member))
    });
    counted::autorelease(filter(may, whole))
}

extern "C" fn all_of(_this: Class, _: Sel, list: Id) -> Id {
    let (may, whole) = members(list)
        .into_iter()
        .fold((EVERY_KIND, EVERY_KIND), |(may, whole), member| {
            (may & kinds_of(member), whole & whole_of(member))
        });
    counted::autorelease(filter(may, whole))
}

/// What the other filter matches as a whole is gone; what it never matches stays whole.
extern "C" fn not(_this: Class, _: Sel, other: Id) -> Id {
    let may = EVERY_KIND & !whole_of(other);
    let whole = EVERY_KIND & !kinds_of(other);
    counted::autorelease(filter(may, whole))
}
