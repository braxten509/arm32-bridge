//! Blocks that change a configuration's color just before it is drawn, a program's own and the ready-made ones.
//!
//! Used by `super::{register, background, content}`. Uses `graphics::drawing`, `apple_objects::runtime` and
//! `apple_system::mach`.
//!
//! Main parts, in order: the ready-made blocks, `register`, `changed`, and what the blocks do.

use std::sync::OnceLock;

use crate::apple::graphics::drawing;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::{leak, Registry};

/// A block that is never freed.
const GLOBAL_BLOCK_FLAG: i32 = 1 << 28;

fn global_block(invoke: usize) -> usize {
    leak(BlockHeader {
        isa: crate::apple_system::mach::global_block_class(),
        flags: GLOBAL_BLOCK_FLAG,
        reserved: 0,
        invoke,
        descriptor: std::ptr::null(),
    }) as usize
}

/// Scales a color's alpha to 30%, as highlighted sidebar and prominent header items do.
pub(super) fn alpha_thirty_block() -> usize {
    static BLOCK: OnceLock<usize> = OnceLock::new();
    *BLOCK.get_or_init(|| global_block(alpha_thirty as usize))
}

/// Scales a color's alpha to 80%, as reordering sidebar backgrounds do.
pub(super) fn alpha_eighty_block() -> usize {
    static BLOCK: OnceLock<usize> = OnceLock::new();
    *BLOCK.get_or_init(|| global_block(alpha_eighty as usize))
}

/// Sets a tint color's alpha to 12%, as focused list backgrounds do.
pub(super) fn focused_tint_block() -> usize {
    static BLOCK: OnceLock<usize> = OnceLock::new();
    *BLOCK.get_or_init(|| global_block(focused_tint as usize))
}

/// Leaves a disabled sidebar background clear while marking it transformed.
pub(super) fn disabled_background_block() -> usize {
    static BLOCK: OnceLock<usize> = OnceLock::new();
    *BLOCK.get_or_init(|| global_block(same as usize))
}

pub(super) fn register(registry: &mut Registry) {
    let blocks = [
        ("UIConfigurationColorTransformerGrayscale", gray as usize),
        ("UIConfigurationColorTransformerPreferredTint", same as usize),
        ("UIConfigurationColorTransformerMonochromeTint", gray as usize),
    ];
    for (name, invoke) in blocks {
        registry.data(name, leak(global_block(invoke)));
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

fn scale_alpha(color: Id, factor: f64) -> Id {
    let Some([red, green, blue, alpha]) = drawing::color_rgba(color) else {
        return color;
    };
    counted::autorelease(drawing::make_color([red, green, blue, alpha * factor]))
}

extern "C" fn alpha_thirty(_block: usize, color: Id) -> Id {
    scale_alpha(color, 0.3)
}

extern "C" fn alpha_eighty(_block: usize, color: Id) -> Id {
    scale_alpha(color, 0.8)
}

extern "C" fn focused_tint(_block: usize, color: Id) -> Id {
    let Some([red, green, blue, _]) = drawing::color_rgba(color) else {
        return color;
    };
    counted::autorelease(drawing::make_color([red, green, blue, 0.12]))
}

extern "C" fn gray(_block: usize, color: Id) -> Id {
    let Some([red, green, blue, alpha]) = drawing::color_rgba(color) else {
        return color;
    };
    let light = 0.299 * red + 0.587 * green + 0.114 * blue;
    counted::autorelease(drawing::make_color([light, light, light, alpha]))
}
