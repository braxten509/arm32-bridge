//! Tagged buffer groups: several pictures or samples of one moment, told apart by their tags.
//!
//! Used by `super::register`, `super::other_formats` and `super` (`forget`). Uses
//! `super::{tag_collections, tags, sample_states}` and `crate::apple::media::core_video`.
//!
//! Main parts, in order: status codes, the group, its format descriptions, `register`, the group
//! functions, and the sample buffers.

use std::sync::Mutex;

use super::tags::Tag;
use super::{release_any, retain_any, sample_states, tag_collections};
use crate::apple::core_data::collections;
use crate::apple::media::core_video::{
    buffer_of, make_description_part, make_sample_with_parts, with_part_ref, with_sample_ref, CmTime,
};
use crate::apple::shared::held::Kind;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const PARAMETER_WRONG: i32 = -15780;
const GROUP_MISMATCH: i32 = -12743;
/// `kCMMediaType_TaggedBufferGroup`.
const MEDIA_TYPE: u32 = u32::from_be_bytes(*b"tbgr");

struct Entry {
    collection: Id,
    buffer: Id,
}

struct Group {
    entries: Vec<Entry>,
}

impl Drop for Group {
    fn drop(&mut self) {
        for entry in self.entries.drain(..) {
            release_any(entry.collection);
            release_any(entry.buffer);
        }
    }
}

static GROUPS: Kind<Group> = Kind::new("CMTaggedBufferGroup");

/// The tags each group format description was made for.
static DESCRIPTIONS: Mutex<Vec<(Id, Vec<Vec<Tag>>)>> = Mutex::new(Vec::new());

fn group_tags(group: &Group) -> Vec<Vec<Tag>> {
    let tags = |entry: &Entry| tag_collections::tags_of(entry.collection).unwrap_or_default();
    group.entries.iter().map(tags).collect()
}

/// The tag lists of a group format description; `None` for other descriptions.
pub(super) fn tags_of_description(description: Id) -> Option<Vec<Vec<Tag>>> {
    let descriptions = DESCRIPTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let found = descriptions.iter().find(|(object, _)| *object == description);
    found.map(|(_, tags)| tags.clone())
}

pub(super) fn forget(object: Id) {
    DESCRIPTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain(|(description, _)| *description != object);
}

/// Registers the group functions.
pub(super) fn register(registry: &mut Registry) {
    GROUPS.define();
    for (name, function) in [
        ("CMTaggedBufferGroupGetTypeID", type_id as usize),
        ("CMTaggedBufferGroupCreate", create as usize),
        ("CMTaggedBufferGroupGetCount", count as usize),
        ("CMTaggedBufferGroupGetCMTagCollectionAtIndex", collection_at as usize),
        ("CMTaggedBufferGroupGetCVPixelBufferAtIndex", pixels_at as usize),
        ("CMTaggedBufferGroupGetCMSampleBufferAtIndex", sample_at as usize),
        (
            "CMTaggedBufferGroupGetNumberOfMatchesForTagCollection",
            matches as usize,
        ),
        ("CMTaggedBufferGroupGetCVPixelBufferForTag", pixels_for_tag as usize),
        (
            "CMTaggedBufferGroupGetCVPixelBufferForTagCollection",
            pixels_for as usize,
        ),
        ("CMTaggedBufferGroupGetCMSampleBufferForTag", sample_for_tag as usize),
        (
            "CMTaggedBufferGroupGetCMSampleBufferForTagCollection",
            sample_for as usize,
        ),
        (
            "CMTaggedBufferGroupFormatDescriptionCreateForTaggedBufferGroup",
            describe as usize,
        ),
        (
            "CMTaggedBufferGroupFormatDescriptionCreateForTaggedBufferGroupWithExtensions",
            describe_with as usize,
        ),
        (
            "CMTaggedBufferGroupFormatDescriptionMatchesTaggedBufferGroup",
            description_matches as usize,
        ),
        ("CMSampleBufferCreateForTaggedBufferGroup", sample_of_group as usize),
        ("CMSampleBufferGetTaggedBufferGroup", group_of_sample as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn type_id() -> usize {
    type_ids::register(GROUPS.class())
}

fn is_pixels(buffer: Id) -> bool {
    buffer_of(buffer).is_some()
}

fn is_sample(buffer: Id) -> bool {
    with_sample_ref(buffer, |_| ()).is_some()
}

unsafe extern "C" fn create(_allocator: usize, tag_lists: Id, buffers: Id, out: *mut Id) -> i32 {
    if out.is_null() || !collections::is_array(tag_lists) || !collections::is_array(buffers) {
        return PARAMETER_WRONG;
    }
    let lists = collections::array_items(tag_lists);
    let buffers = collections::array_items(buffers);
    let usable = lists.len() == buffers.len()
        && !lists.is_empty()
        && lists.iter().all(|&list| tag_collections::tags_of(list).is_some())
        && buffers.iter().all(|&buffer| is_pixels(buffer) || is_sample(buffer));
    if !usable {
        return PARAMETER_WRONG;
    }
    let entries = lists.into_iter().zip(buffers).map(|(collection, buffer)| Entry {
        collection: retain_any(collection),
        buffer: retain_any(buffer),
    });
    *out = GROUPS.make(Group {
        entries: entries.collect(),
    });
    0
}

/// The first pixel buffer a group holds, or zero.
pub(in crate::apple::media) fn first_pixels(group: Id) -> Id {
    let entries = GROUPS.value(group).map(|group| group.entries.as_slice()).unwrap_or(&[]);
    let found = entries.iter().find(|entry| is_pixels(entry.buffer));
    found.map_or(0, |entry| entry.buffer)
}

extern "C" fn count(group: Id) -> isize {
    GROUPS.value(group).map_or(0, |group| group.entries.len() as isize)
}

fn entry(group: Id, index: isize) -> Option<&'static Entry> {
    GROUPS.value(group)?.entries.get(usize::try_from(index).ok()?)
}

extern "C" fn collection_at(group: Id, index: isize) -> Id {
    entry(group, index).map_or(0, |entry| entry.collection)
}

extern "C" fn pixels_at(group: Id, index: isize) -> Id {
    entry(group, index).map_or(0, |entry| if is_pixels(entry.buffer) { entry.buffer } else { 0 })
}

extern "C" fn sample_at(group: Id, index: isize) -> Id {
    entry(group, index).map_or(0, |entry| if is_sample(entry.buffer) { entry.buffer } else { 0 })
}

/// The places of the entries that carry every one of `wanted`.
fn places(group: Id, wanted: &[Tag]) -> Vec<usize> {
    let Some(group) = GROUPS.value(group) else {
        return Vec::new();
    };
    let carried = group_tags(group);
    (0..carried.len())
        .filter(|&place| wanted.iter().all(|tag| carried[place].contains(tag)))
        .collect()
}

extern "C" fn matches(group: Id, collection: Id) -> isize {
    tag_collections::tags_of(collection).map_or(0, |wanted| places(group, &wanted).len() as isize)
}

/// The one entry that carries all of `wanted`; zero when none or several do.
unsafe fn only(group: Id, wanted: &[Tag], index: *mut isize, kind: fn(Id) -> bool) -> Id {
    let [place] = places(group, wanted)[..] else {
        return 0;
    };
    let buffer = entry(group, place as isize).map_or(0, |entry| entry.buffer);
    if !kind(buffer) {
        return 0;
    }
    if !index.is_null() {
        *index = place as isize;
    }
    buffer
}

unsafe extern "C" fn pixels_for_tag(group: Id, tag: Tag, index: *mut isize) -> Id {
    only(group, &[tag], index, is_pixels)
}

unsafe extern "C" fn pixels_for(group: Id, collection: Id, index: *mut isize) -> Id {
    tag_collections::tags_of(collection).map_or(0, |wanted| only(group, &wanted, index, is_pixels))
}

unsafe extern "C" fn sample_for_tag(group: Id, tag: Tag, index: *mut isize) -> Id {
    only(group, &[tag], index, is_sample)
}

unsafe extern "C" fn sample_for(group: Id, collection: Id, index: *mut isize) -> Id {
    tag_collections::tags_of(collection).map_or(0, |wanted| only(group, &wanted, index, is_sample))
}

unsafe extern "C" fn describe_with(_allocator: usize, group: Id, extensions: Id, out: *mut Id) -> i32 {
    let (Some(group), false) = (GROUPS.value(group), out.is_null()) else {
        return PARAMETER_WRONG;
    };
    let description = make_description_part(MEDIA_TYPE, MEDIA_TYPE, extensions);
    DESCRIPTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push((description, group_tags(group)));
    *out = description;
    0
}

unsafe extern "C" fn describe(allocator: usize, group: Id, out: *mut Id) -> i32 {
    describe_with(allocator, group, 0, out)
}

extern "C" fn description_matches(description: Id, group: Id) -> u8 {
    let group = GROUPS.value(group);
    let same = group.is_some_and(|group| tags_of_description(description) == Some(group_tags(group)));
    u8::from(same)
}

unsafe extern "C" fn sample_of_group(
    _allocator: usize,
    group: Id,
    shown_at: CmTime,
    duration: CmTime,
    description: Id,
    out: *mut Id,
) -> i32 {
    if out.is_null() || GROUPS.value(group).is_none() || with_part_ref(description, |_| ()).is_none() {
        return PARAMETER_WRONG;
    }
    if description_matches(description, group) == 0 {
        return GROUP_MISMATCH;
    }
    let sample = make_sample_with_parts(0, description, shown_at, CmTime::INVALID, duration, 1, Vec::new(), true);
    sample_states::set_group(sample, retain_any(group));
    *out = sample;
    0
}

extern "C" fn group_of_sample(sample: Id) -> Id {
    sample_states::group_of(sample)
}
