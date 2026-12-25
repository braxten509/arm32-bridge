//! Guest class table built from 32-bit Objective-C metadata, categories, and runtime additions.
//!
//! Used by `bridge`, `functions`, `forward`, `wire`, and `classes_tests` to resolve guest methods,
//! slide ivar offsets, and cache repeated sends. Uses `guest32_image`, `rustc_hash`,
//! `arm32_bridge::translator::send_cache`, and sibling `convert` and `encoding` modules.
//!
//! Main parts, in order: constants and cache counters, method/lookup/class data types, the
//! `GuestClasses` table and its metadata loader, lookup and cache accessors, ivar sliding,
//! and runtime method mutation helpers.

use std::collections::HashSet as StdHashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use arm32_bridge::translator::send_cache::SendCache;
use guest32_image::{ClassTarget, Ivar32, Method32, ObjcMetadata32, Property32};
// FxHash: the bridge's tables are keyed by addresses and short names
// looked up on every message; the default (DoS-proof) hash cost several
// times more there.
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use super::convert::{CallPlan, HostCallOptions, HostTy};
use super::encoding::Signature;

const MAX_SUPERCLASS_DEPTH: usize = 256;
const MAX_IVAR_ALIGNMENT_SHIFT: u32 = 4;

/// Times the remembered messages were forgotten (for the stats line).
pub static FORGOTTEN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestMethod {
    /// Code address, Thumb bit as stored.
    pub imp: u32,
    pub types: String,
}

/// A message a game method answered: that method and how many argument
/// words it takes (receiver and selector included).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CachedSend {
    pub imp: u32,
    pub words: u32,
}

/// A message the host answered: its selector there and the call's shape
/// (types and options), so a repeat skips the lookups by name.
#[derive(Clone, Debug)]
pub struct HostSend {
    pub sel: usize,
    pub signature: Arc<Signature>,
    pub options: HostCallOptions,
    pub plan: Arc<CallPlan>,
}

/// A game method the host called: its code and the call's shape, so a
/// repeat skips the lookups by name and the type parsing.
#[derive(Debug)]
pub struct GuestEntry {
    pub imp: u32,
    pub signature: Signature,
    /// Each argument's host type, in order.
    pub host_types: Vec<HostTy>,
    /// The argument that is the place of an object the game gets and may change.
    pub given_argument: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup<'a> {
    Guest(&'a GuestMethod),
    /// The chain reached this framework class (or its metaclass) without
    /// finding the selector: the host object answers.
    Framework {
        class: String,
        meta: bool,
    },
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Super {
    None,
    Game(u32),
    Framework(String),
}

#[derive(Clone, Debug)]
pub struct GuestClass {
    pub address: u32,
    pub name: String,
    pub meta: bool,
    /// The metaclass of a class, the class of a metaclass.
    pub partner: u32,
    pub superclass: Super,
    pub flags: u32,
    pub instance_start: u32,
    pub instance_size: u32,
    pub ivars: Vec<Ivar32>,
    pub methods: HashMap<String, GuestMethod>,
    /// Declared properties, its categories' first (as Apple's runtime attaches them).
    pub properties: Vec<Property32>,
    /// Guest `protocol_t` addresses adopted by this class and its categories.
    pub protocols: Vec<u32>,
}

#[derive(Default)]
pub struct GuestClasses {
    classes: HashMap<u32, GuestClass>,
    by_name: HashMap<String, u32>,
    /// Game categories on framework classes: (class name, metaclass) -> methods.
    framework_categories: HashMap<(String, bool), HashMap<String, GuestMethod>>,
    /// Some game method's type encoding per selector name.
    selector_types: HashMap<String, String>,
    /// (class, selector) whose resolver was asked and added nothing: it is
    /// not asked again until the class's method table changes.
    refused_resolutions: HashSet<(u32, String)>,
    /// Messages a game method answered, by (receiver's class, selector
    /// address); forgotten whenever a method is added.
    sends: HashMap<(u32, u32), CachedSend>,
    /// Messages the host answered, kept and forgotten like `sends`.
    host_sends: HashMap<(u32, u32), Arc<HostSend>>,
    /// Game methods the host called, by (receiver's class, host selector);
    /// kept and forgotten like `sends`.
    guest_entries: HashMap<(u32, usize), Arc<GuestEntry>>,
    /// `objc_msgSend`'s lane (`translator::send_cache`): game methods translated
    /// code may jump to straight; forgotten with `sends`.
    lane: Option<&'static SendCache>,
    /// Messages only forwarding answers, by (receiver's class, selector
    /// address): the game `-forwardingTargetForSelector:` to ask and its
    /// selector (see `forward.rs` `forward_remembered`); forgotten with `sends`.
    forwards: HashMap<(u32, u32), (u32, u32)>,
}

impl GuestClasses {
    pub fn from_metadata(metadata: &ObjcMetadata32) -> Result<GuestClasses, String> {
        let mut table = GuestClasses::default();
        for class in &metadata.classes {
            table.classes.insert(
                class.address,
                GuestClass {
                    address: class.address,
                    name: class.name.clone(),
                    meta: false,
                    partner: class.meta_address,
                    superclass: superclass_of(&class.superclass, &class.name)?,
                    flags: class.instance.flags,
                    instance_start: class.instance.instance_start,
                    instance_size: class.instance.instance_size,
                    ivars: class.instance.ivars.clone(),
                    methods: method_map(&class.instance.methods),
                    properties: class.instance.properties.clone(),
                    protocols: class.instance.protocols.clone(),
                },
            );
            table.classes.insert(
                class.meta_address,
                GuestClass {
                    address: class.meta_address,
                    name: class.name.clone(),
                    meta: true,
                    partner: class.address,
                    superclass: superclass_of(&class.meta_superclass, &class.name)?,
                    flags: class.meta.flags,
                    instance_start: class.meta.instance_start,
                    instance_size: class.meta.instance_size,
                    ivars: Vec::new(),
                    methods: method_map(&class.meta.methods),
                    properties: class.meta.properties.clone(),
                    protocols: Vec::new(),
                },
            );
            table.by_name.insert(class.name.clone(), class.address);
        }
        for category in &metadata.categories {
            match &category.class {
                ClassTarget::Local(address) => {
                    let meta = table
                        .classes
                        .get(address)
                        .map(|class| class.partner)
                        .ok_or_else(|| format!("category {} names unknown class {address:#x}", category.name))?;
                    for (target, list) in [(*address, &category.instance_methods), (meta, &category.class_methods)] {
                        table.classes.get_mut(&target).unwrap().methods.extend(method_map(list));
                    }
                    let class = table.classes.get_mut(address).unwrap();
                    class
                        .properties
                        .splice(0..0, category.instance_properties.iter().cloned());
                    for &protocol in &category.protocols {
                        if !class.protocols.contains(&protocol) {
                            class.protocols.push(protocol);
                        }
                    }
                }
                ClassTarget::External(name) => {
                    for (meta, list) in [(false, &category.instance_methods), (true, &category.class_methods)] {
                        table
                            .framework_categories
                            .entry((name.clone(), meta))
                            .or_default()
                            .extend(method_map(list));
                    }
                }
                other => return Err(format!("category {} on {other:?}", category.name)),
            }
        }
        let all = table
            .classes
            .values()
            .map(|class| &class.methods)
            .chain(table.framework_categories.values());
        let mut types = HashMap::default();
        for methods in all {
            for (name, method) in methods {
                types.entry(name.clone()).or_insert_with(|| method.types.clone());
            }
        }
        table.selector_types = types;
        Ok(table)
    }

    /// The type encoding of some game method named `selector` (an override has
    /// the framework method's types).
    pub fn types_for_selector(&self, selector: &str) -> Option<&str> {
        self.selector_types.get(selector).map(String::as_str)
    }

    pub fn lookup(&self, class: u32, selector: &str) -> Lookup<'_> {
        self.lookup_with_owner(class, selector).1
    }

    /// Looks up `selector` starting at `class`, returning the declaring game class when found there.
    pub fn lookup_with_owner(&self, mut class: u32, selector: &str) -> (u32, Lookup<'_>) {
        for _ in 0..MAX_SUPERCLASS_DEPTH {
            let Some(record) = self.classes.get(&class) else {
                return (class, Lookup::Missing);
            };
            if let Some(method) = record.methods.get(selector) {
                return (class, Lookup::Guest(method));
            }
            match &record.superclass {
                Super::Game(next) => class = *next,
                Super::Framework(name) => {
                    return (
                        class,
                        Lookup::Framework {
                            class: name.clone(),
                            meta: record.meta,
                        },
                    );
                }
                Super::None => return (class, Lookup::Missing),
            }
        }
        (class, Lookup::Missing)
    }

    /// The game method an earlier message to `class` with the selector at
    /// `selector` reached, while no method has been added since.
    pub fn cached_send(&self, class: u32, selector: u32) -> Option<CachedSend> {
        self.sends.get(&(class, selector)).copied()
    }

    /// Remembers the game method a message reached (see `cached_send`).
    pub fn remember_send(&mut self, class: u32, selector: u32, send: CachedSend) {
        self.sends.insert((class, selector), send);
    }

    /// The host method an earlier message to `class` with the selector at
    /// `selector` reached, while no method has been added since.
    pub fn cached_host_send(&self, class: u32, selector: u32) -> Option<Arc<HostSend>> {
        self.host_sends.get(&(class, selector)).cloned()
    }

    pub fn remember_host_send(&mut self, class: u32, selector: u32, send: HostSend) {
        self.host_sends.insert((class, selector), Arc::new(send));
    }

    /// The game method an earlier host call to `class` with the host
    /// selector `selector` reached, while no method has changed since.
    pub fn cached_guest_entry(&self, class: u32, selector: usize) -> Option<Arc<GuestEntry>> {
        self.guest_entries.get(&(class, selector)).cloned()
    }

    pub fn remember_guest_entry(&mut self, class: u32, selector: usize, entry: GuestEntry) -> Arc<GuestEntry> {
        let entry = Arc::new(entry);
        self.guest_entries.insert((class, selector), entry.clone());
        entry
    }

    /// The game `-forwardingTargetForSelector:` `(code, selector)` a message to
    /// `class` with the selector at `selector` is forwarded by (see `forwards`).
    pub fn cached_forward(&self, class: u32, selector: u32) -> Option<(u32, u32)> {
        self.forwards.get(&(class, selector)).copied()
    }

    pub fn remember_forward(&mut self, class: u32, selector: u32, forwarder: (u32, u32)) {
        self.forwards.insert((class, selector), forwarder);
    }

    /// Game methods go into `objc_msgSend`'s lane from now on (see `lane`).
    pub fn use_lane(&mut self, lane: &'static SendCache) {
        self.lane = Some(lane);
    }

    pub fn lane(&self) -> Option<&'static SendCache> {
        self.lane
    }

    pub fn class_named(&self, name: &str) -> Option<&GuestClass> {
        self.classes.get(self.by_name.get(name)?)
    }

    pub fn class(&self, address: u32) -> Option<&GuestClass> {
        self.classes.get(&address)
    }

    /// Game classes in an order where every superclass comes first.
    pub fn classes_parents_first(&self) -> Vec<&GuestClass> {
        let mut ordered: Vec<&GuestClass> = Vec::new();
        let mut done = StdHashSet::new();
        let mut names: Vec<&String> = self.by_name.keys().collect();
        names.sort();
        for name in names {
            let mut chain = Vec::new();
            let mut at = self.by_name[name];
            while let Some(class) = self.classes.get(&at) {
                if done.contains(&at) {
                    break;
                }
                chain.push(class);
                match class.superclass {
                    Super::Game(next) => at = next,
                    _ => break,
                }
            }
            for class in chain.into_iter().rev() {
                if done.insert(class.address) {
                    ordered.push(class);
                }
            }
        }
        ordered
    }

    /// Slides subclass ivars past any grown game superclass (Apple's `moveIvars`).
    ///
    /// A class compiled when its game superclass was smaller starts where the
    /// superclass now ends, moving its ivars by one aligned offset. Parents run
    /// first so slides add up, returning each moved offset variable and delta.
    pub fn slide_ivars(&mut self) -> Vec<(u32, u32)> {
        let order: Vec<u32> = self.classes_parents_first().iter().map(|class| class.address).collect();
        let mut moved = Vec::new();
        for address in order {
            let Super::Game(parent) = self.classes[&address].superclass else {
                continue;
            };
            let super_size = self.classes.get(&parent).map_or(0, |record| record.instance_size);
            let class = self.classes.get_mut(&address).unwrap();
            if class.instance_start >= super_size {
                continue;
            }
            let align = class
                .ivars
                .iter()
                .map(|ivar| 1u32 << ivar.alignment.min(MAX_IVAR_ALIGNMENT_SHIFT))
                .max()
                .unwrap_or(1);
            let diff = (super_size - class.instance_start).div_ceil(align) * align;
            for ivar in &mut class.ivars {
                ivar.offset += diff;
                if ivar.offset_address != 0 {
                    moved.push((ivar.offset_address, diff));
                }
            }
            class.instance_start += diff;
            class.instance_size += diff;
        }
        moved
    }

    pub fn framework_category_method(&self, class: &str, meta: bool, selector: &str) -> Option<&GuestMethod> {
        self.framework_categories.get(&(class.to_string(), meta))?.get(selector)
    }

    /// Every game method on a framework class: `(class name, meta, selector)`.
    pub fn framework_category_entries(&self) -> Vec<(String, bool, String)> {
        self.framework_categories
            .iter()
            .flat_map(|((class, meta), methods)| {
                methods
                    .keys()
                    .map(move |selector| (class.clone(), *meta, selector.clone()))
            })
            .collect()
    }

    /// The selectors a class (or metaclass) itself answers.
    pub fn selectors_of(&self, class: u32) -> Vec<&str> {
        self.classes
            .get(&class)
            .map(|record| record.methods.keys().map(String::as_str).collect())
            .unwrap_or_default()
    }

    /// Whether this class's resolver already said no for `selector` and added nothing.
    pub fn resolution_refused(&self, class: u32, selector: &str) -> bool {
        self.refused_resolutions.contains(&(class, selector.to_string()))
    }

    /// Remembers that this class's resolver said no for `selector`.
    pub fn refuse_resolution(&mut self, class: u32, selector: &str) {
        self.refused_resolutions.insert((class, selector.to_string()));
    }

    /// `class_addMethod` on a framework class: kept like a category method.
    pub fn add_framework_method(
        &mut self,
        class: &str,
        meta: bool,
        selector: &str,
        implementation: u32,
        types: &str,
    ) -> bool {
        let methods = self.framework_categories.entry((class.to_string(), meta)).or_default();
        if methods.contains_key(selector) {
            return false;
        }
        methods.insert(
            selector.to_string(),
            GuestMethod {
                imp: implementation,
                types: types.to_string(),
            },
        );
        self.refused_resolutions.clear();
        self.forget_sends();
        true
    }

    /// Every registered non-metaclass game class, sorted deterministically by name.
    pub fn all_classes(&self) -> Vec<&GuestClass> {
        let mut names: Vec<&String> = self.by_name.keys().collect();
        names.sort();
        names
            .into_iter()
            .filter_map(|name| self.classes.get(&self.by_name[name]))
            .collect()
    }

    /// Every method declared directly on `class` (not inherited), sorted by selector name.
    pub fn methods_of(&self, class: u32) -> Vec<(String, GuestMethod)> {
        let Some(record) = self.classes.get(&class) else {
            return Vec::new();
        };
        let mut list: Vec<(String, GuestMethod)> = record
            .methods
            .iter()
            .map(|(name, method)| (name.clone(), method.clone()))
            .collect();
        list.sort_by(|left, right| left.0.cmp(&right.0));
        list
    }

    /// Adds a runtime-allocated class pair (`objc_allocateClassPair`); hidden by name until published.
    pub fn add_dynamic_class_pair(&mut self, instance: GuestClass, metaclass: GuestClass, publish: bool) {
        let address = instance.address;
        let name = instance.name.clone();
        self.classes.insert(address, instance);
        self.classes.insert(metaclass.address, metaclass);
        if publish {
            self.by_name.insert(name, address);
        }
        self.forget_sends();
    }

    /// Publishes a previously allocated dynamic class by name (`objc_registerClassPair`).
    pub fn publish_class(&mut self, address: u32) -> bool {
        let Some(record) = self.classes.get(&address) else {
            return false;
        };
        if record.meta {
            return false;
        }
        self.by_name.insert(record.name.clone(), address);
        self.forget_sends();
        true
    }

    /// Removes a runtime-allocated class pair (`objc_disposeClassPair`).
    pub fn remove_class_pair(&mut self, address: u32) -> bool {
        let Some(record) = self.classes.remove(&address) else {
            return false;
        };
        if self.by_name.get(&record.name) == Some(&address) {
            self.by_name.remove(&record.name);
        }
        self.classes.remove(&record.partner);
        self.forget_sends();
        true
    }

    /// Records `protocol` on `class` unless already present.
    pub fn add_protocol(&mut self, class: u32, protocol: u32) -> bool {
        let Some(record) = self.classes.get_mut(&class) else {
            return false;
        };
        if record.protocols.contains(&protocol) {
            return false;
        }
        record.protocols.push(protocol);
        true
    }

    /// Replaces `selector`'s implementation on `class`, or adds it if absent (`class_replaceMethod`).
    pub fn replace_or_add_method(
        &mut self,
        class: u32,
        selector: &str,
        implementation: u32,
        types: &str,
    ) -> Option<u32> {
        let record = self.classes.get_mut(&class)?;
        let old = record.methods.get(selector).map(|method| method.imp);
        let kept_types = record
            .methods
            .get(selector)
            .map(|method| method.types.clone())
            .filter(|existing| !existing.is_empty())
            .unwrap_or_else(|| types.to_string());
        record.methods.insert(
            selector.to_string(),
            GuestMethod {
                imp: implementation,
                types: kept_types,
            },
        );
        self.refused_resolutions.retain(|(owner, _)| *owner != class);
        self.forget_sends();
        old
    }

    /// Replaces or adds a framework-class method override (`class_replaceMethod` on a host class).
    pub fn replace_framework_method(
        &mut self,
        class: &str,
        meta: bool,
        selector: &str,
        implementation: u32,
        types: &str,
    ) -> Option<u32> {
        let methods = self.framework_categories.entry((class.to_string(), meta)).or_default();
        let old = methods.get(selector).map(|method| method.imp);
        let kept_types = methods
            .get(selector)
            .map(|method| method.types.clone())
            .filter(|existing| !existing.is_empty())
            .unwrap_or_else(|| types.to_string());
        methods.insert(
            selector.to_string(),
            GuestMethod {
                imp: implementation,
                types: kept_types,
            },
        );
        self.refused_resolutions.clear();
        self.forget_sends();
        old
    }

    /// A game method's code replaced (`game_fixes`): answers the old code.
    pub fn replace_method(&mut self, class: u32, selector: &str, implementation: u32) -> Option<u32> {
        let method = self.classes.get_mut(&class)?.methods.get_mut(selector)?;
        let old = std::mem::replace(&mut method.imp, implementation);
        self.forget_sends();
        Some(old)
    }

    /// `class_addMethod`: adds unless the class itself already has the selector.
    pub fn add_method(&mut self, class: u32, selector: &str, implementation: u32, types: &str) -> bool {
        let Some(record) = self.classes.get_mut(&class) else {
            return false;
        };
        if record.methods.contains_key(selector) {
            return false;
        }
        record.methods.insert(
            selector.to_string(),
            GuestMethod {
                imp: implementation,
                types: types.to_string(),
            },
        );
        self.refused_resolutions.retain(|(owner, _)| *owner != class);
        self.forget_sends();
        true
    }

    /// Forgets every remembered message (a method changed).
    fn forget_sends(&mut self) {
        self.sends.clear();
        self.host_sends.clear();
        self.guest_entries.clear();
        self.forwards.clear();
        if let Some(lane) = self.lane {
            lane.clear();
        }
        FORGOTTEN.fetch_add(1, Ordering::Relaxed);
    }
}

fn method_map(list: &[Method32]) -> HashMap<String, GuestMethod> {
    list.iter()
        .map(|method| {
            (
                method.name.clone(),
                GuestMethod {
                    imp: method.imp,
                    types: method.types.clone(),
                },
            )
        })
        .collect()
}

fn superclass_of(target: &ClassTarget, what: &str) -> Result<Super, String> {
    Ok(match target {
        ClassTarget::Local(address) => Super::Game(*address),
        ClassTarget::External(name) => Super::Framework(name.clone()),
        ClassTarget::Null => Super::None,
        ClassTarget::OtherSymbol(symbol) => {
            return Err(format!("{what}: superclass bound to non-class symbol {symbol}"))
        }
    })
}
