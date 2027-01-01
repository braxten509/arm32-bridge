//! Swift 5 C-runtime ABI stand-ins for 64-bit ARM Apple programs.
//!
//! Used by `crate::apple_objects::register` so iOS 12.2+ games that link against system
//! `libswiftCore.dylib` and `libswift_Concurrency.dylib` can run Swift object, metadata,
//! casting, error, exclusivity, and concurrency calls.
//!
//! Uses `crate::apple_system::heap`, `crate::loader::symbols`, and `rustc_hash`.
//!
//! Main parts, in order: job submodules, ABI layout constants, shared Swift 5 ABI types,
//! registration, guest-allocator helpers, and pointer and metadata helpers.
//!
//! Generic classes, resilient superclasses, key paths, and opaque result types are not
//! handled. Their entry points stay unregistered, so the missing-function trap names them.

mod actors;
mod boxes;
mod cancellation;
mod casting;
mod composite_metadata;
mod concurrency;
mod conformances;
mod continuations;
mod enum_tags;
mod errors;
mod exclusivity;
mod generic_metadata;
mod heap_object;
mod metadata;
mod metadata_layout;
mod references;
mod side_table;
mod tasks;
mod trampolines;
mod type_names;
mod value_witnesses;

use std::sync::atomic::AtomicU64;
use std::sync::{OnceLock, RwLock};

use rustc_hash::FxHashSet as HashSet;

use crate::apple_system::heap;
use crate::loader::symbols::{lookup, Registry};

/// Minimum heap allocation alignment on 64-bit Apple platforms.
pub(super) const MINIMUM_ALIGNMENT: usize = 16;
/// Minimum alignment mask matching `MINIMUM_ALIGNMENT - 1`.
pub(super) const MINIMUM_ALIGNMENT_MASK: usize = MINIMUM_ALIGNMENT - 1;
/// Size in bytes of the 16-byte Swift `HeapObject` header.
pub(super) const HEAP_OBJECT_HEADER_SIZE: usize = std::mem::size_of::<HeapObject>();
/// Pointer size in bytes on 64-bit ARM.
pub(super) const POINTER_SIZE: usize = std::mem::size_of::<usize>();
/// Inline buffer size of an existential container (3 pointer words = 24 bytes).
pub(super) const EXISTENTIAL_INLINE_BUFFER_SIZE: usize = 3 * POINTER_SIZE;
/// Offset in bytes from a `HeapMetadata` address point to its `destroy` function pointer.
pub(super) const HEAP_METADATA_DESTROY_OFFSET: isize = -16;
/// Offset in bytes from any `Metadata` address point to its `ValueWitnessTable` pointer.
pub(super) const METADATA_VALUE_WITNESS_OFFSET: isize = -8;
/// Offset of the superclass pointer inside class metadata.
pub(super) const CLASS_SUPERCLASS_OFFSET: usize = 8;
/// Offset of the `data` field inside a Darwin 64-bit class metadata / `ClassObject`.
pub(super) const CLASS_DATA_OFFSET: usize = 32;
/// Offset of the 32-bit `ClassFlags` inside Swift class metadata.
pub(super) const CLASS_FLAGS_OFFSET: usize = 40;
/// Offset of the 32-bit instance size inside Swift class metadata.
pub(super) const CLASS_INSTANCE_SIZE_OFFSET: usize = 48;
/// Offset of the 16-bit instance alignment mask inside Swift class metadata.
pub(super) const CLASS_INSTANCE_ALIGN_OFFSET: usize = 52;
/// Offset of the nominal type descriptor pointer inside Swift class metadata.
pub(super) const CLASS_DESCRIPTOR_OFFSET: usize = 64;
/// Offset of the nominal type descriptor pointer inside struct and enum metadata.
pub(super) const VALUE_DESCRIPTOR_OFFSET: usize = 8;
/// `ClassFlags::UsesSwiftRefcounting`.
const CLASS_USES_SWIFT_REFCOUNTING: u32 = 0x2;
/// Low two bits of `ClassMetadata.data` set on Swift classes (bit 0 pre-stable, bit 1 Swift 5).
const SWIFT_CLASS_DATA_BITS: usize = 3;
/// Largest metadata kind value; values above this are class metaclass pointers.
pub(super) const MAXIMUM_NON_CLASS_METADATA_KIND: usize = 0x7FF;
/// Lowest plausible user-space pointer address after stripping top-byte tags.
const MINIMUM_PLAUSIBLE_ADDRESS: usize = 0x1000;
/// Mask removing the top byte of an ARM64 pointer.
const ADDRESS_TAG_MASK: usize = 0x00ff_ffff_ffff_ffff;
/// Top-byte bit count used to test the sign of user-space canonical addresses.
const TOP_BYTE_TAG_BITS: u32 = 8;
/// Low bit of an indirectable relative pointer: the target holds the real address.
const RELATIVE_INDIRECT_BIT: i32 = 1;

/// Darwin ARM64 Objective-C tagged pointer flag (bit 63).
pub(super) const TAGGED_POINTER_BIT: usize = 1usize << 63;
/// Darwin ARM64 Swift `BridgeObject` Objective-C flag (bit 62).
pub(super) const BRIDGE_OBJECT_OBJC_BIT: usize = 1usize << 62;
/// Mask extracting the raw aligned object pointer from a non-tagged Swift `BridgeObject`.
pub(super) const BRIDGE_OBJECT_POINTER_MASK: usize = 0x00ff_ffff_ffff_fff8;

/// Swift 5 metadata kind constants (`include/swift/ABI/MetadataKind.def`).
pub(super) const METADATA_KIND_STRUCT: usize = 0x200;
pub(super) const METADATA_KIND_ENUM: usize = 0x201;
pub(super) const METADATA_KIND_OPTIONAL: usize = 0x202;
pub(super) const METADATA_KIND_FOREIGN_CLASS: usize = 0x203;
pub(super) const METADATA_KIND_OPAQUE: usize = 0x300;
pub(super) const METADATA_KIND_TUPLE: usize = 0x301;
pub(super) const METADATA_KIND_FUNCTION: usize = 0x302;
pub(super) const METADATA_KIND_EXISTENTIAL: usize = 0x303;
pub(super) const METADATA_KIND_METATYPE: usize = 0x304;
pub(super) const METADATA_KIND_OBJC_CLASS_WRAPPER: usize = 0x305;
pub(super) const METADATA_KIND_EXISTENTIAL_METATYPE: usize = 0x306;
pub(super) const METADATA_KIND_HEAP_LOCAL_VARIABLE: usize = 0x400;
pub(super) const METADATA_KIND_ERROR_OBJECT: usize = 0x501;

/// Value witness flags (`include/swift/ABI/MetadataValues.h`).
pub(super) const VWT_ALIGNMENT_MASK: u32 = 0x0000_00FF;
pub(super) const VWT_IS_NON_POD: u32 = 0x0001_0000;
pub(super) const VWT_IS_NON_INLINE: u32 = 0x0002_0000;
pub(super) const VWT_IS_NON_BITWISE_TAKABLE: u32 = 0x0010_0000;
pub(super) const VWT_HAS_ENUM_WITNESSES: u32 = 0x0020_0000;

/// Metadata state value for completely initialized metadata.
pub(super) const METADATA_STATE_COMPLETE: usize = 0;

/// Exact 16-byte Swift 5 ARM64 `HeapObject` header.
#[repr(C)]
pub struct HeapObject {
    pub metadata: *const HeapMetadata,
    pub ref_counts: AtomicU64,
}

/// Address-point view of Swift `HeapMetadata`; `destroy` sits at `-16` and VWT at `-8`.
#[repr(C)]
pub struct HeapMetadata {
    pub kind: usize,
}

/// Address-point view of any Swift `Metadata`; its `ValueWitnessTable` pointer sits at `-8`.
#[repr(C)]
pub struct Metadata {
    pub kind: usize,
}

/// Swift 5 `ValueWitnessTable` layout (88 bytes on 64-bit targets).
#[repr(C)]
pub struct ValueWitnessTable {
    pub initialize_buffer_with_copy_of_buffer: extern "C" fn(*mut u8, *mut u8, *const Metadata) -> *mut u8,
    pub destroy: extern "C" fn(*mut u8, *const Metadata),
    pub initialize_with_copy: extern "C" fn(*mut u8, *mut u8, *const Metadata) -> *mut u8,
    pub assign_with_copy: extern "C" fn(*mut u8, *mut u8, *const Metadata) -> *mut u8,
    pub initialize_with_take: extern "C" fn(*mut u8, *mut u8, *const Metadata) -> *mut u8,
    pub assign_with_take: extern "C" fn(*mut u8, *mut u8, *const Metadata) -> *mut u8,
    pub get_enum_tag_single_payload: extern "C" fn(*const u8, u32, *const Metadata) -> u32,
    pub store_enum_tag_single_payload: extern "C" fn(*mut u8, u32, u32, *const Metadata),
    pub size: usize,
    pub stride: usize,
    pub flags: u32,
    pub extra_inhabitant_count: u32,
}

/// Swift `TypeLayout`: the data half of a value witness table, starting at its `size`.
///
/// The layout initializers receive pointers to this, not to the whole table.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TypeLayout {
    pub size: usize,
    pub stride: usize,
    pub flags: u32,
    pub extra_inhabitant_count: u32,
}

/// Two-register return pair for `swift_allocBox` and `swift_makeBoxUnique` (`x0`, `x1`).
#[repr(C)]
pub struct BoxPair {
    pub object: *mut HeapObject,
    pub buffer: *mut u8,
}

/// Two-register return pair for Swift metadata queries taking a `MetadataRequest` (`x0`, `x1`).
#[repr(C)]
pub struct MetadataResponse {
    pub value: *const Metadata,
    pub state: usize,
}

impl MetadataResponse {
    /// A finished piece of metadata.
    pub(super) fn complete(value: *const Metadata) -> Self {
        MetadataResponse {
            value,
            state: METADATA_STATE_COMPLETE,
        }
    }
}

/// Two-register return pair for `swift_getTypeName` (`x0`, `x1`).
#[repr(C)]
pub struct TypeNamePair {
    pub data: *const u8,
    pub length: usize,
}

/// Registered Swift class metadata addresses that may lack Darwin's `data` bit flags.
static SWIFT_CLASS_METADATA: OnceLock<RwLock<HashSet<usize>>> = OnceLock::new();

/// Releases any fallback serial executor queue tied to `object` when it is destroyed.
pub(crate) fn forget_executor_queue(object: usize) {
    actors::forget_executor_queue(object);
}

/// Registers every Swift 5 C-runtime ABI symbol implemented across the runtime submodules.
pub fn register(registry: &mut Registry) {
    heap_object::register(registry);
    boxes::register(registry);
    references::register(registry);
    metadata::register(registry);
    generic_metadata::register(registry);
    metadata_layout::register(registry);
    type_names::register(registry);
    composite_metadata::register(registry);
    enum_tags::register(registry);
    casting::register(registry);
    conformances::register(registry);
    errors::register(registry);
    exclusivity::register(registry);
    concurrency::register(registry);
    tasks::register(registry);
    cancellation::register(registry);
    continuations::register(registry);
    actors::register(registry);
}

/// Allocates `size` bytes from the game heap honoring Swift's `align_mask` (`alignment - 1`).
pub(super) fn guest_allocate(size: usize, align_mask: usize) -> *mut u8 {
    let request_size = size.max(1);
    if align_mask == usize::MAX || align_mask < MINIMUM_ALIGNMENT {
        return heap::malloc(request_size) as *mut u8;
    }
    let alignment = align_mask.saturating_add(1).next_power_of_two().max(POINTER_SIZE);
    let mut output: *mut libc::c_void = std::ptr::null_mut();
    let status = match lookup("posix_memalign") {
        Some((address, _)) => {
            let memalign: extern "C" fn(*mut *mut libc::c_void, usize, usize) -> i32 =
                unsafe { std::mem::transmute(address) };
            memalign(&mut output, alignment, request_size)
        }
        None => unsafe { libc::posix_memalign(&mut output, alignment, request_size) },
    };
    if status == 0 {
        output as *mut u8
    } else {
        std::ptr::null_mut()
    }
}

/// Allocates and zero-initializes `size` bytes from the game heap with `align_mask`.
pub(super) fn guest_allocate_zeroed(size: usize, align_mask: usize) -> *mut u8 {
    let block = guest_allocate(size, align_mask);
    if !block.is_null() && size > 0 {
        unsafe { std::ptr::write_bytes(block, 0, size) };
    }
    block
}

/// Frees a block returned by `guest_allocate` or `heap::malloc`.
pub(super) fn guest_deallocate(pointer: *mut u8) {
    if !pointer.is_null() {
        heap::free(pointer as *mut libc::c_void);
    }
}

/// Records `metadata_address` as known native Swift class metadata.
pub(super) fn mark_swift_class_metadata(metadata_address: usize) {
    if metadata_address == 0 || is_marked_swift_class(metadata_address) {
        return;
    }
    swift_class_metadata_set()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(metadata_address);
}

/// Reports whether `address` is a plausible user-space aligned pointer.
#[inline]
pub(super) fn is_plausible_pointer(address: usize) -> bool {
    let untagged = address & ADDRESS_TAG_MASK;
    untagged >= MINIMUM_PLAUSIBLE_ADDRESS
        && untagged & (POINTER_SIZE - 1) == 0
        && ((untagged << TOP_BYTE_TAG_BITS) as isize) >= 0
}

/// Reports whether `address` is a value packed into a pointer, with nothing to dereference.
///
/// Android heap pointers also set bit 63 in their top byte, so a set bit 63 only means a
/// packed value when the rest is not a usable address.
#[inline]
pub(super) fn is_tagged_value(address: usize) -> bool {
    address & TAGGED_POINTER_BIT != 0 && !is_plausible_pointer(address)
}

/// Reports whether `metadata_address` describes a native Swift heap/class metadata rather than pure ObjC.
#[inline]
pub(super) fn is_swift_metadata(metadata_address: usize) -> bool {
    if !is_plausible_pointer(metadata_address) {
        return false;
    }
    let first_word = unsafe { *(metadata_address as *const usize) };
    if first_word <= MAXIMUM_NON_CLASS_METADATA_KIND {
        return true;
    }
    let data = unsafe { *((metadata_address + CLASS_DATA_OFFSET) as *const usize) };
    data & SWIFT_CLASS_DATA_BITS != 0 || is_marked_swift_class(metadata_address)
}

/// Reports whether `object_address` points to an object counted by Swift's own header.
///
/// Swift classes that inherit from an Objective-C class carry no Swift reference count,
/// so they are not native even though their metadata is Swift's.
#[inline]
pub(super) fn is_native_swift_object(object_address: usize) -> bool {
    if object_address == 0 || is_tagged_value(object_address) || !is_plausible_pointer(object_address) {
        return false;
    }
    let metadata_address = unsafe { *(object_address as *const usize) };
    if !is_swift_metadata(metadata_address) {
        return false;
    }
    if unsafe { *(metadata_address as *const usize) } <= MAXIMUM_NON_CLASS_METADATA_KIND {
        return true;
    }
    let data = unsafe { *((metadata_address + CLASS_DATA_OFFSET) as *const usize) };
    if data & SWIFT_CLASS_DATA_BITS == 0 {
        return true;
    }
    let flags = unsafe { *((metadata_address + CLASS_FLAGS_OFFSET) as *const u32) };
    flags & CLASS_USES_SWIFT_REFCOUNTING != 0
}

/// Reads the `ValueWitnessTable` stored at `metadata - 8`, or null if `metadata` is null.
#[inline]
pub(super) unsafe fn value_witness_table(type_metadata: *const Metadata) -> *const ValueWitnessTable {
    if type_metadata.is_null() {
        return std::ptr::null();
    }
    *((type_metadata as *const u8).offset(METADATA_VALUE_WITNESS_OFFSET) as *const *const ValueWitnessTable)
}

/// Returns the value witness flag bit for values that do not fit an existential's inline buffer.
pub(super) fn non_inline_flag(size: usize, align_mask: usize, is_non_bitwise_takable: bool) -> u32 {
    if size > EXISTENTIAL_INLINE_BUFFER_SIZE || align_mask >= POINTER_SIZE || is_non_bitwise_takable {
        VWT_IS_NON_INLINE
    } else {
        0
    }
}

/// Resolves a Swift 32-bit signed relative pointer located at `field_address`, returning 0 for null.
#[inline]
pub(super) unsafe fn resolve_relative_pointer(field_address: usize) -> usize {
    if field_address == 0 {
        return 0;
    }
    let offset = *(field_address as *const i32);
    if offset == 0 {
        return 0;
    }
    field_address.wrapping_add(offset as isize as usize)
}

/// Resolves a relative pointer whose low bit asks for one extra load through a pointer.
#[inline]
pub(super) unsafe fn resolve_indirectable_pointer(field_address: usize) -> usize {
    let offset = *(field_address as *const i32);
    if offset == 0 {
        return 0;
    }
    let target = field_address.wrapping_add((offset & !RELATIVE_INDIRECT_BIT) as isize as usize);
    if offset & RELATIVE_INDIRECT_BIT != 0 {
        *(target as *const usize)
    } else {
        target
    }
}

/// Rounds `value` up to a multiple of `align_mask + 1`.
#[inline]
pub(super) fn align_up(value: usize, align_mask: usize) -> usize {
    value.saturating_add(align_mask) & !align_mask
}

fn is_marked_swift_class(metadata_address: usize) -> bool {
    swift_class_metadata_set()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(&metadata_address)
}

fn swift_class_metadata_set() -> &'static RwLock<HashSet<usize>> {
    SWIFT_CLASS_METADATA.get_or_init(|| RwLock::new(HashSet::default()))
}
