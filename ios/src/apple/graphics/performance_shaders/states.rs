//! `MPSState`, `MPSStateResourceList`, `MPSCommandBuffer`, `MPSPredicate` and `MPSKeyedUnarchiver`.
//!
//! Used by programs that pass values between kernels, and by every kernel here to record its work, since
//! a predicate can call that work off. Uses `super::{arrays, kernel}` and `graphics::metal`.
//!
//! Main parts, in order: `record`, the classes, states and their resources, the command buffer that
//! passes its messages on, predicates, the unarchiver, and the framework's C functions.

use super::kernel::{kernel_class, whole};
use crate::apple::core_data::{collections, data};
use crate::apple::graphics::metal;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods, register_empty_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::libc::variadic;
use crate::loader::symbols::Registry;

/// Bytes a predicate's number takes.
const PREDICATE_BYTES: usize = 4;
const MOST_LISTED: usize = 64;

variadic!(ios_mps_resource_sizes, 3, ios_mps_resource_sizes_impl);

/// Records a kernel's work on `command_buffer`, left out when its predicate holds 0 by then.
pub(super) fn record(
    command_buffer: Id,
    reads: &[Id],
    writes: &[Id],
    held: &[Id],
    work: impl Fn() + Send + Sync + 'static,
) {
    let predicate = predicate_of(command_buffer);
    let Some((buffer, offset)) = predicate else {
        metal::record_processor_step(command_buffer, reads, writes, held, work);
        return;
    };
    let mut all_reads = reads.to_vec();
    all_reads.push(buffer);
    metal::record_processor_step(command_buffer, &all_reads, writes, held, move || {
        let mut value = [0u8; PREDICATE_BYTES];
        metal::read_buffer_bytes(buffer, offset, &mut value);
        if u32::from_le_bytes(value) != 0 {
            work();
        }
    });
}

fn predicate_of(command_buffer: Id) -> Option<(Id, usize)> {
    let class = runtime::class_named("MPSCommandBuffer");
    if command_buffer == 0 || !runtime::is_kind_of(command_buffer, class) {
        return None;
    }
    let predicate = property_get(command_buffer, "predicate")? as Id;
    let buffer = property_get(predicate, "predicateBuffer")? as Id;
    (buffer != 0).then(|| (buffer, whole(predicate, "predicateOffset", 0)))
}

pub(super) fn register(registry: &mut Registry) {
    register_states();
    register_command_buffer();
    register_unarchiver();
    register_functions(registry);
}

fn register_states() {
    let list = kernel_class("MPSStateResourceList", "NSObject", &[]);
    methods(
        list,
        &[
            ("appendTexture:", append as usize),
            ("appendBuffer:", append_size as usize),
        ],
    );
    class_methods(
        list,
        &[
            ("resourceList", new_list as usize),
            ("resourceListWithBufferSizes:", ios_mps_resource_sizes as usize),
        ],
    );
    let state = kernel_class("MPSState", "NSObject", &[]);
    methods(
        state,
        &[
            ("initWithDevice:bufferSize:", init_with_size as usize),
            (
                "initWithDevice:textureDescriptor:",
                init_with_texture_descriptor as usize,
            ),
            ("initWithDevice:resourceList:", init_with_list as usize),
            ("initWithResource:", init_with_resource as usize),
            ("initWithResources:", init_with_resources as usize),
            ("resource", first_resource as usize),
            ("resourceAtIndex:allocateMemory:", resource_at as usize),
            ("bufferSizeAtIndex:", buffer_size_at as usize),
            ("resourceTypeAtIndex:", resource_type_at as usize),
            ("resourceCount", resource_count as usize),
            ("resourceSize", resource_size as usize),
            ("readCount", read_count as usize),
            ("setReadCount:", set_read_count as usize),
            ("label", label as usize),
            ("setLabel:", set_label as usize),
            ("isTemporary", is_temporary as usize),
            ("synchronizeOnCommandBuffer:", synchronize as usize),
        ],
    );
    class_methods(
        state,
        &[
            ("temporaryStateWithCommandBuffer:", temporary_empty as usize),
            (
                "temporaryStateWithCommandBuffer:bufferSize:",
                temporary_with_size as usize,
            ),
            (
                "temporaryStateWithCommandBuffer:textureDescriptor:",
                temporary_with_texture as usize,
            ),
            (
                "temporaryStateWithCommandBuffer:resourceList:",
                temporary_with_list as usize,
            ),
        ],
    );
}

fn device_of(command_buffer: Id) -> Id {
    runtime::send(metal::plain_command_buffer(command_buffer), "device", &[])
}

fn fresh(class_name: &str) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class_name));
    counted::track(object, |_| {});
    object
}

fn entries(object: Id) -> Vec<Id> {
    collections::array_items(property_get(object, "resources").unwrap_or(0) as Id)
}

fn keep_entries(object: Id, resources: &[Id]) {
    let array = collections::array_from(resources);
    property_set_object(object, "resources", array);
    counted::release(array);
}

fn add_entry(object: Id, entry: Id) {
    let mut all = entries(object);
    all.push(entry);
    keep_entries(object, &all);
}

extern "C" fn new_list(_: Class, _: Sel) -> Id {
    counted::autorelease(fresh("MPSStateResourceList"))
}

extern "C" fn append(this: Id, _: Sel, resource: Id) {
    add_entry(this, resource);
}

/// A size stands in the list as a number until a state makes the buffer.
extern "C" fn append_size(this: Id, _: Sel, size: usize) {
    add_entry(this, collections::number_unsigned(size as u64));
}

#[no_mangle]
extern "C" fn ios_mps_resource_sizes_impl(class: Class, _: Sel, first: usize, arguments: *const u64) -> Id {
    let list = new_list(class, 0);
    let mut size = first;
    for index in 0..MOST_LISTED {
        if size == 0 {
            break;
        }
        append_size(list, 0, size);
        // SAFETY: the sizes go on until a 0.
        size = unsafe { *arguments.add(index) } as usize;
    }
    list
}

/// Whether an entry of a state is a number that stands for a buffer not yet made, or a descriptor.
fn kind_of(entry: Id) -> usize {
    let is = |name: &str| {
        let class = runtime::class_named(name);
        class != 0 && runtime::is_kind_of(entry, class)
    };
    if is("NSNumber") || is("MTLBuffer") {
        1
    } else if is("MTLTexture") || is("MTLTextureDescriptor") {
        2
    } else {
        0
    }
}

/// The buffer or texture of an entry, made now if it was only described.
fn materialize(state: Id, index: usize) -> Id {
    let mut all = entries(state);
    let Some(&entry) = all.get(index) else {
        return 0;
    };
    let device = property_get(state, "device").unwrap_or(0) as Id;
    let is = |name: &str| runtime::is_kind_of(entry, runtime::class_named(name));
    let made = if is("NSNumber") {
        let size = collections::number_as_i64(entry).max(0) as usize;
        super::arrays::new_buffer(device, size)
    } else if is("MTLTextureDescriptor") {
        runtime::send(device, "newTextureWithDescriptor:", &[entry])
    } else {
        return entry;
    };
    all[index] = made;
    keep_entries(state, &all);
    counted::release(made);
    made
}

fn set_up(this: Id, device: Id, resources: &[Id]) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    property_set_object(this, "device", device);
    keep_entries(this, resources);
    property_set(this, "readCount", 1);
    this
}

extern "C" fn init_with_size(this: Id, _: Sel, device: Id, size: usize) -> Id {
    set_up(this, device, &[collections::number_unsigned(size as u64)])
}

extern "C" fn init_with_texture_descriptor(this: Id, _: Sel, device: Id, descriptor: Id) -> Id {
    set_up(this, device, &[descriptor])
}

extern "C" fn init_with_list(this: Id, _: Sel, device: Id, list: Id) -> Id {
    set_up(this, device, &entries(list))
}

extern "C" fn init_with_resource(this: Id, _: Sel, resource: Id) -> Id {
    let device = runtime::send(resource, "device", &[]);
    set_up(this, device, &[resource])
}

extern "C" fn init_with_resources(this: Id, _: Sel, resources: Id) -> Id {
    let all = collections::array_items(resources);
    let device = all.first().map_or(0, |&first| runtime::send(first, "device", &[]));
    set_up(this, device, &all)
}

extern "C" fn first_resource(this: Id, _: Sel) -> Id {
    materialize(this, 0)
}

extern "C" fn resource_at(this: Id, _: Sel, index: usize, allocate: u8) -> Id {
    if allocate != 0 {
        return materialize(this, index);
    }
    let entry = entries(this).get(index).copied().unwrap_or(0);
    let made = entry != 0
        && ["MTLBuffer", "MTLTexture"]
            .iter()
            .any(|name| runtime::is_kind_of(entry, runtime::class_named(name)));
    if made {
        entry
    } else {
        0
    }
}

extern "C" fn buffer_size_at(this: Id, _: Sel, index: usize) -> usize {
    let Some(&entry) = entries(this).get(index) else {
        return 0;
    };
    if runtime::is_kind_of(entry, runtime::class_named("NSNumber")) {
        collections::number_as_i64(entry).max(0) as usize
    } else if runtime::is_kind_of(entry, runtime::class_named("MTLBuffer")) {
        runtime::send(entry, "length", &[])
    } else {
        0
    }
}

/// `MPSStateResourceType`: 0 none, 1 buffer, 2 texture.
extern "C" fn resource_type_at(this: Id, _: Sel, index: usize) -> usize {
    entries(this).get(index).map_or(0, |&entry| kind_of(entry))
}

extern "C" fn resource_count(this: Id, _: Sel) -> usize {
    entries(this).len()
}

extern "C" fn resource_size(this: Id, _: Sel) -> usize {
    (0..entries(this).len())
        .map(|index| {
            let size = buffer_size_at(this, 0, index);
            if size > 0 {
                return size;
            }
            let texture = materialize(this, index);
            runtime::send(texture, "allocatedSize", &[])
        })
        .sum()
}

extern "C" fn read_count(this: Id, _: Sel) -> usize {
    whole(this, "readCount", 1)
}

extern "C" fn set_read_count(this: Id, _: Sel, count: usize) {
    property_set(this, "readCount", count as u64);
}

extern "C" fn label(this: Id, _: Sel) -> Id {
    property_get(this, "label").unwrap_or(0) as Id
}

extern "C" fn set_label(this: Id, _: Sel, text: Id) {
    property_set_object(this, "label", text);
}

extern "C" fn is_temporary(this: Id, _: Sel) -> bool {
    whole(this, "temporary", 0) != 0
}

extern "C" fn synchronize(_: Id, _: Sel, _command_buffer: Id) {}

fn temporary(command_buffer: Id, resources: &[Id]) -> Id {
    let state = set_up(fresh("MPSState"), device_of(command_buffer), resources);
    property_set(state, "temporary", 1);
    counted::autorelease(state)
}

extern "C" fn temporary_empty(_: Class, _: Sel, command_buffer: Id) -> Id {
    temporary(command_buffer, &[])
}

extern "C" fn temporary_with_size(_: Class, _: Sel, command_buffer: Id, size: usize) -> Id {
    temporary(command_buffer, &[collections::number_unsigned(size as u64)])
}

extern "C" fn temporary_with_texture(_: Class, _: Sel, command_buffer: Id, descriptor: Id) -> Id {
    temporary(command_buffer, &[descriptor])
}

extern "C" fn temporary_with_list(_: Class, _: Sel, command_buffer: Id, list: Id) -> Id {
    temporary(command_buffer, &entries(list))
}

fn register_command_buffer() {
    let buffer = kernel_class("MPSCommandBuffer", "NSObject", &[]);
    runtime::add_protocols(buffer, &[register_empty_protocol("MTLCommandBuffer")]);
    methods(
        buffer,
        &[
            ("initWithCommandBuffer:", init_with_buffer as usize),
            ("commandBuffer", inner as usize),
            ("rootCommandBuffer", inner as usize),
            ("forwardingTargetForSelector:", forwarding_target as usize),
            ("respondsToSelector:", responds as usize),
            ("predicate", predicate as usize),
            ("setPredicate:", set_predicate as usize),
            ("heapProvider", heap_provider as usize),
            ("setHeapProvider:", set_heap_provider as usize),
            ("commitAndContinue", commit_and_continue as usize),
            ("prefetchHeapForWorkloadSize:", ignore_size as usize),
        ],
    );
    class_methods(
        buffer,
        &[
            ("commandBufferWithCommandBuffer:", wrap as usize),
            ("commandBufferFromCommandQueue:", from_queue as usize),
        ],
    );
    let predicate = kernel_class("MPSPredicate", "NSObject", &[]);
    methods(
        predicate,
        &[
            ("initWithBuffer:offset:", init_predicate as usize),
            ("initWithDevice:", init_predicate_on_device as usize),
            ("predicateBuffer", predicate_buffer as usize),
            ("predicateOffset", predicate_offset as usize),
        ],
    );
    class_methods(predicate, &[("predicateWithBuffer:offset:", make_predicate as usize)]);
}

extern "C" fn init_with_buffer(this: Id, _: Sel, command_buffer: Id) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    property_set_object(this, "inner", metal::plain_command_buffer(command_buffer));
    this
}

extern "C" fn wrap(_: Class, _: Sel, command_buffer: Id) -> Id {
    counted::autorelease(init_with_buffer(fresh("MPSCommandBuffer"), 0, command_buffer))
}

extern "C" fn from_queue(class: Class, _: Sel, queue: Id) -> Id {
    wrap(class, 0, runtime::send(queue, "commandBuffer", &[]))
}

extern "C" fn inner(this: Id, _: Sel) -> Id {
    property_get(this, "inner").unwrap_or(0) as Id
}

extern "C" fn forwarding_target(this: Id, _: Sel, _selector: Sel) -> Id {
    inner(this, 0)
}

extern "C" fn responds(this: Id, _: Sel, selector: Sel) -> bool {
    let name = runtime::lock().sel_name(selector);
    let class = runtime::lock().class_of(this);
    runtime::lock().lookup(class, selector).is_some() || runtime::responds(inner(this, 0), &name)
}

extern "C" fn predicate(this: Id, _: Sel) -> Id {
    property_get(this, "predicate").unwrap_or(0) as Id
}

extern "C" fn set_predicate(this: Id, _: Sel, predicate: Id) {
    property_set_object(this, "predicate", predicate);
}

extern "C" fn heap_provider(this: Id, _: Sel) -> Id {
    property_get(this, "heapProvider").unwrap_or(0) as Id
}

extern "C" fn set_heap_provider(this: Id, _: Sel, provider: Id) {
    property_set_object(this, "heapProvider", provider);
}

/// Commits what is recorded and goes on with a new buffer of the same queue.
extern "C" fn commit_and_continue(this: Id, _: Sel) {
    let old = inner(this, 0);
    let queue = runtime::send(old, "commandQueue", &[]);
    let next = runtime::send(queue, "commandBuffer", &[]);
    runtime::send(old, "commit", &[]);
    property_set_object(this, "inner", next);
}

extern "C" fn ignore_size(_: Id, _: Sel, _size: usize) {}

fn set_up_predicate(this: Id, buffer: Id, offset: usize) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    property_set_object(this, "predicateBuffer", buffer);
    property_set(this, "predicateOffset", offset as u64);
    this
}

extern "C" fn init_predicate(this: Id, _: Sel, buffer: Id, offset: usize) -> Id {
    set_up_predicate(this, buffer, offset)
}

extern "C" fn make_predicate(_: Class, _: Sel, buffer: Id, offset: usize) -> Id {
    counted::autorelease(set_up_predicate(fresh("MPSPredicate"), buffer, offset))
}

/// A predicate of its own starts with 1, so work runs until the game writes 0.
extern "C" fn init_predicate_on_device(this: Id, _: Sel, device: Id) -> Id {
    let one = 1u32.to_le_bytes();
    let buffer = runtime::send(
        device,
        "newBufferWithBytes:length:options:",
        &[one.as_ptr() as usize, PREDICATE_BYTES, 0],
    );
    set_up_predicate(this, buffer, 0);
    counted::release(buffer);
    this
}

extern "C" fn predicate_buffer(this: Id, _: Sel) -> Id {
    property_get(this, "predicateBuffer").unwrap_or(0) as Id
}

extern "C" fn predicate_offset(this: Id, _: Sel) -> usize {
    whole(this, "predicateOffset", 0)
}

fn register_unarchiver() {
    let provider = register_empty_protocol("MPSDeviceProvider");
    let unarchiver = kernel_class("MPSKeyedUnarchiver", "NSKeyedUnarchiver", &[]);
    runtime::add_protocols(unarchiver, &[provider]);
    methods(
        unarchiver,
        &[
            ("initForReadingWithData:device:", init_reading as usize),
            ("initForReadingFromData:device:error:", init_reading_from as usize),
            ("mpsMTLDevice", unarchiver_device as usize),
        ],
    );
    class_methods(
        unarchiver,
        &[
            ("unarchiveObjectWithData:device:", unarchive as usize),
            ("unarchiveTopLevelObjectWithData:device:error:", unarchive_top as usize),
            (
                "unarchivedObjectOfClass:fromData:device:error:",
                unarchive_of_class as usize,
            ),
            (
                "unarchivedObjectOfClasses:fromData:device:error:",
                unarchive_of_classes as usize,
            ),
            ("unarchiveObjectWithFile:device:", unarchive_file as usize),
            (
                "unarchiveTopLevelObjectWithFile:device:error:",
                unarchive_top_file as usize,
            ),
        ],
    );
}

extern "C" fn init_reading(this: Id, _: Sel, data: Id, device: Id) -> Id {
    init_reading_from(this, 0, data, device, std::ptr::null_mut())
}

extern "C" fn init_reading_from(this: Id, _: Sel, data: Id, device: Id, error: *mut Id) -> Id {
    let made = runtime::send(this, "initForReadingFromData:error:", &[data, error as usize]);
    if made != 0 {
        property_set_object(made, "device", device);
        runtime::send(made, "setRequiresSecureCoding:", &[0]);
    }
    made
}

extern "C" fn unarchiver_device(this: Id, _: Sel) -> Id {
    property_get(this, "device").unwrap_or(0) as Id
}

/// The archive's root object, decoded for `device`.
fn root_of(class: Class, data: Id, device: Id, error: *mut Id) -> Id {
    let unarchiver = init_reading_from(runtime::send(class, "alloc", &[]), 0, data, device, error);
    if unarchiver == 0 {
        return 0;
    }
    let key = crate::apple::core_data::string::make("root");
    let object = runtime::send(unarchiver, "decodeObjectForKey:", &[key]);
    counted::release(key);
    runtime::send(unarchiver, "finishDecoding", &[]);
    counted::release(unarchiver);
    object
}

extern "C" fn unarchive(class: Class, _: Sel, data: Id, device: Id) -> Id {
    root_of(class, data, device, std::ptr::null_mut())
}

extern "C" fn unarchive_top(class: Class, _: Sel, data: Id, device: Id, error: *mut Id) -> Id {
    root_of(class, data, device, error)
}

extern "C" fn unarchive_of_class(class: Class, _: Sel, wanted: Class, data: Id, device: Id, error: *mut Id) -> Id {
    let object = root_of(class, data, device, error);
    if object != 0 && runtime::is_kind_of(object, wanted) {
        object
    } else {
        0
    }
}

extern "C" fn unarchive_of_classes(class: Class, _: Sel, wanted: Id, data: Id, device: Id, error: *mut Id) -> Id {
    let object = root_of(class, data, device, error);
    let classes = collections::array_items(runtime::send(wanted, "allObjects", &[]));
    if object != 0 && classes.iter().any(|&class| runtime::is_kind_of(object, class)) {
        object
    } else {
        0
    }
}

fn file_data(path: Id) -> Id {
    let class = runtime::class_named("NSData");
    runtime::send(class, "dataWithContentsOfFile:", &[path])
}

extern "C" fn unarchive_file(class: Class, _: Sel, path: Id, device: Id) -> Id {
    let data = file_data(path);
    if data == 0 || data::bytes(data).is_empty() {
        return 0;
    }
    root_of(class, data, device, std::ptr::null_mut())
}

extern "C" fn unarchive_top_file(class: Class, _: Sel, path: Id, device: Id, error: *mut Id) -> Id {
    root_of(class, file_data(path), device, error)
}

fn register_functions(registry: &mut Registry) {
    registry.function("MPSSupportsMTLDevice", supports_device as usize);
    registry.function("MPSGetPreferredDevice", preferred_device as usize);
    registry.function("MPSHintTemporaryMemoryHighWaterMark", memory_hint as usize);
    registry.function("MPSSetHeapCacheDuration", cache_hint as usize);
    registry.function("MPSStateBatchIncrementReadCount", state_batch_count as usize);
    registry.function("MPSStateBatchSynchronize", state_batch_synchronize as usize);
    registry.function("MPSStateBatchResourceSize", state_batch_size as usize);
}

/// Every kernel here runs on any device, its work being done by the processor.
extern "C" fn supports_device(device: Id) -> bool {
    device != 0
}

extern "C" fn preferred_device(_options: usize) -> Id {
    counted::retain(metal::system_default_device())
}

/// Both only tune how Apple keeps scratch memory, which is not kept here.
extern "C" fn memory_hint(_command_buffer: Id, _bytes: usize) {}
extern "C" fn cache_hint(_command_buffer: Id, _seconds: f64) {}

extern "C" fn state_batch_count(states: Id, amount: isize) -> usize {
    let mut count = 0;
    for state in collections::array_items(states) {
        let now = whole(state, "readCount", 1).saturating_add_signed(amount);
        property_set(state, "readCount", now as u64);
        count = count.max(now);
    }
    count
}

extern "C" fn state_batch_synchronize(_states: Id, _command_buffer: Id) {}

extern "C" fn state_batch_size(states: Id) -> usize {
    collections::array_items(states)
        .into_iter()
        .map(|state| resource_size(state, 0))
        .sum()
}
