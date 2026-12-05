//! OpenMAX AL `XADataSource` / `XADataSink` 32-bit to 64-bit struct converters.
//!
//! Used by `super::openmaxal` when translating `CreateMediaPlayer` and `CreateMediaRecorder`
//! locator/format descriptors from ARM32 guest layouts to 64-bit host layouts. Uses
//! `super::openmaxal::unwrap` and `super::egl` (on Android) for `ANativeWindow` handles.
//!
//! Validates guest memory spans before reading and copies exact declared struct byte counts
//! (`PCM` 28 bytes, `RawImage` 20 bytes, `AndroidFD` 24 bytes) so page-boundary structs never
//! overread.
//!
//! Main parts, in order: locator/format constants, range validation helpers, and `convert_data`.

use crate::engine::memory::layout;
use crate::engine::runtime::mem;

const XA_DATALOCATOR_URI: u32 = 1;
const XA_DATALOCATOR_ADDRESS: u32 = 2;
const XA_DATALOCATOR_IODEVICE: u32 = 3;
const XA_DATALOCATOR_OUTPUTMIX: u32 = 4;
const XA_DATALOCATOR_NATIVEDISPLAY: u32 = 5;
const XA_DATALOCATOR_ANDROIDFD: u32 = 0x8000_07BC;
const XA_DATALOCATOR_ANDROIDBUFFERQUEUE: u32 = 0x8000_07BE;
const XA_DATAFORMAT_MIME: u32 = 1;
const XA_DATAFORMAT_PCM: u32 = 2;
const XA_DATAFORMAT_RAWIMAGE: u32 = 3;

pub(super) fn mapped_range(address: u32, bytes: u64) -> bool {
    address != 0 && layout().mapped(address, u64::from(address).saturating_add(bytes))
}

fn host_window_pointer(guest_handle: u32) -> u64 {
    #[cfg(target_os = "android")]
    {
        super::egl::object_for(guest_handle) as u64
    }
    #[cfg(not(target_os = "android"))]
    {
        u64::from(guest_handle)
    }
}

fn read_exact_words(address: u32, byte_count: usize) -> Vec<u64> {
    let words = byte_count.div_ceil(8);
    let mut output = vec![0u64; words];
    let memory = mem();
    let raw = memory.bytes(address, byte_count);
    unsafe {
        std::ptr::copy_nonoverlapping(raw.as_ptr(), output.as_mut_ptr().cast::<u8>(), byte_count);
    }
    output
}

/// Converts a guest `XADataSource` or `XADataSink` into host 64-bit buffers owned by `keep`.
pub(super) fn convert_data(
    guest: u32,
    keep: &mut Vec<Vec<u64>>,
    unwrap_interface: fn(u32) -> usize,
) -> Option<*mut u64> {
    if guest == 0 {
        return Some(std::ptr::null_mut());
    }
    if !mapped_range(guest, 8) {
        return None;
    }
    let memory = mem();
    let (locator, format) = (memory.read_u32(guest), memory.read_u32(guest + 4));
    let host_locator = convert_locator(locator, unwrap_interface)?;
    let host_format = convert_format(format)?;
    keep.push(host_locator);
    keep.push(host_format);
    let locator_pointer = if locator == 0 {
        0
    } else {
        keep[keep.len() - 2].as_ptr() as u64
    };
    let format_pointer = if format == 0 {
        0
    } else {
        keep[keep.len() - 1].as_ptr() as u64
    };
    keep.push(vec![locator_pointer, format_pointer]);
    Some(keep.last_mut().unwrap().as_mut_ptr())
}

fn convert_locator(locator: u32, unwrap_interface: fn(u32) -> usize) -> Option<Vec<u64>> {
    if locator == 0 {
        return Some(Vec::new());
    }
    if !mapped_range(locator, 4) {
        return None;
    }
    let memory = mem();
    let kind = memory.read_u32(locator);
    match kind {
        XA_DATALOCATOR_URI => mapped_range(locator, 8).then(|| {
            vec![
                u64::from(kind),
                memory.host_or_null(memory.read_u32(locator + 4)) as u64,
            ]
        }),
        XA_DATALOCATOR_ADDRESS => mapped_range(locator, 12).then(|| {
            vec![
                u64::from(kind),
                memory.host_or_null(memory.read_u32(locator + 4)) as u64,
                u64::from(memory.read_u32(locator + 8)),
            ]
        }),
        XA_DATALOCATOR_IODEVICE => mapped_range(locator, 16).then(|| {
            vec![
                u64::from(kind) | (u64::from(memory.read_u32(locator + 4)) << 32),
                u64::from(memory.read_u32(locator + 8)),
                unwrap_interface(memory.read_u32(locator + 12)) as u64,
            ]
        }),
        XA_DATALOCATOR_OUTPUTMIX => mapped_range(locator, 8)
            .then(|| vec![u64::from(kind), unwrap_interface(memory.read_u32(locator + 4)) as u64]),
        XA_DATALOCATOR_NATIVEDISPLAY => mapped_range(locator, 12).then(|| {
            vec![
                u64::from(kind),
                host_window_pointer(memory.read_u32(locator + 4)),
                host_window_pointer(memory.read_u32(locator + 8)),
            ]
        }),
        XA_DATALOCATOR_ANDROIDFD => mapped_range(locator, 24).then(|| read_exact_words(locator, 24)),
        XA_DATALOCATOR_ANDROIDBUFFERQUEUE => {
            mapped_range(locator, 8).then(|| vec![u64::from(kind) | (u64::from(memory.read_u32(locator + 4)) << 32)])
        }
        _ => None,
    }
}

fn convert_format(format: u32) -> Option<Vec<u64>> {
    if format == 0 {
        return Some(Vec::new());
    }
    if !mapped_range(format, 4) {
        return None;
    }
    let memory = mem();
    let kind = memory.read_u32(format);
    match kind {
        XA_DATAFORMAT_MIME => mapped_range(format, 12).then(|| {
            vec![
                u64::from(kind),
                memory.host_or_null(memory.read_u32(format + 4)) as u64,
                u64::from(memory.read_u32(format + 8)),
            ]
        }),
        XA_DATAFORMAT_PCM => mapped_range(format, 28).then(|| read_exact_words(format, 28)),
        XA_DATAFORMAT_RAWIMAGE => mapped_range(format, 20).then(|| read_exact_words(format, 20)),
        _ => None,
    }
}
