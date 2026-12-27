//! The screens around documents: `UIDocumentViewController`, the document browser and `UIManagedDocument`.
//!
//! Used by `controls::register`. Uses `controls`, `core_data`, `graphics`, `shared`, `loader` and
//! `apple_objects::runtime`.
//!
//! `viewer` shows one document and `launching` the screen it has before one. `browser` shows the app's
//! documents in `grid` and opens them as `zooming` does, with `actions` on a held document and `files` for
//! its file work. `managed` keeps a Core Data store as a document.
//!
//! Main parts, in order: the parts, `register`, blocks of our own, and file addresses.

mod actions;
mod browser;
mod files;
mod grid;
mod launching;
mod managed;
mod viewer;
mod zooming;

use crate::apple::core_data::string;
use crate::apple::screens::controls::helpers::text_of;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{leak, lookup};

const BLOCK_IS_GLOBAL: i32 = 1 << 28;

/// Registers the document screens; after `documents` (`UIDocument`) and `configurations` (backgrounds).
pub(super) fn register() {
    browser::register();
    zooming::register();
    files::register();
    managed::register();
    viewer::register();
}

/// A block of ours that knows which object it was made for.
#[repr(C)]
struct OwnedBlock {
    header: BlockHeader,
    owner: Id,
}

/// The object a block of `block_for` was made for.
///
/// # Safety
/// `block` must be one that `block_for` answered.
unsafe fn owner_of(block: usize) -> Id {
    // SAFETY: the caller hands us a block of ours, which starts with its header and then its owner.
    unsafe { (*(block as *const OwnedBlock)).owner }
}

/// A block that runs `invoke` with `owner` at hand; one is made for each owner and kind, and kept.
fn block_for(owner: Id, key: &'static str, invoke: usize) -> usize {
    if let Some(known) = property_get(owner, key).filter(|&block| block != 0) {
        return known as usize;
    }
    let isa = lookup("_NSConcreteGlobalBlock").map_or(0, |(address, _)| address);
    let descriptor = leak([0usize, std::mem::size_of::<OwnedBlock>(), 0, 0]) as *const [usize; 4];
    let header = BlockHeader {
        isa,
        flags: BLOCK_IS_GLOBAL,
        reserved: 0,
        invoke,
        descriptor,
    };
    let block = leak(OwnedBlock { header, owner }) as usize;
    property_set(owner, key, block as u64);
    block
}

/// The path of a file URL, or nothing for none.
fn path_of(url: Id) -> String {
    match url {
        0 => String::new(),
        url => text_of(runtime::send(url, "path", &[])),
    }
}

/// An autoreleased file URL for a path.
fn url_of(path: &str) -> Id {
    let class = runtime::class_named("NSURL");
    runtime::send(class, "fileURLWithPath:", &[string::hand_out(path)])
}
