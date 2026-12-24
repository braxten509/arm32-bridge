//! Refusing damaged Mach-O files before anything of theirs is mapped or followed.
//!
//! Used by `super::macho` (after the load commands, and after the fix-up lists) and the
//! fix-up readers. Uses `super::macho`. Pure Rust, so it runs on PC and phone.
//!
//! Later steps copy segments into one block of memory and then follow sections and fix-up
//! addresses inside it without checking again, so everything they follow is checked here.
//!
//! Main parts, in order: `segments` (segments, sections and entry), `fixups` (every place
//! a rebase or bind writes), and `repeat` (how often a fix-up step may repeat).

use super::macho::{Bind, Error, Image, Segment};

/// The most memory one file may ask for; no iPhone program comes near it.
const LARGEST_IMAGE: u64 = 1 << 32;
const POINTER_BYTES: u64 = 8;

/// Checks that every segment lies inside the file and every section inside its segment.
pub(super) fn segments(image: &Image, file_length: usize) -> Result<(), Error> {
    let mut lowest = u64::MAX;
    let mut highest = 0u64;
    for segment in mapped(&image.segments) {
        let end = segment
            .vm_address
            .checked_add(segment.vm_size)
            .ok_or_else(|| damaged(format!("segment {} wraps around memory", segment.name)))?;
        let copied = segment.file_size.min(segment.vm_size);
        if segment
            .file_offset
            .checked_add(copied)
            .is_none_or(|past| past > file_length as u64)
        {
            return Err(damaged(format!("segment {} lies outside the file", segment.name)));
        }
        for section in segment.sections.iter().filter(|section| section.size != 0) {
            let inside = section.address >= segment.vm_address
                && section
                    .address
                    .checked_add(section.size)
                    .is_some_and(|past| past <= end);
            if !inside {
                return Err(damaged(format!("section {} lies outside its segment", section.name)));
            }
        }
        lowest = lowest.min(segment.vm_address);
        highest = highest.max(end);
    }
    if lowest > highest {
        return Ok(());
    }
    if highest - lowest > LARGEST_IMAGE {
        return Err(damaged("its segments are larger than any program".into()));
    }
    if image.entry_offset.is_some_and(|entry| entry >= highest - lowest) {
        return Err(damaged("its entry point lies outside it".into()));
    }
    Ok(())
}

/// Checks that every place a fix-up writes is a whole pointer inside a segment.
pub(super) fn fixups(segments: &[Segment], rebases: &[u64], binds: &[Bind]) -> Result<(), Error> {
    let places = rebases.iter().copied().chain(binds.iter().map(|bind| bind.address));
    for address in places {
        let inside = mapped(segments).any(|segment| {
            address >= segment.vm_address
                && address
                    .checked_add(POINTER_BYTES)
                    .is_some_and(|past| past <= segment.vm_address + segment.vm_size)
        });
        if !inside {
            return Err(damaged(format!("a fix-up at {address:#x} lies outside every segment")));
        }
    }
    Ok(())
}

/// Checks that a step repeated `count` times from `address` can fit its segment, and that
/// the list stays within `room` entries.
pub(super) fn repeat(segments: &[Segment], address: u64, count: u64, room: usize) -> Result<(), Error> {
    if count == 0 {
        return Ok(());
    }
    let segment = mapped(segments)
        .find(|segment| address >= segment.vm_address && address - segment.vm_address < segment.vm_size);
    let fits = segment.is_some_and(|segment| count <= segment.vm_size / POINTER_BYTES);
    if !fits || count > room as u64 {
        return Err(damaged(format!("a fix-up list repeats {count} times")));
    }
    Ok(())
}

pub(super) fn damaged(what: String) -> Error {
    Error(format!("damaged file: {what}"))
}

/// The segments that get memory.
fn mapped(segments: &[Segment]) -> impl Iterator<Item = &Segment> {
    segments.iter().filter(|segment| segment.name != "__PAGEZERO")
}
