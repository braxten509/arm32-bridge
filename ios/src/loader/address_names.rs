//! Naming code addresses, in any loaded file or in Game Bridge itself.
//!
//! Used by crash reports, the missing-function trap, logs (`describe_address`) and
//! `dladdr` (`nearest_symbol`). Uses `super::{images, program_loader_image}`, `crate::apple_objects` (method
//! names) and the host's `dladdr`.
//!
//! Main parts, in order: the method-name cache, `describe_address`, `nearest_symbol`, and
//! naming of host addresses.

use std::sync::Mutex;

use super::images::{self, Loaded};
use super::program_loader_image;

/// "-[Class selector]" for the game's methods by address, made when first needed and again
/// after a file is added.
static METHOD_NAMES: Mutex<Option<Vec<(usize, String)>>> = Mutex::new(None);

pub(super) fn forget_method_names() {
    if let Ok(mut methods) = METHOD_NAMES.try_lock() {
        *methods = None;
    }
}

/// Names a code address: "SwordGame!function+0x10", or a plain number.
pub fn describe_address(address: usize) -> String {
    if program_loader_image::contains(address) {
        return format!("dyld+{:#x}", address - program_loader_image::header());
    }
    let Some(loaded) = images::image_containing(address) else {
        return describe_host_address(address);
    };
    let original = (address as u64).wrapping_sub(loaded.slide);
    let program = loaded.path.rsplit('/').next().unwrap_or("game");
    let mut best: Option<(u64, String)> = nearest_symbol(loaded, address).map(|(at, name)| (at, name.to_string()));
    // A crash may stop a thread that holds the list, so it is not waited for.
    if let Ok(mut cache) = METHOD_NAMES.try_lock() {
        let methods = cache.get_or_insert_with(crate::apple_objects::runtime::game_method_names);
        let index = methods.partition_point(|(implementation, _)| *implementation <= address);
        if index > 0 {
            let (implementation, name) = &methods[index - 1];
            let method_original = (*implementation as u64).wrapping_sub(loaded.slide);
            if *implementation >= loaded.start && best.as_ref().map(|(at, _)| method_original > *at).unwrap_or(true) {
                best = Some((method_original, name.clone()));
            }
        }
    }
    match best {
        Some((at, name)) => format!("{program}!{name}+{:#x} ({original:#x})", original - at),
        None => format!("{program}+{original:#x}"),
    }
}

/// The last symbol at or before `address` in the file: (its address as linked, its name).
pub(crate) fn nearest_symbol(loaded: &Loaded, address: usize) -> Option<(u64, &str)> {
    let original = (address as u64).wrapping_sub(loaded.slide);
    let symbols = &loaded.image.symbols;
    let index = symbols.partition_point(|symbol| symbol.address <= original);
    (index > 0).then(|| (symbols[index - 1].address, symbols[index - 1].name.as_str()))
}

/// Names an address in our own program or a system library ("file+offset"),
/// so `llvm-symbolizer --obj=<file> <offset>` can find the line.
fn describe_host_address(address: usize) -> String {
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    if address != 0 && unsafe { libc::dladdr(address as *const _, &mut info) } != 0 && !info.dli_fname.is_null() {
        let file = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }
            .to_string_lossy()
            .into_owned();
        let name = file.rsplit('/').next().unwrap_or(&file).to_string();
        return format!("{name}+{:#x}", address - info.dli_fbase as usize);
    }
    format!("{address:#x}")
}
