//! Nib image placeholders (`UIImageNibPlaceholder`) and proxy placeholders (`UIProxyObject`).
//!
//! Used by `super::register` to define both placeholder classes and by `super::loader`
//! (`with_keyed_proxies`) during keyed-plist nib instantiation.
//!
//! Uses `super::decoder`, `super::log_once`, `crate::apple::core_data::string`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::{counted, object}`,
//! `crate::apple_objects::runtime`, and `crate::loader::try_app_folder`.
//!
//! Main parts, in order: layout constants, keyed-proxy stack state, `with_keyed_proxies`,
//! `register`, image placeholder resolution, and proxy placeholder decoding.

use std::cell::RefCell;
use std::path::Path;

use super::decoder::with_state;
use super::log_once;
use crate::apple::core_data::string;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::try_app_folder;

const IMAGE_PLACEHOLDER_INSTANCE_SIZE: usize = 16;
const PROXY_OBJECT_INSTANCE_SIZE: usize = 16;
const MIN_BLANK_IMAGE_SIDE: f64 = 1.0;

thread_local! {
    static KEYED_PROXIES: RefCell<Vec<KeyedProxyContext>> = const { RefCell::new(Vec::new()) };
}

struct KeyedProxyContext {
    owner: Id,
    externals: Id,
    resolved: Vec<Id>,
}

/// Runs a keyed-plist nib decode with `UIProxyObject` lookup enabled and returns resolved placeholders.
pub(super) fn with_keyed_proxies<Output>(owner: Id, externals: Id, body: impl FnOnce() -> Output) -> (Output, Vec<Id>) {
    KEYED_PROXIES.with(|stack| {
        stack.borrow_mut().push(KeyedProxyContext {
            owner,
            externals,
            resolved: Vec::new(),
        });
    });
    struct PopGuard;
    impl Drop for PopGuard {
        fn drop(&mut self) {
            KEYED_PROXIES.with(|stack| {
                stack.borrow_mut().pop();
            });
        }
    }
    let guard = PopGuard;
    let output = body();
    let resolved = KEYED_PROXIES.with(|stack| {
        stack
            .borrow_mut()
            .last_mut()
            .map(|entry| std::mem::take(&mut entry.resolved))
            .unwrap_or_default()
    });
    drop(guard);
    (output, resolved)
}

/// Registers `UIImageNibPlaceholder` and `UIProxyObject`.
pub(super) fn register() {
    let image_placeholder = define_class("UIImageNibPlaceholder", "UIImage", IMAGE_PLACEHOLDER_INSTANCE_SIZE);
    methods(
        image_placeholder,
        &[("initWithCoder:", image_placeholder_init_with_coder as usize)],
    );
    let proxy = define_class("UIProxyObject", "NSObject", PROXY_OBJECT_INSTANCE_SIZE);
    methods(proxy, &[("initWithCoder:", proxy_init_with_coder as usize)]);
}

/// Decodes a `UIImageNibPlaceholder` into a real `UIImage` or a sized blank image fallback.
extern "C" fn image_placeholder_init_with_coder(_this: Id, _: Sel, coder: Id) -> Id {
    let read = |key| runtime::send(coder, "decodeObjectForKey:", &[string::hand_out(key)]);
    let symbol = read("UISystemSymbolResourceName");
    let configuration = read("UISymbolImageConfiguration");
    let images = runtime::class_named("UIImage");
    if symbol != 0 && runtime::responds(images, "systemImageNamed:withConfiguration:") {
        let image = runtime::send(images, "systemImageNamed:withConfiguration:", &[symbol, configuration]);
        if image != 0 {
            return image;
        }
    }
    let resource = read("UIResourceName");
    let name = if resource == 0 {
        read("UIResourceCatalogName")
    } else {
        resource
    };
    if name == 0 {
        return 0;
    }
    match named_picture(coder, name) {
        0 => {
            let selector = runtime::sel("decodeFloatForKey:");
            let side = |key: &str| match runtime::imp_for(coder, selector) {
                Some(implementation) => unsafe {
                    std::mem::transmute::<usize, extern "C" fn(Id, Sel, Id) -> f32>(implementation)(
                        coder,
                        selector,
                        string::make(key),
                    ) as f64
                },
                None => 0.0,
            };
            blank_picture(Size {
                width: side("UIImageWidth"),
                height: side("UIImageHeight"),
            })
        }
        picture => picture,
    }
}

/// Creates a transparent `UIImage` of `size` points, or returns nil for an empty size.
fn blank_picture(size: Size) -> Id {
    if size.width < MIN_BLANK_IMAGE_SIDE || size.height < MIN_BLANK_IMAGE_SIDE {
        return 0;
    }
    let bitmap = drawing::draw_picture(size, 1.0, Point::default(), || {});
    if bitmap == 0 {
        return 0;
    }
    let image = runtime::send(
        runtime::send(runtime::class_named("UIImage"), "alloc", &[]),
        "initWithCGImage:",
        &[bitmap],
    );
    counted::release(bitmap);
    image
}

/// Loads the image named by a nib from the app bundle or the nib's own bundle, or returns nil.
fn named_picture(coder: Id, name: Id) -> Id {
    let bundle = with_state(coder, |state| state.bundle).unwrap_or(0);
    let folder = if bundle == 0 {
        String::new()
    } else {
        string::get(runtime::send(bundle, "bundlePath", &[]))
    };
    let image_class = runtime::class_named("UIImage");
    if bundle == 0 || try_app_folder().is_some_and(|app| app.trim_end_matches('/') == folder.trim_end_matches('/')) {
        return runtime::send(image_class, "imageNamed:", &[name]);
    }
    let name = string::get(name);
    let (stem, kind) = match name.rsplit_once('.') {
        Some((stem, kind)) if !stem.is_empty() => (stem.to_string(), kind.to_string()),
        _ => (name.clone(), "png".to_string()),
    };
    for place in ["", "en.lproj/"] {
        for file in [format!("{stem}@2x.{kind}"), format!("{stem}.{kind}")] {
            let path = format!("{folder}/{place}{file}");
            if Path::new(&path).is_file() {
                let image = runtime::send(image_class, "alloc", &[]);
                return runtime::send(image, "initWithContentsOfFile:", &[string::make(&path)]);
            }
        }
    }
    log_once(format!("UINib: picture {name} is not in {folder}"));
    0
}

extern "C" fn proxy_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let key = runtime::send(
        coder,
        "decodeObjectForKey:",
        &[string::make("UIProxiedObjectIdentifier")],
    );
    let identifier = string::get(key);
    let context = KEYED_PROXIES.with(|stack| stack.borrow().last().map(|entry| (entry.owner, entry.externals)));
    let resolved = match (context, identifier.as_str()) {
        (Some((owner, _)), "IBFilesOwner") => owner,
        (_, "IBFirstResponder") => 0,
        (Some((_, externals)), name) if !name.is_empty() => {
            let found = if externals == 0 {
                0
            } else {
                runtime::send(externals, "objectForKey:", &[string::make(name)])
            };
            if found == 0 {
                log_once(format!(
                    "UINib: no object given for the placeholder {name} (UINibExternalObjects)"
                ));
            }
            found
        }
        _ => 0,
    };
    KEYED_PROXIES.with(|stack| {
        if let Some(entry) = stack.borrow_mut().last_mut() {
            if resolved != 0 && !entry.resolved.contains(&resolved) {
                entry.resolved.push(resolved);
            }
        }
    });
    counted::release(this);
    resolved
}
