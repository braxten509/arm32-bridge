//! What Apple's loader leaves in memory for crash reporters: `dyld_all_image_infos`.
//!
//! Crash reporters (Sentry, KSCrash) ask for it with `task_info(TASK_DYLD_INFO)`, then walk the
//! list of files in it, and the loader's own file header too.
//!
//! Used by `super::kernel`. Uses `crate::loader::images`.
//!
//! Main parts, in order: Apple's two structures, the stand-in for the loader's header, and
//! `address_and_size`, which brings the list up to date.

use std::sync::{Mutex, OnceLock};

use crate::loader::images;

/// The structure's version on iOS 13 and later.
const VERSION: u32 = 17;
const PATH: &std::ffi::CStr = c"/usr/lib/dyld";
/// `LC_SEGMENT_64` and `LC_UUID`, with their lengths.
const SEGMENT_COMMAND: [u32; 2] = [0x19, 72];
const NUMBER_COMMAND: [u32; 2] = [0x1B, 24];
/// Magic number, arm64, "a loader", two commands and their length.
const HEADER: [u32; 8] = [
    0xFEED_FACF,
    0x0100_000C,
    0,
    7,
    2,
    SEGMENT_COMMAND[1] + NUMBER_COMMAND[1],
    0,
    0,
];

/// `dyld_image_info`.
#[repr(C)]
struct ImageFacts {
    header: usize,
    path: usize,
    /// When the file was last changed, which newer systems leave at 0.
    changed: usize,
}

/// `dyld_all_image_infos`. The parts kept at 0 have no meaning here.
#[repr(C)]
struct Facts {
    version: u32,
    count: u32,
    images: usize,
    notify: usize,
    is_detached: bool,
    system_started: bool,
    loader_header: usize,
    unused_first: [usize; 8],
    own_address: usize,
    first_count: usize,
    unused_second: [usize; 9],
    path: usize,
    unused_last: [usize; 32],
}

const _: () = assert!(std::mem::offset_of!(Facts, own_address) == 104);
const _: () = assert!(std::mem::offset_of!(Facts, path) == 192);

/// Called by a debugger's breakpoint only.
extern "C" fn notify_debugger(_mode: u32, _count: u32, _images: usize) {}

/// A file header with an empty code part and an empty number, for those who read the loader's.
fn loader_header() -> usize {
    static BYTES: OnceLock<Vec<u32>> = OnceLock::new();
    let bytes = BYTES.get_or_init(|| {
        let mut words = HEADER.to_vec();
        words.extend(SEGMENT_COMMAND);
        words.extend([u32::from_le_bytes(*b"__TE"), u32::from_le_bytes(*b"XT\0\0")]);
        words.resize(HEADER.len() + SEGMENT_COMMAND[1] as usize / size_of::<u32>(), 0);
        words.extend(NUMBER_COMMAND);
        words.resize(words.len() + 4, 0);
        words
    });
    bytes.as_ptr() as usize
}

/// Where the structure is and how long it is, its list holding every file loaded by now.
pub(super) fn address_and_size() -> (usize, usize) {
    static PLACE: OnceLock<usize> = OnceLock::new();
    static CHANGING: Mutex<()> = Mutex::new(());
    let _held = CHANGING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let count = images::image_count();
    let place = *PLACE.get_or_init(|| {
        let facts = Box::leak(Box::new(Facts {
            version: VERSION,
            count: 0,
            images: 0,
            notify: notify_debugger as *const () as usize,
            is_detached: false,
            system_started: true,
            loader_header: loader_header(),
            unused_first: [0; 8],
            own_address: 0,
            first_count: count,
            unused_second: [0; 9],
            path: PATH.as_ptr() as usize,
            unused_last: [0; 32],
        }));
        facts.own_address = facts as *const Facts as usize;
        facts.own_address
    });
    let facts = place as *mut Facts;
    // SAFETY: the structure is never freed, and only changed here, under the lock.
    unsafe {
        if (*facts).count as usize != count {
            let files = (0..count).filter_map(images::image_at);
            let list: Vec<ImageFacts> = files
                .map(|file| ImageFacts {
                    header: file.start,
                    path: file.path_address,
                    changed: 0,
                })
                .collect();
            // Readers take no lock: the old list stays, and is shorter than the new one.
            (*facts).images = list.leak().as_ptr() as usize;
            std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
            (*facts).count = count as u32;
        }
    }
    (place, size_of::<Facts>())
}
