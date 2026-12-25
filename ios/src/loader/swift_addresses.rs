//! Lets Swift's library work with memory higher up than an iPhone's.
//!
//! Used by `super::load` for each new file. Uses `super::images` and `super::macho`.
//!
//! An iPhone's memory ends below 64 GB, and Swift's library was built knowing it: of the word
//! that names an object's class it keeps only the bits an iPhone's address has. Here memory
//! lies higher, so the class would be lost. Every place that holds this limit gets a wider one.
//!
//! Main parts, in order: the two limits, `widen`, and what one instruction becomes.

use super::images::Loaded;
use super::macho::Image;

/// The library's own constant for it, also read by the game's code.
const LIMIT_NAME: &str = "_swift_isaMask";
/// What the file names of Swift's own libraries begin with.
const LIBRARY_PREFIX: &str = "libswift";
/// The bits kept of an iPhone's address, and those kept instead.
const IPHONE_LIMIT: u64 = 0xF_FFFF_FFF8;
const WIDE_LIMIT: u64 = !7;
/// In an ARM64 instruction with a constant pattern of bits: everything but the operation and
/// the registers, for 64-bit AND, OR and the like.
const PATTERN_MASK: u32 = 0x1FFF_FC00;
const PATTERN_IPHONE: u32 = 0x127D_8000;
const PATTERN_WIDE: u32 = 0x127D_F000;
const SIXTY_FOUR_BIT: u32 = 0x8000_0000;
/// The section flag of code.
const PURE_INSTRUCTIONS: u32 = 0x8000_0000;

/// Widens the limit in `file` if it is one of Swift's libraries or holds one; gives how many
/// places changed. The file's memory must still be writable.
pub(super) fn widen(file: &Loaded) -> usize {
    let limit = file.image.exports.get(LIMIT_NAME).map(|export| export.offset);
    if limit.is_none() && !is_swift_library(&file.image) {
        return 0;
    }
    let mut count = 0;
    if let Some(offset) = limit {
        let place = file.start.wrapping_add(offset as usize);
        if place >= file.start && place.saturating_add(size_of::<u64>()) <= file.end {
            let place = place as *mut u64;
            unsafe {
                if place.read_unaligned() == IPHONE_LIMIT {
                    place.write_unaligned(WIDE_LIMIT);
                    count += 1;
                }
            }
        }
    }
    let sections = file.image.segments.iter().flat_map(|segment| &segment.sections);
    for section in sections.filter(|section| section.flags & PURE_INSTRUCTIONS != 0) {
        let from = section.address.wrapping_add(file.slide) as usize;
        let size = section.size as usize / size_of::<u32>() * size_of::<u32>();
        if !from.is_multiple_of(align_of::<u32>()) || from < file.start || from.saturating_add(size) > file.end {
            continue;
        }
        let words = unsafe { std::slice::from_raw_parts_mut(from as *mut u32, size / size_of::<u32>()) };
        for word in words {
            if let Some(wide) = wider(*word) {
                *word = wide;
                count += 1;
            }
        }
    }
    count
}

fn is_swift_library(image: &Image) -> bool {
    let name = image.install_name.as_deref().unwrap_or_default();
    name.rsplit('/').next().unwrap_or_default().starts_with(LIBRARY_PREFIX)
}

/// The same instruction with the wider limit, if it holds an iPhone's.
fn wider(instruction: u32) -> Option<u32> {
    (instruction & SIXTY_FOUR_BIT != 0 && instruction & PATTERN_MASK == PATTERN_IPHONE)
        .then_some(instruction & !PATTERN_MASK | PATTERN_WIDE)
}
