//! `objc_enumerateClasses`: every class of a file that passes the given tests, one block call each.
//!
//! Used by `reflect::register`. Uses `super::{classes, image_names}`, the runtime's class tables,
//! `loader::images` and `apple_system::mach` (dlopen handles and blocks).
//!
//! As on Apple, no file means the caller's own, and `OBJC_DYNAMIC_CLASSES` the classes made while
//! running.
//!
//! Main parts, in order: the entry point, `register`, the classes of a place, and the tests.

use crate::apple_system::mach::{image_of_handle, BlockHeader};
use crate::loader::images;
use crate::loader::symbols::Registry;

use super::super::runtime::{self, cstr, lock, Class};

/// `OBJC_DYNAMIC_CLASSES`.
const DYNAMIC_CLASSES: usize = usize::MAX;

extern "C" {
    fn gamebridge_enumerate_classes();
}

// The caller's address tells which file is meant when none is named.
std::arch::global_asm!(
    ".globl gamebridge_enumerate_classes",
    ".p2align 2",
    "gamebridge_enumerate_classes:",
    "mov x5, x30",
    "b gamebridge_enumerate_classes_from",
);

pub(super) fn register(registry: &mut Registry) {
    registry.function("objc_enumerateClasses", gamebridge_enumerate_classes as usize);
}

#[no_mangle]
extern "C-unwind" fn gamebridge_enumerate_classes_from(
    image: usize,
    prefix: *const libc::c_char,
    protocol: usize,
    superclass: Class,
    block: *const BlockHeader,
    caller: usize,
) {
    if block.is_null() {
        return;
    }
    let Some(classes) = classes_of(image, caller) else {
        crate::log!("objc_enumerateClasses: unable to find the image");
        return;
    };
    let prefix = (!prefix.is_null()).then(|| unsafe { cstr(prefix as usize) });
    let passes = |class: Class| {
        prefix
            .as_ref()
            .is_none_or(|prefix| lock().class_name(class).starts_with(prefix.as_str()))
            && (protocol == 0 || runtime::conforms(class, protocol))
            && (superclass == 0 || lies_below(class, superclass))
    };
    // SAFETY: a `void (^)(Class, BOOL *stop)` of the caller.
    let invoke: extern "C-unwind" fn(*const BlockHeader, Class, *mut u8) =
        unsafe { std::mem::transmute((*block).invoke) };
    let mut stop = 0u8;
    for class in classes.into_iter().filter(|&class| passes(class)) {
        invoke(block, class, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

/// The classes of the place `image` names: a header, a dlopen handle, none (the caller's file) or the
/// classes made while running.
fn classes_of(image: usize, caller: usize) -> Option<Vec<Class>> {
    if image == DYNAMIC_CLASSES {
        let made = super::classes::registered_classes().into_iter();
        return Some(
            made.filter(|&class| super::classes::is_made_at_runtime(class))
                .collect(),
        );
    }
    let address = if image == 0 { caller } else { image };
    let file = images::all_images()
        .into_iter()
        .find(|file| file.start == image)
        .or_else(|| image_of_handle(image).and_then(Result::ok))
        .or_else(|| images::image_containing(address).filter(|_| image == 0));
    if let Some(file) = file {
        let classes = runtime::image_classes().into_iter();
        return Some(
            classes
                .filter(|&class| class >= file.start && class < file.end)
                .collect(),
        );
    }
    let library = image_of_handle(image)?.err()?;
    Some(super::image_names::classes_of_library(&library))
}

/// Whether `superclass` is a parent of `class`, near or far.
fn lies_below(class: Class, superclass: Class) -> bool {
    let runtime = lock();
    let parent = runtime.classes.get(&class).map_or(0, |record| record.superclass);
    parent != 0 && runtime.is_subclass(parent, superclass)
}
