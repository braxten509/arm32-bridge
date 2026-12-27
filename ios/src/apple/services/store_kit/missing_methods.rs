//! Remaining StoreKit classes, methods, and symbols (`SKOverlayTransitionContext`, receipt exit).
//!
//! Used by `super::register`. Adds `SKOverlayTransitionContext`,
//! `SKStoreProductViewController.loadProductWithParameters:impression:completionBlock:`, and
//! `SKTerminateForInvalidReceipt`.
//!
//! Uses `crate::apple::graphics::geometry`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, overlay transition context, product loader, and receipt
//! termination helper.

use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::call_block;
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;

/// Registers missing StoreKit classes, methods, and C functions.
pub(super) fn register(registry: &mut Registry) {
    let transition = define_class("SKOverlayTransitionContext", "NSObject", INSTANCE_SIZE);
    methods(
        transition,
        &[
            ("startFrame", zero_rect as usize),
            ("endFrame", zero_rect as usize),
            ("addAnimationBlock:", add_animation_block as usize),
        ],
    );

    let product = runtime::class_named("SKStoreProductViewController");
    if product != 0 {
        methods(
            product,
            &[(
                "loadProductWithParameters:impression:completionBlock:",
                load_product_with_impression as usize,
            )],
        );
    }

    registry.function("SKTerminateForInvalidReceipt", terminate_for_invalid_receipt as usize);
}

extern "C" fn zero_rect(_this: Id, _: Sel) -> Rect {
    Rect::default()
}

extern "C" fn add_animation_block(_this: Id, _: Sel, block: usize) {
    if block != 0 {
        unsafe { call_block(block) };
    }
}

extern "C" fn load_product_with_impression(this: Id, _: Sel, parameters: Id, _impression: Id, completion: usize) {
    runtime::send(
        this,
        "loadProductWithParameters:completionBlock:",
        &[parameters, completion],
    );
}

extern "C" fn terminate_for_invalid_receipt() {
    std::process::exit(173);
}
