//! Other format descriptions: any kind, muxed streams, time codes, and comparing with keys left out.
//!
//! Used by `super::register` and `super` (`forget`). Uses `super::{tags, tag_collections,
//! tagged_groups}` and `crate::apple::media::core_video`.
//!
//! Main parts, in order: time code facts, `register`, making, time code questions, comparing, and
//! video questions.

use std::sync::{Mutex, MutexGuard};

use super::tags::{code, Tag, CODE, FLAGS};
use super::{tag_collections, tagged_groups};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{make_description_part, with_part_ref, CmTime};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const PARAMETER_WRONG: i32 = -12710;
const NOT_AVAILABLE: i32 = -12718;
const MUXED: u32 = code(b"muxx");
const TIME_CODE: u32 = code(b"tmcd");

#[derive(Clone, Copy)]
struct TimeCode {
    description: Id,
    frame_duration: CmTime,
    frame_quanta: u32,
    flags: u32,
}

static TIME_CODES: Mutex<Vec<TimeCode>> = Mutex::new(Vec::new());

fn time_codes() -> MutexGuard<'static, Vec<TimeCode>> {
    TIME_CODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn forget(object: Id) {
    time_codes().retain(|entry| entry.description != object);
}

/// Registers these description functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CMFormatDescriptionCreate", create as usize),
        ("CMMuxedFormatDescriptionCreate", create_muxed as usize),
        ("CMTimeCodeFormatDescriptionCreate", create_time_code as usize),
        ("CMTimeCodeFormatDescriptionGetFrameDuration", frame_duration as usize),
        ("CMTimeCodeFormatDescriptionGetFrameQuanta", frame_quanta as usize),
        ("CMTimeCodeFormatDescriptionGetTimeCodeFlags", time_code_flags as usize),
        ("CMFormatDescriptionEqualIgnoringExtensionKeys", equal_ignoring as usize),
        (
            "CMVideoFormatDescriptionGetExtensionKeysCommonWithImageBuffers",
            common_keys as usize,
        ),
        (
            "CMVideoFormatDescriptionCopyTagCollectionArray",
            tag_collection_array as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

unsafe extern "C" fn create(
    _allocator: usize,
    media_type: u32,
    media_subtype: u32,
    extensions: Id,
    out: *mut Id,
) -> i32 {
    if out.is_null() {
        return PARAMETER_WRONG;
    }
    *out = make_description_part(media_type, media_subtype, extensions);
    0
}

unsafe extern "C" fn create_muxed(allocator: usize, mux_type: u32, extensions: Id, out: *mut Id) -> i32 {
    create(allocator, MUXED, mux_type, extensions, out)
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn create_time_code(
    _allocator: usize,
    format_type: u32,
    frame_duration: CmTime,
    frame_quanta: u32,
    flags: u32,
    extensions: Id,
    out: *mut Id,
) -> i32 {
    if out.is_null() || !frame_duration.is_numeric() || frame_quanta == 0 {
        return PARAMETER_WRONG;
    }
    let description = make_description_part(TIME_CODE, format_type, extensions);
    time_codes().push(TimeCode {
        description,
        frame_duration,
        frame_quanta,
        flags,
    });
    *out = description;
    0
}

fn time_code(description: Id) -> Option<TimeCode> {
    time_codes()
        .iter()
        .find(|entry| entry.description == description)
        .copied()
}

extern "C" fn frame_duration(description: Id) -> CmTime {
    time_code(description).map_or(CmTime::INVALID, |entry| entry.frame_duration)
}

extern "C" fn frame_quanta(description: Id) -> u32 {
    time_code(description).map_or(0, |entry| entry.frame_quanta)
}

extern "C" fn time_code_flags(description: Id) -> u32 {
    time_code(description).map_or(0, |entry| entry.flags)
}

/// The key names a game listed as one string or an array of them.
fn listed_keys(keys: Id) -> Vec<String> {
    if keys == 0 {
        Vec::new()
    } else if collections::is_array(keys) {
        collections::array_items(keys).into_iter().map(string::get).collect()
    } else {
        vec![string::get(keys)]
    }
}

/// Whether two dictionaries hold equal values under every key that is not `ignored`.
fn same_entries(first: Id, second: Id, ignored: &[String], atoms_ignored: &[String]) -> bool {
    let entries = |dictionary: Id| {
        let mut entries: Vec<(String, Id)> = if dictionary == 0 {
            Vec::new()
        } else {
            let pairs = collections::dictionary_pairs(dictionary);
            pairs
                .into_iter()
                .map(|(key, value)| (string::get(key), value))
                .collect()
        };
        entries.retain(|(name, _)| !ignored.contains(name));
        entries.sort_by(|one, other| one.0.cmp(&other.0));
        entries
    };
    let (first, second) = (entries(first), entries(second));
    first.len() == second.len()
        && first.iter().zip(&second).all(|((name, value), (other_name, other))| {
            if name != other_name {
                false
            } else if name == "SampleDescriptionExtensionAtoms" {
                same_entries(*value, *other, atoms_ignored, &[])
            } else {
                value == other || runtime::send(*value, "isEqual:", &[*other]) != 0
            }
        })
}

unsafe extern "C" fn equal_ignoring(first: Id, second: Id, keys: Id, atom_keys: Id) -> u8 {
    let facts = |description: Id| {
        with_part_ref(description, |part| {
            let sound = part.format.as_ref().map(|format| **format);
            (
                (part.media_type, part.media_subtype, part.width, part.height),
                sound,
                part.extensions,
            )
        })
    };
    let (Some(one), Some(other)) = (facts(first), facts(second)) else {
        return u8::from(first == second);
    };
    let same = one.0 == other.0
        && one.1 == other.1
        && same_entries(one.2, other.2, &listed_keys(keys), &listed_keys(atom_keys));
    u8::from(same)
}

/// The extensions a video description and a picture buffer have in common.
const SHARED_KEYS: [&str; 11] = [
    "CVImageBufferColorPrimaries",
    "CVImageBufferTransferFunction",
    "CVImageBufferGammaLevel",
    "CVImageBufferYCbCrMatrix",
    "CVImageBufferICCProfile",
    "CVCleanAperture",
    "CVPixelAspectRatio",
    "CVImageBufferChromaLocationTopField",
    "CVImageBufferChromaLocationBottomField",
    "CVFieldCount",
    "CVFieldDetail",
];

extern "C" fn common_keys() -> Id {
    static KEYS: std::sync::OnceLock<Id> = std::sync::OnceLock::new();
    *KEYS.get_or_init(|| {
        let keys: Vec<Id> = SHARED_KEYS.iter().map(|key| string::hand_out(key)).collect();
        collections::array_from(&keys)
    })
}

/// The tags of each eye a description says it holds.
fn eye_tags(description: Id) -> Vec<Vec<Tag>> {
    let extensions = with_part_ref(description, |part| part.extensions).unwrap_or(0);
    if extensions == 0 {
        return Vec::new();
    }
    let video = Tag::new(b"mdia", CODE, code(b"vide") as u64);
    [("HasLeftStereoEyeView", 1), ("HasRightStereoEyeView", 2)]
        .into_iter()
        .filter(|(key, _)| {
            let value = collections::dictionary_named(extensions, key);
            collections::is_number(value) && collections::number_as_i64(value) != 0
        })
        .map(|(_, eye)| vec![video, Tag::new(b"eyes", FLAGS, eye)])
        .collect()
}

unsafe extern "C" fn tag_collection_array(description: Id, out: *mut Id) -> i32 {
    if out.is_null() || with_part_ref(description, |_| ()).is_none() {
        return PARAMETER_WRONG;
    }
    let lists = tagged_groups::tags_of_description(description).unwrap_or_else(|| eye_tags(description));
    if lists.is_empty() {
        *out = 0;
        return NOT_AVAILABLE;
    }
    let collections_made: Vec<Id> = lists.into_iter().map(tag_collections::make).collect();
    *out = collections::array_from(&collections_made);
    for collection in collections_made {
        crate::apple::shared::counted::release(collection);
    }
    0
}
