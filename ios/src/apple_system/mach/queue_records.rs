//! What each dispatch queue is: creation, attributes, labels, global queues, specific data, QoS and width.
//!
//! Used by `super::{queues, queue_context, object_classes, dispatch_blocks}` and every module that
//! creates a queue. Uses `super::queues` for scheduling state, `super::queue_functions` for
//! destructors, `super::object_classes` for the objects, `super::object_contexts` and `crate::apple::shared::counted`.
//!
//! Main parts, in order: QoS and priority constants, `Record` and `Attributes`, `register`,
//! global and main queues, queue creation, the queue and attribute C functions, and private helpers.

use super::object_classes::{self, ObjectKind};
use super::{object_contexts, queue_functions, queues};
use crate::apple::shared::counted;
use crate::loader::symbols::{leak_cstr, Registry};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub(super) const QOS_UNSPECIFIED: u32 = 0;
const QOS_MAINTENANCE: u32 = 0x05;
const QOS_BACKGROUND: u32 = 0x09;
const QOS_UTILITY: u32 = 0x11;
pub(super) const QOS_DEFAULT: u32 = 0x15;
const QOS_USER_INITIATED: u32 = 0x19;
pub(super) const QOS_USER_INTERACTIVE: u32 = 0x21;
/// The lowest relative priority inside a QoS class (the highest is 0).
const MINIMUM_RELATIVE_PRIORITY: i32 = -15;
const PRIORITY_HIGH: i64 = 2;
const PRIORITY_DEFAULT: i64 = 0;
const PRIORITY_LOW: i64 = -2;
const PRIORITY_BACKGROUND: i64 = -32768;
const DISPATCH_QUEUE_OVERCOMMIT: u64 = 2;
/// Swift's async jobs ask for queues that keep to one thread a core; ours all do.
const DISPATCH_QUEUE_COOPERATIVE: u64 = 4;
/// `DISPATCH_AUTORELEASE_FREQUENCY_WORK_ITEM` and the last known frequency (`NEVER`).
const AUTORELEASE_WORK_ITEM: u64 = 1;
const AUTORELEASE_NEVER: u64 = 2;
/// `dispatch_queue_set_width` values below zero ask for a width from the processor count.
const WIDTH_FROM_PROCESSORS: isize = 0;
/// The global queues' classes, highest first, with the end of their labels.
const GLOBAL_CLASSES: [(u32, &str); 5] = [
    (QOS_USER_INTERACTIVE, "user-interactive-qos"),
    (QOS_USER_INITIATED, "user-initiated-qos"),
    (QOS_DEFAULT, "default-qos"),
    (QOS_UTILITY, "utility-qos"),
    (QOS_BACKGROUND, "background-qos"),
];
/// A plain and an overcommit queue for each class.
const GLOBAL_QUEUE_COUNT: usize = GLOBAL_CLASSES.len() * 2;

/// What is remembered about one queue, kept for the rest of the run.
pub(super) struct Record {
    /// The C string `dispatch_queue_get_label` answers.
    pub label: usize,
    pub qos: u32,
    pub relative_priority: i32,
    /// Each block gets its own autorelease pool.
    pub pool_per_block: bool,
    /// Made initially inactive and not yet activated.
    inactive: AtomicBool,
    /// `dispatch_suspend` calls not yet resumed.
    suspensions: AtomicUsize,
    /// Key to (context, destructor) of `dispatch_queue_set_specific`.
    specific: Mutex<HashMap<usize, (usize, usize)>>,
}

/// What a `dispatch_queue_attr_t` asks for. The default is `DISPATCH_QUEUE_SERIAL` (NULL).
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Attributes {
    concurrent: bool,
    inactive: bool,
    qos: u32,
    relative_priority: i32,
    autorelease_frequency: u64,
}

static RECORDS: Mutex<Option<HashMap<usize, Arc<Record>>>> = Mutex::new(None);
/// The attribute objects handed out, one for each different request.
static ATTRIBUTES: Mutex<Vec<(usize, Attributes)>> = Mutex::new(Vec::new());
static MAIN_QUEUE_OBJECT: OnceLock<usize> = OnceLock::new();
static GLOBAL_QUEUE_OBJECTS: OnceLock<[usize; GLOBAL_QUEUE_COUNT]> = OnceLock::new();

/// Registers queue creation, attribute and query functions, `_dispatch_main_q` and the concurrent attribute.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dispatch_get_global_queue", dispatch_get_global_queue as usize);
    registry.function("dispatch_queue_create", dispatch_queue_create as usize);
    registry.function("dispatch_queue_create_with_target$V2", create_with_target as usize);
    registry.function("dispatch_queue_get_label", queue_get_label as usize);
    registry.function("dispatch_queue_get_qos_class", queue_get_qos_class as usize);
    registry.function("dispatch_queue_set_specific", queue_set_specific as usize);
    registry.function("dispatch_queue_get_specific", queue_get_specific as usize);
    registry.function("dispatch_queue_set_width", queue_set_width as usize);
    registry.function("dispatch_queue_attr_make_with_qos_class", attribute_with_qos as usize);
    registry.function(
        "dispatch_queue_attr_make_with_autorelease_frequency",
        attribute_with_autorelease as usize,
    );
    registry.function(
        "dispatch_queue_attr_make_initially_inactive",
        attribute_inactive as usize,
    );
    registry.data("_dispatch_main_q", main_queue());
    registry.data("_dispatch_queue_attr_concurrent", concurrent_attribute());
}

/// The main queue's object.
pub(super) fn main_queue() -> usize {
    *MAIN_QUEUE_OBJECT.get_or_init(|| {
        let queue = object_classes::new_object(ObjectKind::MainQueue);
        add_record(queue, "com.apple.main-thread", QOS_USER_INTERACTIVE, 0, false, false);
        queue
    })
}

/// Returns the global queue for a priority or QoS class and `DISPATCH_QUEUE_OVERCOMMIT`, or NULL if unknown.
pub(crate) extern "C" fn dispatch_get_global_queue(priority: i64, flags: u64) -> usize {
    let class = match priority {
        PRIORITY_HIGH => QOS_USER_INITIATED,
        PRIORITY_DEFAULT => QOS_DEFAULT,
        PRIORITY_LOW => QOS_UTILITY,
        PRIORITY_BACKGROUND => QOS_BACKGROUND,
        other => u32::try_from(other).unwrap_or(u32::MAX),
    };
    let Some(index) = GLOBAL_CLASSES.iter().position(|&(known, _)| known == class) else {
        return 0;
    };
    if flags & !(DISPATCH_QUEUE_OVERCOMMIT | DISPATCH_QUEUE_COOPERATIVE) != 0 {
        return 0;
    }
    global_queues()[index * 2 + usize::from(flags & DISPATCH_QUEUE_OVERCOMMIT != 0)]
}

/// Creates a queue from a label and attributes (NULL: serial).
pub(crate) extern "C" fn dispatch_queue_create(label: usize, attributes: usize) -> usize {
    create_with_target(label, attributes, 0)
}

/// The record of a queue object, if `queue` is one.
pub(super) fn record(queue: usize) -> Option<Arc<Record>> {
    RECORDS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|records| records.get(&queue).cloned())
}

/// Whether `queue` is one of the global queues.
pub(super) fn is_global(queue: usize) -> bool {
    GLOBAL_QUEUE_OBJECTS.get().is_some_and(|queues| queues.contains(&queue))
}

/// The queue's label as text ("" for none or for something that is not a queue).
pub(super) fn label_text(queue: usize) -> String {
    record(queue).map_or_else(String::new, |record| unsafe {
        crate::apple_objects::runtime::cstr(record.label)
    })
}

/// `dispatch_suspend` on a queue; false for the main queue, a global queue or a stranger.
pub(crate) fn suspend(queue: usize) -> bool {
    let Some(record) = record(queue) else { return false };
    if !queues::suspend_queue(queue) {
        return false;
    }
    record.suspensions.fetch_add(1, Ordering::SeqCst);
    true
}

/// `dispatch_resume` on a queue; an inactive one with nothing else holding it becomes active.
pub(crate) fn resume(queue: usize) -> bool {
    let Some(record) = record(queue) else { return false };
    let suspended_by_game = record
        .suspensions
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |count| count.checked_sub(1))
        .is_ok();
    if suspended_by_game || record.inactive.swap(false, Ordering::SeqCst) {
        queues::resume_queue(queue);
        return true;
    }
    false
}

/// `dispatch_activate` on a queue: starts one made inactive, and does nothing for others.
pub(crate) fn activate(queue: usize) {
    if let Some(record) = record(queue) {
        if record.inactive.swap(false, Ordering::SeqCst) {
            queues::resume_queue(queue);
        }
    }
}

fn global_queues() -> &'static [usize; GLOBAL_QUEUE_COUNT] {
    GLOBAL_QUEUE_OBJECTS.get_or_init(|| {
        std::array::from_fn(|index| {
            let (class, name) = GLOBAL_CLASSES[index / 2];
            let overcommit = if index % 2 == 1 { ".overcommit" } else { "" };
            let queue = object_classes::new_object(ObjectKind::GlobalQueue);
            add_record(
                queue,
                &format!("com.apple.root.{name}{overcommit}"),
                class,
                0,
                false,
                false,
            );
            queue
        })
    })
}

fn add_record(queue: usize, label: &str, qos: u32, relative_priority: i32, pool_per_block: bool, inactive: bool) {
    let record = Arc::new(Record {
        label: leak_cstr(label),
        qos,
        relative_priority,
        pool_per_block,
        inactive: AtomicBool::new(inactive),
        suspensions: AtomicUsize::new(0),
        specific: Mutex::new(HashMap::new()),
    });
    RECORDS
        .lock()
        .unwrap()
        .get_or_insert_with(Default::default)
        .insert(queue, record);
}

extern "C" fn create_with_target(label: usize, attributes: usize, target: usize) -> usize {
    let attributes = attributes_of(attributes);
    let kind = if attributes.concurrent {
        ObjectKind::ConcurrentQueue
    } else {
        ObjectKind::SerialQueue
    };
    let queue = object_classes::new_object(kind);
    queues::add_queue(queue, attributes.concurrent);
    add_record(
        queue,
        &unsafe { crate::apple_objects::runtime::cstr(label) },
        attributes.qos,
        attributes.relative_priority,
        attributes.autorelease_frequency == AUTORELEASE_WORK_ITEM,
        attributes.inactive,
    );
    counted::track(queue, finalize);
    if target != 0 {
        queues::dispatch_set_target_queue(queue, target);
    }
    if attributes.inactive {
        queues::suspend_queue(queue);
    }
    queue
}

/// The last reference is gone: the specific data is destroyed and the target let go.
fn finalize(queue: usize) {
    if let Some(record) = record(queue) {
        let entries: Vec<(usize, usize)> = record
            .specific
            .lock()
            .unwrap()
            .drain()
            .map(|(_, entry)| entry)
            .collect();
        entries.into_iter().for_each(destroy_later);
    }
    object_contexts::finalize(queue, queues::target_of(queue).unwrap_or(0));
    queues::release_target(queue);
}

/// Runs a specific-data destructor on the default global queue, as libdispatch does.
fn destroy_later((context, destructor): (usize, usize)) {
    if destructor != 0 {
        let queue = dispatch_get_global_queue(PRIORITY_DEFAULT, 0);
        queue_functions::send_function(queue, context, destructor);
    }
}

/// The label of `queue`, or of the current queue for NULL (`DISPATCH_CURRENT_QUEUE_LABEL`).
extern "C" fn queue_get_label(queue: usize) -> usize {
    let queue = if queue == 0 {
        super::queue_context::current_queue()
    } else {
        queue
    };
    record(queue).map_or_else(|| leak_cstr(""), |record| record.label)
}

extern "C" fn queue_get_qos_class(queue: usize, relative_priority: *mut i32) -> u32 {
    let record = record(queue);
    if !relative_priority.is_null() {
        unsafe { *relative_priority = record.as_ref().map_or(0, |record| record.relative_priority) };
    }
    record.map_or(QOS_UNSPECIFIED, |record| record.qos)
}

/// Stores, replaces or (with a NULL context) removes a queue's value for `key`.
extern "C" fn queue_set_specific(queue: usize, key: usize, context: usize, destructor: usize) {
    if key == 0 || is_global(queue) {
        return;
    }
    let Some(record) = record(queue) else { return };
    let old = {
        let mut specific = record.specific.lock().unwrap();
        if context == 0 {
            specific.remove(&key)
        } else {
            specific.insert(key, (context, destructor))
        }
    };
    if let Some(old) = old {
        destroy_later(old);
    }
}

/// The queue's own value for `key` (its targets are not asked), or NULL.
pub(super) extern "C" fn queue_get_specific(queue: usize, key: usize) -> usize {
    record(queue)
        .and_then(|record| record.specific.lock().unwrap().get(&key).map(|&(context, _)| context))
        .unwrap_or(0)
}

/// Limits how many blocks of a concurrent queue run at once.
extern "C" fn queue_set_width(queue: usize, width: isize) {
    let width = if width < WIDTH_FROM_PROCESSORS {
        std::thread::available_parallelism().map_or(1, |count| count.get())
    } else {
        width.max(1) as usize
    };
    if !queues::set_width(queue, width) {
        crate::log!("dispatch_queue_set_width: not a concurrent queue the game made (ignored)");
    }
}

fn concurrent_attribute() -> usize {
    attribute_object(Attributes {
        concurrent: true,
        ..Attributes::default()
    })
}

/// What an attribute pointer asks for; a pointer we never gave out means concurrent.
fn attributes_of(attribute: usize) -> Attributes {
    if attribute == 0 {
        return Attributes::default();
    }
    let known = ATTRIBUTES.lock().unwrap();
    known.iter().find(|(object, _)| *object == attribute).map_or_else(
        || Attributes {
            concurrent: true,
            ..Attributes::default()
        },
        |&(_, attributes)| attributes,
    )
}

/// The object standing for `attributes` (NULL for plain serial).
fn attribute_object(attributes: Attributes) -> usize {
    if attributes == Attributes::default() {
        return 0;
    }
    let existing = |known: &[(usize, Attributes)]| {
        known
            .iter()
            .find(|(_, other)| *other == attributes)
            .map(|&(object, _)| object)
    };
    if let Some(object) = existing(&ATTRIBUTES.lock().unwrap()) {
        return object;
    }
    // Made outside the lock: defining the class takes the runtime's lock.
    let made = object_classes::new_object(ObjectKind::QueueAttribute);
    let mut known = ATTRIBUTES.lock().unwrap();
    existing(&known).unwrap_or_else(|| {
        known.push((made, attributes));
        made
    })
}

/// Whether `class` and `relative_priority` are a QoS request libdispatch accepts.
pub(super) fn valid_qos(class: u32, relative_priority: i32) -> bool {
    let known = [
        QOS_UNSPECIFIED,
        QOS_MAINTENANCE,
        QOS_BACKGROUND,
        QOS_UTILITY,
        QOS_DEFAULT,
        QOS_USER_INITIATED,
        QOS_USER_INTERACTIVE,
    ];
    known.contains(&class) && (MINIMUM_RELATIVE_PRIORITY..=0).contains(&relative_priority)
}

extern "C" fn attribute_with_qos(attribute: usize, class: u32, relative_priority: i32) -> usize {
    if !valid_qos(class, relative_priority) {
        return 0;
    }
    attribute_object(Attributes {
        qos: class,
        relative_priority,
        ..attributes_of(attribute)
    })
}

extern "C" fn attribute_with_autorelease(attribute: usize, frequency: u64) -> usize {
    if frequency > AUTORELEASE_NEVER {
        return 0;
    }
    attribute_object(Attributes {
        autorelease_frequency: frequency,
        ..attributes_of(attribute)
    })
}

/// The attributes of a serial queue that waits for `dispatch_activate`.
pub(super) fn initially_inactive() -> usize {
    attribute_inactive(0)
}

extern "C" fn attribute_inactive(attribute: usize) -> usize {
    attribute_object(Attributes {
        inactive: true,
        ..attributes_of(attribute)
    })
}
