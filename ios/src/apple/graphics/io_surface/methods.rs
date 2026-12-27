//! Objective-C methods on the `IOSurface` class delegating directly to the C `IOSurface` core.
//!
//! Used by `super::register` so Swift and Objective-C callers using `IOSurface` objects share
//! exact state, memory, locks, seeds, use counts, and attachments with the `IOSurfaceRef` C API.
//!
//! Uses `super` C functions and `crate::apple::shared::{counted, object}`.
//!
//! Main parts, in order: `register`, initializer and lock handlers, dimension/plane accessors,
//! attachment handlers, and use-count/purgeable handlers.

use std::sync::Mutex;

use super::symbols::{
    surface_alloc_size, surface_allows_casting, surface_base_address, surface_bytes_per_element, surface_bytes_per_row,
    surface_copy_all_values, surface_copy_value, surface_decrement_use, surface_element_height, surface_element_width,
    surface_height, surface_increment_use, surface_is_in_use, surface_lock, surface_pixel_format,
    surface_plane_base_address, surface_plane_bytes_per_element, surface_plane_bytes_per_row, surface_plane_count,
    surface_plane_element_height, surface_plane_element_width, surface_plane_height, surface_plane_width,
    surface_remove_all_values, surface_remove_value, surface_seed, surface_set_purgeable, surface_set_value,
    surface_set_values, surface_unlock, surface_use_count, surface_width,
};
use super::{build_from_properties, register_surface_id, SURFACES};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

/// Attaches all documented Objective-C methods onto `IOSurface`.
pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("initWithProperties:", objc_init_properties as usize),
            ("lockWithOptions:seed:", objc_lock as usize),
            ("unlockWithOptions:seed:", objc_unlock as usize),
            ("allocationSize", objc_alloc_size as usize),
            ("width", objc_width as usize),
            ("height", objc_height as usize),
            ("baseAddress", objc_base_address as usize),
            ("pixelFormat", objc_pixel_format as usize),
            ("bytesPerRow", objc_bytes_per_row as usize),
            ("bytesPerElement", objc_bytes_per_element as usize),
            ("elementWidth", objc_element_width as usize),
            ("elementHeight", objc_element_height as usize),
            ("seed", objc_seed as usize),
            ("planeCount", objc_plane_count as usize),
            ("widthOfPlaneAtIndex:", objc_plane_width as usize),
            ("heightOfPlaneAtIndex:", objc_plane_height as usize),
            ("bytesPerRowOfPlaneAtIndex:", objc_plane_bytes_per_row as usize),
            ("bytesPerElementOfPlaneAtIndex:", objc_plane_bytes_per_element as usize),
            ("elementWidthOfPlaneAtIndex:", objc_plane_element_width as usize),
            ("elementHeightOfPlaneAtIndex:", objc_plane_element_height as usize),
            ("baseAddressOfPlaneAtIndex:", objc_plane_base_address as usize),
            ("setAttachment:forKey:", objc_set_attachment as usize),
            ("attachmentForKey:", objc_attachment as usize),
            ("removeAttachmentForKey:", objc_remove_attachment as usize),
            ("setAllAttachments:", objc_set_all_attachments as usize),
            ("allAttachments", objc_all_attachments as usize),
            ("removeAllAttachments", objc_remove_all_attachments as usize),
            ("isInUse", objc_is_in_use as usize),
            ("incrementUseCount", objc_increment_use as usize),
            ("decrementUseCount", objc_decrement_use as usize),
            ("localUseCount", objc_local_use_count as usize),
            ("allowsPixelSizeCasting", objc_allows_casting as usize),
            ("setPurgeable:oldState:", objc_set_purgeable as usize),
        ],
    );
}

extern "C" fn objc_init_properties(this: Id, _: Sel, properties: Id) -> Id {
    let Some(data) = build_from_properties(properties) else {
        return 0;
    };
    let id = data.id;
    let adopted = SURFACES.adopt(this, Mutex::new(data));
    register_surface_id(id, adopted);
    adopted
}

extern "C" fn objc_lock(this: Id, _: Sel, options: u32, seed: *mut u32) -> i32 {
    surface_lock(this, options, seed)
}

extern "C" fn objc_unlock(this: Id, _: Sel, options: u32, seed: *mut u32) -> i32 {
    surface_unlock(this, options, seed)
}

extern "C" fn objc_alloc_size(this: Id, _: Sel) -> isize {
    surface_alloc_size(this) as isize
}

extern "C" fn objc_width(this: Id, _: Sel) -> isize {
    surface_width(this) as isize
}

extern "C" fn objc_height(this: Id, _: Sel) -> isize {
    surface_height(this) as isize
}

extern "C" fn objc_base_address(this: Id, _: Sel) -> usize {
    surface_base_address(this)
}

extern "C" fn objc_pixel_format(this: Id, _: Sel) -> u32 {
    surface_pixel_format(this)
}

extern "C" fn objc_bytes_per_row(this: Id, _: Sel) -> isize {
    surface_bytes_per_row(this) as isize
}

extern "C" fn objc_bytes_per_element(this: Id, _: Sel) -> isize {
    surface_bytes_per_element(this) as isize
}

extern "C" fn objc_element_width(this: Id, _: Sel) -> isize {
    surface_element_width(this) as isize
}

extern "C" fn objc_element_height(this: Id, _: Sel) -> isize {
    surface_element_height(this) as isize
}

extern "C" fn objc_seed(this: Id, _: Sel) -> u32 {
    surface_seed(this)
}

extern "C" fn objc_plane_count(this: Id, _: Sel) -> usize {
    surface_plane_count(this)
}

extern "C" fn objc_plane_width(this: Id, _: Sel, index: usize) -> isize {
    surface_plane_width(this, index) as isize
}

extern "C" fn objc_plane_height(this: Id, _: Sel, index: usize) -> isize {
    surface_plane_height(this, index) as isize
}

extern "C" fn objc_plane_bytes_per_row(this: Id, _: Sel, index: usize) -> isize {
    surface_plane_bytes_per_row(this, index) as isize
}

extern "C" fn objc_plane_bytes_per_element(this: Id, _: Sel, index: usize) -> isize {
    surface_plane_bytes_per_element(this, index) as isize
}

extern "C" fn objc_plane_element_width(this: Id, _: Sel, index: usize) -> isize {
    surface_plane_element_width(this, index) as isize
}

extern "C" fn objc_plane_element_height(this: Id, _: Sel, index: usize) -> isize {
    surface_plane_element_height(this, index) as isize
}

extern "C" fn objc_plane_base_address(this: Id, _: Sel, index: usize) -> usize {
    surface_plane_base_address(this, index)
}

extern "C" fn objc_set_attachment(this: Id, _: Sel, object: Id, key: Id) {
    surface_set_value(this, key, object);
}

extern "C" fn objc_attachment(this: Id, _: Sel, key: Id) -> Id {
    let copied = surface_copy_value(this, key);
    if copied != 0 {
        counted::autorelease(copied)
    } else {
        0
    }
}

extern "C" fn objc_remove_attachment(this: Id, _: Sel, key: Id) {
    surface_remove_value(this, key);
}

extern "C" fn objc_set_all_attachments(this: Id, _: Sel, dictionary: Id) {
    surface_set_values(this, dictionary);
}

extern "C" fn objc_all_attachments(this: Id, _: Sel) -> Id {
    let copied = surface_copy_all_values(this);
    if copied != 0 {
        counted::autorelease(copied)
    } else {
        0
    }
}

extern "C" fn objc_remove_all_attachments(this: Id, _: Sel) {
    surface_remove_all_values(this);
}

extern "C" fn objc_is_in_use(this: Id, _: Sel) -> bool {
    surface_is_in_use(this)
}

extern "C" fn objc_increment_use(this: Id, _: Sel) {
    surface_increment_use(this);
}

extern "C" fn objc_decrement_use(this: Id, _: Sel) {
    surface_decrement_use(this);
}

extern "C" fn objc_local_use_count(this: Id, _: Sel) -> i32 {
    surface_use_count(this)
}

extern "C" fn objc_allows_casting(this: Id, _: Sel) -> bool {
    surface_allows_casting(this)
}

extern "C" fn objc_set_purgeable(this: Id, _: Sel, new_state: u32, old_state: *mut u32) -> i32 {
    surface_set_purgeable(this, new_state, old_state)
}
