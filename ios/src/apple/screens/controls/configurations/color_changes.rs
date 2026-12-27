//! Blocks that change a configuration's color just before it is drawn, a program's own and the ready-made ones.
//!
//! Used by `super::{register, background, content}`. Uses `graphics::drawing`, `apple_objects::runtime` and
//! `apple_system::mach`.
//!
//! Main parts, in order: the ready-made blocks, `register`, `changed`, and what the blocks do.

use crate::apple::graphics::drawing;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{leak, Registry};

/// A block that is never freed.
const GLOBAL_BLOCK_FLAG: i32 = 1 << 28;

pub(super) fn register(registry: &mut Registry) {
    let blocks = [
        ("UIConfigurationColorTransformerGrayscale", gray as usize),
        ("UIConfigurationColorTransformerPreferredTint", same as usize),
        ("UIConfigurationColorTransformerMonochromeTint", gray as usize),
    ];
    for (name, invoke) in blocks {
        let block = leak(BlockHeader {
            isa: 0,
            flags: GLOBAL_BLOCK_FLAG,
            reserved: 0,
            invoke,
            descriptor: std::ptr::null(),
        });
        registry.data(name, leak(block as usize));
    }
}

/// The color a block makes of another; without a block the color itself.
pub(in crate::apple::screens::controls) fn changed(block: usize, color: Id) -> Id {
    if block == 0 || color == 0 {
        return color;
    }
    // SAFETY: a `UIColor *(^)(UIColor *)`.
    let invoke: extern "C" fn(usize, Id) -> Id =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    invoke(block, color)
}

extern "C" fn same(_block: usize, color: Id) -> Id {
    color
}

extern "C" fn gray(_block: usize, color: Id) -> Id {
    let Some([red, green, blue, alpha]) = drawing::color_rgba(color) else {
        return color;
    };
    let light = 0.299 * red + 0.587 * green + 0.114 * blue;
    counted::autorelease(drawing::make_color([light, light, light, alpha]))
}
