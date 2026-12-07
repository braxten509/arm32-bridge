//! Nib runtime connections, user-defined attributes, accessibility settings, and image placeholders.
//!
//! Used by `super::register` to define `UIRuntimeConnection` (and its outlet/event subclasses),
//! `UINibKeyValuePair`, `UIRuntimeAccessibilityConfiguration`, and `UIImageNibPlaceholder`, which
//! `super::loader` instantiates and applies during nib loading.
//!
//! Uses `super::decoder`, `crate::apple::core_data::{collections, exception, string}`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::{counted, object}`,
//! `crate::apple_objects::{reflect, runtime}`, and `crate::loader::try_app_folder`.
//!
//! Main parts, in order: instance-layout constants, `register`, outlet and action connections,
//! key-value pairs, accessibility configurations, and image placeholder resolution.

use std::cell::RefCell;
use std::ffi::CString;
use std::path::Path;

use super::decoder::with_state;
use super::log_once;
use crate::apple::core_data::{collections, exception, string};
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::reflect;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::try_app_folder;

const FIELDS_OFFSET: usize = 8;
const CONNECTION_INSTANCE_SIZE: usize = 40;
const PAIR_INSTANCE_SIZE: usize = 32;
const ACCESS_INSTANCE_SIZE: usize = 48;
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

/// Registers nib connection, attribute, accessibility, and image placeholder classes.
pub(super) fn register() {
    let connection = define_class("UIRuntimeConnection", "NSObject", CONNECTION_INSTANCE_SIZE);
    methods(
        connection,
        &[
            ("initWithCoder:", connection_init_with_coder as usize),
            ("label", connection_label as usize),
            ("source", connection_source as usize),
            ("destination", connection_destination as usize),
        ],
    );
    let outlet = define_class(
        "UIRuntimeOutletConnection",
        "UIRuntimeConnection",
        CONNECTION_INSTANCE_SIZE,
    );
    methods(outlet, &[("connect", outlet_connect as usize)]);
    let outlet_collection = define_class(
        "UIRuntimeOutletCollectionConnection",
        "UIRuntimeConnection",
        CONNECTION_INSTANCE_SIZE,
    );
    methods(outlet_collection, &[("connect", outlet_collection_connect as usize)]);
    let event = define_class(
        "UIRuntimeEventConnection",
        "UIRuntimeConnection",
        CONNECTION_INSTANCE_SIZE,
    );
    methods(
        event,
        &[
            ("connect", event_connect as usize),
            ("eventMask", connection_event_mask as usize),
        ],
    );
    let pair = define_class("UINibKeyValuePair", "NSObject", PAIR_INSTANCE_SIZE);
    methods(
        pair,
        &[
            ("initWithCoder:", pair_init_with_coder as usize),
            ("apply", pair_apply as usize),
        ],
    );
    let access = define_class("UIRuntimeAccessibilityConfiguration", "NSObject", ACCESS_INSTANCE_SIZE);
    methods(
        access,
        &[
            ("initWithCoder:", access_init_with_coder as usize),
            ("applyConfiguration", access_apply as usize),
        ],
    );
    let image_placeholder = define_class("UIImageNibPlaceholder", "UIImage", IMAGE_PLACEHOLDER_INSTANCE_SIZE);
    methods(
        image_placeholder,
        &[("initWithCoder:", image_placeholder_init_with_coder as usize)],
    );
    let proxy = define_class("UIProxyObject", "NSObject", PROXY_OBJECT_INSTANCE_SIZE);
    methods(proxy, &[("initWithCoder:", proxy_init_with_coder as usize)]);
}

// ----- connections: UIRuntimeConnection { isa, label, source, destination, event mask } -----

fn connection_fields(this: Id) -> &'static mut [usize; 4] {
    unsafe { &mut *((this + FIELDS_OFFSET) as *mut [usize; 4]) }
}

extern "C" fn connection_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let label = runtime::send(coder, "decodeObjectForKey:", &[string::make("UILabel")]);
    let source = runtime::send(coder, "decodeObjectForKey:", &[string::make("UISource")]);
    let destination = runtime::send(coder, "decodeObjectForKey:", &[string::make("UIDestination")]);
    let mask = runtime::send(coder, "decodeIntegerForKey:", &[string::make("UIEventMask")]);
    *connection_fields(this) = [label, source, destination, mask];
    this
}

extern "C" fn connection_label(this: Id, _: Sel) -> Id {
    connection_fields(this)[0]
}

extern "C" fn connection_source(this: Id, _: Sel) -> Id {
    connection_fields(this)[1]
}

extern "C" fn connection_destination(this: Id, _: Sel) -> Id {
    connection_fields(this)[2]
}

extern "C" fn connection_event_mask(this: Id, _: Sel) -> usize {
    connection_fields(this)[3]
}

/// Sets an outlet using key-value coding, a `-setName:` setter, or `_name`/`name` ivar lookup.
fn set_outlet(object: Id, key: &str, value: Id) {
    if object == 0 || key.is_empty() {
        return;
    }
    if runtime::responds(object, "setValue:forKey:") {
        // Apple raises for an outlet the object doesn't have; it is skipped here.
        let (_, raised) =
            exception::catching(|| runtime::send(object, "setValue:forKey:", &[value, string::make(key)]));
        if raised.is_some() {
            let class_name = {
                let runtime_lock = runtime::lock();
                runtime_lock.class_name(runtime_lock.class_of(object))
            };
            log_once(format!(
                "UINib: outlet {key} of {class_name} has no setter or field; not set"
            ));
        }
        return;
    }
    let mut letters = key.chars();
    let first = letters
        .next()
        .map(|character| character.to_uppercase().collect::<String>())
        .unwrap_or_default();
    let setter = format!("set{first}{}:", letters.as_str());
    if runtime::responds(object, &setter) {
        runtime::send(object, &setter, &[value]);
        return;
    }
    let class = runtime::lock().class_of(object);
    for field in [format!("_{key}"), key.to_string()] {
        let Ok(name) = CString::new(field) else {
            return;
        };
        let ivar = reflect::get_instance_variable(class, name.as_ptr());
        if ivar != 0 {
            unsafe {
                let offset_cell = *(ivar as *const usize);
                let offset = if offset_cell == 0 {
                    0
                } else {
                    *(offset_cell as *const i32) as isize
                };
                *((object as isize + offset) as *mut Id) = if value == 0 {
                    0
                } else {
                    runtime::send(value, "retain", &[])
                };
            }
            return;
        }
    }
    let class_name = runtime::lock().class_name(class);
    log_once(format!(
        "UINib: outlet {key} of {class_name} has no setter or field; not set"
    ));
}

extern "C" fn outlet_connect(this: Id, _: Sel) {
    let [label, source, destination, _] = *connection_fields(this);
    set_outlet(source, &string::get(label), destination);
}

extern "C" fn outlet_collection_connect(this: Id, _: Sel) {
    let [label, source, destination, _] = *connection_fields(this);
    if source == 0 || destination == 0 {
        return;
    }
    let key = string::get(label);
    if key.is_empty() {
        return;
    }
    let current = if runtime::responds(source, &key) {
        runtime::send(source, &key, &[])
    } else {
        0
    };
    let mut items = collections::array_items(current);
    if !items.contains(&destination) {
        items.push(destination);
    }
    set_outlet(source, &key, collections::array_from(&items));
}

extern "C" fn event_connect(this: Id, _: Sel) {
    let [label, source, destination, mask] = *connection_fields(this);
    let action = string::get(label);
    if source != 0 && runtime::responds(source, "addTarget:action:forControlEvents:") {
        runtime::send(
            source,
            "addTarget:action:forControlEvents:",
            &[destination, runtime::sel(&action), mask],
        );
    } else if source != 0 {
        let class_name = {
            let runtime_lock = runtime::lock();
            runtime_lock.class_name(runtime_lock.class_of(source))
        };
        log_once(format!(
            "UINib: action {action} on {class_name}, which takes no targets; not connected"
        ));
    }
}

// ----- user-defined attributes: UINibKeyValuePair { isa, object, key path, value } -----

fn pair_fields(this: Id) -> &'static mut [usize; 3] {
    unsafe { &mut *((this + FIELDS_OFFSET) as *mut [usize; 3]) }
}

extern "C" fn pair_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let fields = ["UIObject", "UIKeyPath", "UIValue"]
        .map(|key| runtime::send(coder, "decodeObjectForKey:", &[string::make(key)]));
    *pair_fields(this) = fields;
    this
}

/// Applies `[object setValue:value forKeyPath:keyPath]`, logging unknown key paths instead of raising.
extern "C" fn pair_apply(this: Id, _: Sel) {
    let [object, key_path, value] = *pair_fields(this);
    if object == 0 || key_path == 0 {
        return;
    }
    let (_, raised) = exception::catching(|| runtime::send(object, "setValue:forKeyPath:", &[value, key_path]));
    if raised.is_some() {
        log_once(format!(
            "UINib: attribute {} of {} can't be set",
            string::get(key_path),
            string::describe_class_of(object)
        ));
    }
}

// ----- accessibility settings: UIRuntimeAccessibilityConfiguration -----
// { isa, object, label, hint, traits (an NSNumber), element (an NSNumber) }

fn access_fields(this: Id) -> &'static mut [usize; 5] {
    unsafe { &mut *((this + FIELDS_OFFSET) as *mut [usize; 5]) }
}

extern "C" fn access_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let keys = [
        "UIAccessibileObject",
        "UIAccessibilityLabel",
        "UIAccessibilityHint",
        "UIAccessibilityTraits",
        "UIAccessibilityElement",
    ];
    *access_fields(this) = keys.map(|key| runtime::send(coder, "decodeObjectForKey:", &[string::make(key)]));
    this
}

extern "C" fn access_apply(this: Id, _: Sel) {
    let [object, label, hint, traits, element] = *access_fields(this);
    if object == 0 {
        return;
    }
    for (value, setter) in [(label, "setAccessibilityLabel:"), (hint, "setAccessibilityHint:")] {
        if value != 0 && runtime::responds(object, setter) {
            runtime::send(object, setter, &[value]);
        }
    }
    for (value, setter) in [
        (traits, "setAccessibilityTraits:"),
        (element, "setIsAccessibilityElement:"),
    ] {
        if value != 0 && runtime::responds(object, setter) {
            runtime::send(object, setter, &[collections::number_as_i64(value) as usize]);
        }
    }
}

// ----- UIImageNibPlaceholder: a picture named in the nib -----

/// Decodes a `UIImageNibPlaceholder` into a real `UIImage` or a sized blank image fallback.
extern "C" fn image_placeholder_init_with_coder(_this: Id, _: Sel, coder: Id) -> Id {
    let name = runtime::send(coder, "decodeObjectForKey:", &[string::make("UIResourceName")]);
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
