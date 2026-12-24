//! `+appearance`: the stand-in through which an app styles every view of a class at once.
//!
//! It accepts whatever the class itself does, and any `set...` method our class lacks, and changes
//! nothing: views keep their own look.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{object, properties}` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the class methods that hand the stand-in out, and its
//! answers, which take the shape of each method from the class it stands for.

use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const PROXY: &str = "_GBAppearance";
const STANDS_FOR: &str = "appearanceClass";

/// Gives every view class (and bar items) their `+appearance` methods.
pub(super) fn register() {
    let proxy = define_class(PROXY, "NSObject", 8);
    methods(
        proxy,
        &[
            ("methodSignatureForSelector:", signature as usize),
            ("respondsToSelector:", responds as usize),
            ("forwardInvocation:", stubs::ignore_object as usize),
        ],
    );
    for name in ["UIView", "UIBarItem"] {
        let class = runtime::class_named(name);
        if class != 0 {
            class_methods(
                class,
                &[
                    ("appearance", appearance as usize),
                    ("appearanceForTraitCollection:", appearance_within as usize),
                    (
                        "appearanceWhenContainedInInstancesOfClasses:",
                        appearance_within as usize,
                    ),
                    ("appearanceWhenContainedIn:", appearance_within as usize),
                ],
            );
        }
    }
}

extern "C" fn appearance(class: Class, _: Sel) -> Id {
    let made = runtime::alloc_instance(runtime::class_named(PROXY));
    property_set(made, STANDS_FOR, class as u64);
    made
}

extern "C" fn appearance_within(class: Class, selector: Sel, _where: Id) -> Id {
    appearance(class, selector)
}

fn stands_for(proxy: Id) -> Class {
    property_get(proxy, STANDS_FOR).unwrap_or(0) as Class
}

extern "C" fn signature(this: Id, _: Sel, selector: Sel) -> Id {
    let name = runtime::lock().sel_name(selector);
    if !name.starts_with("set") || !name.ends_with(':') {
        return runtime::send(stands_for(this), "instanceMethodSignatureForSelector:", &[selector]);
    }
    // The call is dropped, so only the number of values matters, not their types.
    let arguments = name.matches(':').count();
    let types = std::ffi::CString::new(format!("v@:{}", "@".repeat(arguments))).unwrap_or_default();
    runtime::send(
        runtime::class_named("NSMethodSignature"),
        "signatureWithObjCTypes:",
        &[types.as_ptr() as usize],
    )
}

extern "C" fn responds(this: Id, _: Sel, selector: Sel) -> bool {
    runtime::send(stands_for(this), "instancesRespondToSelector:", &[selector]) & 0xFF != 0
}
