//! The list of segments of a `UISegmentedControl`: titles, images, widths, and which are enabled.
//!
//! Used by `segmented_control`, which draws them and calls `register`, `list`, and `take_items`.
//! Uses `super::{auto_layout, helpers}`, `core_data::string`, `graphics::geometry`, `shared::{counted, object}`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: the `Segment` record and table, `register`, reading and changing the list,
//! and the Objective-C methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::auto_layout::own_size_changed;
use super::helpers::copied;
use super::segmented_control::{refresh, selected_index, store_selected};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

/// One segment.
#[derive(Clone, Copy)]
pub(super) struct Segment {
    /// A retained copy of the title, or 0.
    pub(super) title: Id,
    /// The retained image, or 0.
    pub(super) image: Id,
    pub(super) enabled: bool,
    /// The set width in points; 0 sizes it by itself.
    pub(super) width: f64,
    pub(super) offset: Size,
}

static SEGMENTS: Mutex<Option<HashMap<Id, Vec<Segment>>>> = Mutex::new(None);

/// Registers the segment methods on `UISegmentedControl`.
pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("numberOfSegments", count as usize),
            ("insertSegmentWithTitle:atIndex:animated:", insert_title as usize),
            ("insertSegmentWithImage:atIndex:animated:", insert_image as usize),
            ("removeSegmentAtIndex:animated:", remove as usize),
            ("removeAllSegments", remove_all as usize),
            ("setTitle:forSegmentAtIndex:", set_title as usize),
            ("titleForSegmentAtIndex:", title as usize),
            ("setImage:forSegmentAtIndex:", set_image as usize),
            ("imageForSegmentAtIndex:", image as usize),
            ("setEnabled:forSegmentAtIndex:", set_segment_enabled as usize),
            ("isEnabledForSegmentAtIndex:", segment_enabled as usize),
            ("setWidth:forSegmentAtIndex:", set_width as usize),
            ("widthForSegmentAtIndex:", width as usize),
            ("setContentOffset:forSegmentAtIndex:", set_offset as usize),
            ("contentOffsetForSegmentAtIndex:", offset as usize),
        ],
    );
}

/// The control's segments from left to right.
pub(super) fn list(control: Id) -> Vec<Segment> {
    SEGMENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|all| all.get(&control))
        .cloned()
        .unwrap_or_default()
}

/// Fills the control from `-initWithItems:`: each item is a title or an image.
pub(super) fn take_items(control: Id, items: &[Id]) {
    let made: Vec<Segment> = items
        .iter()
        .map(|&item| {
            if string::is_string(item) {
                made(copied(item), 0)
            } else {
                made(0, item)
            }
        })
        .collect();
    change(control, |list| *list = made);
}

/// A new segment; the image is retained (the title is already a copy of ours).
fn made(title: Id, image: Id) -> Segment {
    counted::retain(title);
    counted::retain(image);
    Segment {
        title,
        image,
        enabled: true,
        width: 0.0,
        offset: Size::default(),
    }
}

fn change<Output>(control: Id, action: impl FnOnce(&mut Vec<Segment>) -> Output) -> Output {
    let output = action(
        SEGMENTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .entry(control)
            .or_default(),
    );
    own_size_changed(control);
    output
}

/// The index UIKit uses for `index`: past the end means the last segment.
fn clamped(index: usize, count: usize) -> Option<usize> {
    (count > 0).then(|| index.min(count - 1))
}

/// Changes the segment at `index` and redraws.
fn edit(control: Id, index: usize, action: impl FnOnce(&mut Segment)) {
    change(control, |list| {
        if let Some(index) = clamped(index, list.len()) {
            action(&mut list[index]);
        }
    });
    refresh(control, None);
}

fn read(control: Id, index: usize) -> Option<Segment> {
    let list = list(control);
    clamped(index, list.len()).map(|index| list[index])
}

/// Puts a new segment at `index`, keeping the same one chosen.
fn insert(control: Id, segment: Segment, index: usize) {
    let at = change(control, |list| {
        let at = index.min(list.len());
        list.insert(at, segment);
        at as isize
    });
    let selected = selected_index(control, 0);
    if selected >= at {
        store_selected(control, selected + 1);
    }
    refresh(control, None);
}

extern "C" fn count(this: Id, _: Sel) -> usize {
    list(this).len()
}

extern "C" fn insert_title(this: Id, _: Sel, title: Id, index: usize, _animated: u8) {
    insert(this, made(copied(title), 0), index);
}

extern "C" fn insert_image(this: Id, _: Sel, image: Id, index: usize, _animated: u8) {
    insert(this, made(0, image), index);
}

extern "C" fn remove(this: Id, _: Sel, index: usize, _animated: u8) {
    let gone = change(this, |list| {
        clamped(index, list.len()).map(|at| (at as isize, list.remove(at)))
    });
    if let Some((at, segment)) = gone {
        counted::release(segment.title);
        counted::release(segment.image);
        let selected = selected_index(this, 0);
        if selected == at {
            store_selected(this, -1);
        } else if selected > at {
            store_selected(this, selected - 1);
        }
        refresh(this, None);
    }
}

extern "C" fn remove_all(this: Id, _: Sel) {
    let gone = change(this, std::mem::take);
    for segment in gone {
        counted::release(segment.title);
        counted::release(segment.image);
    }
    store_selected(this, -1);
    refresh(this, None);
}

/// A title replaces the segment's image, as on iOS.
extern "C" fn set_title(this: Id, _: Sel, title: Id, index: usize) {
    let new = copied(title);
    counted::retain(new);
    let mut old = (0, 0);
    edit(this, index, |segment| {
        old = (segment.title, segment.image);
        (segment.title, segment.image) = (new, 0);
    });
    counted::release(old.0);
    counted::release(old.1);
}

extern "C" fn title(this: Id, _: Sel, index: usize) -> Id {
    read(this, index).map_or(0, |segment| segment.title)
}

extern "C" fn set_image(this: Id, _: Sel, image: Id, index: usize) {
    counted::retain(image);
    let mut old = (0, 0);
    edit(this, index, |segment| {
        old = (segment.title, segment.image);
        (segment.title, segment.image) = (0, image);
    });
    counted::release(old.0);
    counted::release(old.1);
}

extern "C" fn image(this: Id, _: Sel, index: usize) -> Id {
    read(this, index).map_or(0, |segment| segment.image)
}

extern "C" fn set_segment_enabled(this: Id, _: Sel, enabled: u8, index: usize) {
    edit(this, index, |segment| segment.enabled = enabled != 0);
}

extern "C" fn segment_enabled(this: Id, _: Sel, index: usize) -> bool {
    read(this, index).is_some_and(|segment| segment.enabled)
}

extern "C" fn set_width(this: Id, _: Sel, width: f64, index: usize) {
    let clean = if width.is_finite() { width.max(0.0) } else { 0.0 };
    edit(this, index, |segment| segment.width = clean);
}

extern "C" fn width(this: Id, _: Sel, index: usize) -> f64 {
    read(this, index).map_or(0.0, |segment| segment.width)
}

extern "C" fn set_offset(this: Id, _: Sel, offset: Size, index: usize) {
    edit(this, index, |segment| segment.offset = offset);
}

extern "C" fn offset(this: Id, _: Sel, index: usize) -> Size {
    read(this, index).map_or(Size::default(), |segment| segment.offset)
}
