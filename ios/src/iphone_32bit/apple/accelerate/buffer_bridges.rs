//! The `vImage` calls of 32-bit games that make buffers and pictures.
//!
//! Used by `super::register`. The 64-bit side allocates in its own memory, so what it makes moves into
//! the game's heap here, where the game can `free` it. Uses `super::picture_format`, `super::call` and
//! `crate::apple_system::heap`.
//!
//! Main parts, in order: `hand_over`, which moves pixels to the game, the two allocations, the picture
//! from a buffer, the format questions, the size and `register`.

use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Ret, Uc};

use crate::apple_system::heap;
use crate::iphone_32bit::{alloc, call, free};

use super::super::{object_to_guest, object_to_host, register_all};
use super::call::{by_name, host};
use super::picture_format::{color, Format, HostBuffer};

/// `kvImageNoAllocate`.
const NO_ALLOCATE: u32 = 512;
/// `kvImageMemoryAllocationError`.
const MEMORY_ALLOCATION_ERROR: i32 = -21771;

/// Ends a call that made a buffer: moves freshly made pixels into the game's heap.
///
/// With `kvImageNoAllocate`, or after a failure, the guest buffer keeps the memory it named.
pub(super) fn hand_over(address: u32, made: HostBuffer, flags: u32, status: i64) -> Ret {
    if status != 0 || flags & NO_ALLOCATE != 0 {
        if status >= 0 {
            let data = mem().read_u32(address);
            made.write(address, data);
        }
        return Ret::U32(status as u32);
    }
    let length = (made.row_bytes * made.height).max(1);
    let guest = u32::try_from(length).map_or(0, alloc);
    if guest != 0 {
        let pixels = unsafe { std::slice::from_raw_parts(made.data as *const u8, length as usize) };
        mem().write_bytes(guest, pixels);
    }
    heap::free(made.data as *mut libc::c_void);
    if guest == 0 {
        return Ret::U32(MEMORY_ALLOCATION_ERROR as u32);
    }
    made.write(address, guest);
    Ret::U32(0)
}

/// `vImageBuffer_Init(buffer, height, width, pixel_bits, flags)`.
fn init(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Init = unsafe extern "C" fn(*mut HostBuffer, u64, u64, u32, u32) -> i64;
    let init = host!(uc, name, Init);
    let (address, height, width, bits, flags) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
    let mut buffer = HostBuffer::read(address);
    let target = if address == 0 {
        std::ptr::null_mut()
    } else {
        &raw mut buffer
    };
    let status = unsafe { init(target, u64::from(height), u64::from(width), bits, flags) };
    if address == 0 {
        return Ret::U32(status as u32);
    }
    hand_over(address, buffer, flags, status)
}

/// `vImageBuffer_InitWithCGImage(buffer, format, background, image, flags)`.
fn init_with_image(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Init = unsafe extern "C" fn(*mut HostBuffer, u64, u64, usize, u32) -> i64;
    let init = host!(uc, name, Init);
    let (address, format_address, background) = (args.u32(), args.u32(), args.u32());
    let (image, flags) = (object_to_host(args.u32()), args.u32());
    let mut buffer = HostBuffer::read(address);
    let target = if address == 0 {
        std::ptr::null_mut()
    } else {
        &raw mut buffer
    };
    let mut format = Format::read(format_address);
    let mut kept = Vec::new();
    let under = color(background, &mut kept);
    let status = unsafe { init(target, Format::address(&mut format), under, image, flags) };
    if let (Some(format), true) = (&format, status >= 0) {
        format.write_back(format_address);
    }
    if address == 0 {
        return Ret::U32(status as u32);
    }
    hand_over(address, buffer, flags, status)
}

/// `vImageCreateCGImageFromBuffer(buffer, format, callback, user_data, flags, error)`.
///
/// The picture always takes a copy. When the game gave its memory away, that memory is released at
/// once: through its callback, or with `free`.
fn picture_from_buffer(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Create = unsafe extern "C" fn(*const HostBuffer, u64, usize, usize, u32, *mut i64) -> usize;
    let create = host!(uc, name, Create);
    let (address, format_address, callback) = (args.u32(), args.u32(), args.u32());
    let (user_data, flags, error) = (args.u32(), args.u32(), args.u32());
    let buffer = HostBuffer::read(address);
    let source = if address == 0 {
        std::ptr::null()
    } else {
        &raw const buffer
    };
    let data = if address == 0 { 0 } else { mem().read_u32(address) };
    let mut format = Format::read(format_address);
    let mut status = 0i64;
    let picture = unsafe {
        create(
            source,
            Format::address(&mut format),
            0,
            0,
            flags & !NO_ALLOCATE,
            &mut status,
        )
    };
    if error != 0 {
        mem().write_u32(error, status as u32);
    }
    let picture = object_to_guest(picture);
    if picture != 0 && flags & NO_ALLOCATE != 0 {
        if callback == 0 {
            free(data);
        } else if let Err(fault) = call(uc, callback, &[user_data, data]) {
            crate::log!("32-bit: the release callback of a vImage picture failed: {fault}");
        }
    }
    Ret::U32(picture)
}

/// `vImageCGImageFormat_GetComponentCount(format)`.
fn component_count(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Count = unsafe extern "C" fn(u64) -> u32;
    let count = host!(uc, name, Count);
    let mut format = Format::read(args.u32());
    Ret::U32(unsafe { count(Format::address(&mut format)) })
}

/// `vImageCGImageFormat_IsEqual(first, second)`.
fn formats_equal(uc: &mut Uc, args: &mut Args, name: &str) -> Ret {
    type Equal = unsafe extern "C" fn(u64, u64) -> u8;
    let equal = host!(uc, name, Equal);
    let (mut first, mut second) = (Format::read(args.u32()), Format::read(args.u32()));
    let same = unsafe { equal(Format::address(&mut first), Format::address(&mut second)) };
    Ret::U32(u32::from(same != 0))
}

/// `CGSize vImageBuffer_GetSize(buffer)`: the size comes back through a hidden first pointer.
fn size(_uc: &mut Uc, args: &mut Args, _name: &str) -> Ret {
    let (result, address) = (args.u32(), args.u32());
    if result != 0 {
        let buffer = HostBuffer::read(address);
        mem().write_u32(result, (buffer.width as f32).to_bits());
        mem().write_u32(result + 4, (buffer.height as f32).to_bits());
    }
    Ret::U32(result)
}

/// Registers the buffer and picture calls.
pub(super) fn register() {
    register_all(by_name! {
        "vImageBuffer_Init" => init,
        "vImageBuffer_InitWithCGImage" => init_with_image,
        "vImageCreateCGImageFromBuffer" => picture_from_buffer,
        "vImageCGImageFormat_GetComponentCount" => component_count,
        "vImageCGImageFormat_IsEqual" => formats_equal,
        "vImageBuffer_GetSize" => size,
    });
}
