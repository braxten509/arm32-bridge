//! `CMTagCollection`: a set of tags, with the set arithmetic and the ways to save one.
//!
//! Used by `super::register`, `super::tagged_groups` and `super::other_formats`. Uses
//! `super::tags` and `crate::apple::shared::{held, type_ids}`.
//!
//! Main parts, in order: status codes, the collection, `register`, making, reading, changing,
//! set arithmetic, and saving.

use std::sync::Mutex;

use super::tags::Tag;
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::held::Kind;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const PARAMETER_WRONG: i32 = -15740;
const NOT_FOUND: i32 = -15745;
const BAD_DICTIONARY: i32 = -15746;
const NO_ROOM: i32 = -15747;
const BAD_DATA: i32 = -15744;

const TAG_LENGTH: usize = std::mem::size_of::<Tag>();

/// The tags are kept in order and never twice.
struct Collection {
    tags: Mutex<Vec<Tag>>,
}

static COLLECTIONS: Kind<Collection> = Kind::new("CMTagCollection");

fn sorted(mut tags: Vec<Tag>) -> Vec<Tag> {
    tags.retain(Tag::is_valid);
    tags.sort_unstable();
    tags.dedup();
    tags
}

pub(super) fn make(tags: Vec<Tag>) -> Id {
    COLLECTIONS.make(Collection {
        tags: Mutex::new(sorted(tags)),
    })
}

/// The tags of a collection; `None` when it isn't one.
pub(super) fn tags_of(collection: Id) -> Option<Vec<Tag>> {
    let collection = COLLECTIONS.value(collection)?;
    Some(
        collection
            .tags
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone(),
    )
}

fn change(collection: Id, work: impl FnOnce(&mut Vec<Tag>)) -> i32 {
    let Some(collection) = COLLECTIONS.value(collection) else {
        return PARAMETER_WRONG;
    };
    let mut tags = collection.tags.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(&mut tags);
    let all = std::mem::take(&mut *tags);
    *tags = sorted(all);
    0
}

/// Registers the collection functions.
pub(super) fn register(registry: &mut Registry) {
    COLLECTIONS.define();
    for (name, function) in [
        ("CMTagCollectionGetTypeID", type_id as usize),
        ("CMTagCollectionCreate", create as usize),
        ("CMTagCollectionCreateMutable", create_mutable as usize),
        ("CMTagCollectionCreateCopy", create_copy as usize),
        ("CMTagCollectionCreateMutableCopy", create_copy as usize),
        ("CMTagCollectionGetCount", count as usize),
        ("CMTagCollectionContainsTag", contains as usize),
        ("CMTagCollectionContainsTagsOfCollection", contains_all as usize),
        ("CMTagCollectionContainsSpecifiedTags", contains_listed as usize),
        ("CMTagCollectionContainsCategory", contains_category as usize),
        ("CMTagCollectionGetCountOfCategory", category_count as usize),
        ("CMTagCollectionGetTags", get_tags as usize),
        ("CMTagCollectionGetTagsWithCategory", get_of_category as usize),
        ("CMTagCollectionCountTagsWithFilterFunction", count_passing as usize),
        ("CMTagCollectionGetTagsWithFilterFunction", get_passing as usize),
        ("CMTagCollectionCopyTagsOfCategories", copy_of_categories as usize),
        ("CMTagCollectionApply", apply as usize),
        ("CMTagCollectionApplyUntil", apply_until as usize),
        ("CMTagCollectionAddTag", add as usize),
        ("CMTagCollectionRemoveTag", remove as usize),
        ("CMTagCollectionAddTagsFromCollection", add_collection as usize),
        ("CMTagCollectionAddTagsFromArray", add_listed as usize),
        ("CMTagCollectionRemoveAllTags", remove_all as usize),
        ("CMTagCollectionRemoveAllTagsOfCategory", remove_category as usize),
        ("CMTagCollectionCreateUnion", union as usize),
        ("CMTagCollectionCreateIntersection", intersection as usize),
        ("CMTagCollectionCreateDifference", difference as usize),
        ("CMTagCollectionCreateExclusiveOr", exclusive_or as usize),
        ("CMTagCollectionCopyDescription", copy_description as usize),
        ("CMTagCollectionCopyAsDictionary", copy_dictionary as usize),
        ("CMTagCollectionCreateFromDictionary", create_from_dictionary as usize),
        ("CMTagCollectionCopyAsData", copy_data as usize),
        ("CMTagCollectionCreateFromData", create_from_data as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn type_id() -> usize {
    type_ids::register(COLLECTIONS.class())
}

/// A game's C array of tags.
///
/// # Safety
/// `tags` points at `count` tags, unless `count` is not positive.
unsafe fn listed<'a>(tags: *const Tag, count: isize) -> &'a [Tag] {
    if tags.is_null() || count <= 0 {
        &[]
    } else {
        std::slice::from_raw_parts(tags, count as usize)
    }
}

unsafe fn give(out: *mut Id, tags: Vec<Tag>) -> i32 {
    if out.is_null() {
        return PARAMETER_WRONG;
    }
    *out = make(tags);
    0
}

unsafe extern "C" fn create(_allocator: usize, tags: *const Tag, count: isize, out: *mut Id) -> i32 {
    if count < 0 || (tags.is_null() && count > 0) {
        return PARAMETER_WRONG;
    }
    give(out, listed(tags, count).to_vec())
}

unsafe extern "C" fn create_mutable(_allocator: usize, _capacity: isize, out: *mut Id) -> i32 {
    give(out, Vec::new())
}

unsafe extern "C" fn create_copy(source: Id, _allocator: usize, out: *mut Id) -> i32 {
    match tags_of(source) {
        Some(tags) => give(out, tags),
        None => PARAMETER_WRONG,
    }
}

extern "C" fn count(collection: Id) -> isize {
    tags_of(collection).map_or(0, |tags| tags.len() as isize)
}

extern "C" fn contains(collection: Id, tag: Tag) -> u8 {
    u8::from(tags_of(collection).is_some_and(|tags| tags.contains(&tag)))
}

extern "C" fn contains_all(collection: Id, other: Id) -> u8 {
    let (Some(tags), Some(wanted)) = (tags_of(collection), tags_of(other)) else {
        return 0;
    };
    u8::from(wanted.iter().all(|tag| tags.contains(tag)))
}

unsafe extern "C" fn contains_listed(collection: Id, wanted: *const Tag, count: isize) -> u8 {
    let Some(tags) = tags_of(collection) else {
        return 0;
    };
    u8::from(listed(wanted, count).iter().all(|tag| tags.contains(tag)))
}

fn of_category(collection: Id, category: u32) -> Vec<Tag> {
    let mut tags = tags_of(collection).unwrap_or_default();
    tags.retain(|tag| tag.category == category);
    tags
}

extern "C" fn contains_category(collection: Id, category: u32) -> u8 {
    u8::from(!of_category(collection, category).is_empty())
}

extern "C" fn category_count(collection: Id, category: u32) -> isize {
    of_category(collection, category).len() as isize
}

/// Copies as many of `tags` as fit into the game's array and says how many went in.
unsafe fn copy_out(tags: &[Tag], out: *mut Tag, room: isize, copied: *mut isize) -> i32 {
    if out.is_null() || room < 0 {
        return PARAMETER_WRONG;
    }
    let fitting = tags.len().min(room as usize);
    std::ptr::copy_nonoverlapping(tags.as_ptr(), out, fitting);
    if !copied.is_null() {
        *copied = fitting as isize;
    }
    if fitting < tags.len() {
        NO_ROOM
    } else {
        0
    }
}

unsafe extern "C" fn get_tags(collection: Id, out: *mut Tag, room: isize, copied: *mut isize) -> i32 {
    match tags_of(collection) {
        Some(tags) => copy_out(&tags, out, room, copied),
        None => PARAMETER_WRONG,
    }
}

unsafe extern "C" fn get_of_category(
    collection: Id,
    category: u32,
    out: *mut Tag,
    room: isize,
    copied: *mut isize,
) -> i32 {
    copy_out(&of_category(collection, category), out, room, copied)
}

type Filter = extern "C" fn(Tag, usize) -> u8;

fn passing(collection: Id, filter: Option<Filter>, context: usize) -> Vec<Tag> {
    let mut tags = tags_of(collection).unwrap_or_default();
    if let Some(filter) = filter {
        tags.retain(|&tag| filter(tag, context) != 0);
    }
    tags
}

extern "C" fn count_passing(collection: Id, filter: Option<Filter>, context: usize) -> isize {
    passing(collection, filter, context).len() as isize
}

unsafe extern "C" fn get_passing(
    collection: Id,
    out: *mut Tag,
    room: isize,
    copied: *mut isize,
    filter: Option<Filter>,
    context: usize,
) -> i32 {
    copy_out(&passing(collection, filter, context), out, room, copied)
}

unsafe extern "C" fn copy_of_categories(
    _allocator: usize,
    collection: Id,
    categories: *const u32,
    count: isize,
    out: *mut Id,
) -> i32 {
    let (Some(mut tags), false) = (tags_of(collection), categories.is_null() || count < 0) else {
        return PARAMETER_WRONG;
    };
    let wanted = std::slice::from_raw_parts(categories, count as usize);
    tags.retain(|tag| wanted.contains(&tag.category));
    give(out, tags)
}

extern "C" fn apply(collection: Id, applier: Option<extern "C" fn(Tag, usize)>, context: usize) {
    let Some(applier) = applier else {
        return;
    };
    for tag in tags_of(collection).unwrap_or_default() {
        applier(tag, context);
    }
}

extern "C" fn apply_until(collection: Id, filter: Option<Filter>, context: usize) -> Tag {
    let found = filter.and_then(|filter| {
        let tags = tags_of(collection).unwrap_or_default();
        tags.into_iter().find(|&tag| filter(tag, context) != 0)
    });
    found.unwrap_or_default()
}

extern "C" fn add(collection: Id, tag: Tag) -> i32 {
    if !tag.is_valid() {
        return PARAMETER_WRONG;
    }
    change(collection, |tags| tags.push(tag))
}

extern "C" fn remove(collection: Id, tag: Tag) -> i32 {
    if contains(collection, tag) == 0 {
        return NOT_FOUND;
    }
    change(collection, |tags| tags.retain(|&kept| kept != tag))
}

extern "C" fn add_collection(collection: Id, other: Id) -> i32 {
    match tags_of(other) {
        Some(added) => change(collection, |tags| tags.extend(added)),
        None => PARAMETER_WRONG,
    }
}

unsafe extern "C" fn add_listed(collection: Id, added: *const Tag, count: isize) -> i32 {
    let added = listed(added, count);
    change(collection, |tags| tags.extend_from_slice(added))
}

extern "C" fn remove_all(collection: Id) -> i32 {
    change(collection, Vec::clear)
}

extern "C" fn remove_category(collection: Id, category: u32) -> i32 {
    change(collection, |tags| tags.retain(|tag| tag.category != category))
}

/// Makes a collection of the tags of either side for which `keep(in first, in second)` holds.
unsafe fn combine(first: Id, second: Id, out: *mut Id, keep: fn(bool, bool) -> bool) -> i32 {
    let (Some(first), Some(second)) = (tags_of(first), tags_of(second)) else {
        return PARAMETER_WRONG;
    };
    let mut all: Vec<Tag> = first.iter().chain(&second).copied().collect();
    all.retain(|tag| keep(first.contains(tag), second.contains(tag)));
    give(out, all)
}

unsafe extern "C" fn union(first: Id, second: Id, out: *mut Id) -> i32 {
    combine(first, second, out, |one, other| one || other)
}

unsafe extern "C" fn intersection(first: Id, second: Id, out: *mut Id) -> i32 {
    combine(first, second, out, |one, other| one && other)
}

unsafe extern "C" fn difference(first: Id, second: Id, out: *mut Id) -> i32 {
    combine(first, second, out, |one, other| one && !other)
}

unsafe extern "C" fn exclusive_or(first: Id, second: Id, out: *mut Id) -> i32 {
    combine(first, second, out, |one, other| one != other)
}

extern "C" fn copy_description(_allocator: usize, collection: Id) -> Id {
    let tags = tags_of(collection).unwrap_or_default();
    let listed: Vec<String> = tags.iter().map(Tag::description).collect();
    string::make(&format!("CMTagCollection{{{}}}", listed.join(", ")))
}

extern "C" fn copy_dictionary(collection: Id, _allocator: usize) -> Id {
    let Some(tags) = tags_of(collection) else {
        return 0;
    };
    let entries: Vec<Id> = tags
        .iter()
        .map(|tag| crate::apple::shared::counted::autorelease(tag.dictionary()))
        .collect();
    collections::dictionary_from(&[(string::hand_out("tags"), collections::array_autoreleased(&entries))])
}

unsafe extern "C" fn create_from_dictionary(dictionary: Id, _allocator: usize, out: *mut Id) -> i32 {
    if !collections::is_dictionary(dictionary) {
        return PARAMETER_WRONG;
    }
    let list = collections::dictionary_named(dictionary, "tags");
    if !collections::is_array(list) {
        return BAD_DICTIONARY;
    }
    let entries = collections::array_items(list);
    let tags: Option<Vec<Tag>> = entries.into_iter().map(Tag::from_dictionary).collect();
    match tags {
        Some(tags) => give(out, tags),
        None => BAD_DICTIONARY,
    }
}

/// The saved form is the tags one after another.
extern "C" fn copy_data(collection: Id, _allocator: usize) -> Id {
    let Some(tags) = tags_of(collection) else {
        return 0;
    };
    let mut saved = Vec::with_capacity(tags.len() * TAG_LENGTH);
    for tag in tags {
        saved.extend_from_slice(&tag.category.to_le_bytes());
        saved.extend_from_slice(&tag.data_type.to_le_bytes());
        saved.extend_from_slice(&tag.value.to_le_bytes());
    }
    data::make(&saved)
}

unsafe extern "C" fn create_from_data(saved: Id, _allocator: usize, out: *mut Id) -> i32 {
    if !data::is_data(saved) {
        return PARAMETER_WRONG;
    }
    let bytes = data::bytes(saved);
    if !bytes.len().is_multiple_of(TAG_LENGTH) {
        return BAD_DATA;
    }
    let tags = bytes.chunks_exact(TAG_LENGTH).map(|chunk| {
        let mut whole = [0; TAG_LENGTH];
        whole.copy_from_slice(chunk);
        let all = u128::from_le_bytes(whole);
        Tag {
            category: all as u32,
            data_type: (all >> 32) as u32,
            value: (all >> 64) as u64,
        }
    });
    give(out, tags.collect())
}
