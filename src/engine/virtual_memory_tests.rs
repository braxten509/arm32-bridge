//! Unit tests for `VirtualMemoryArena` (`MAP_FIXED`, shared-fd aliasing, partial `munmap`, `mremap`).
//!
//! Included as a `#[cfg(test)]` submodule of `super` (`crate::engine::virtual_memory`). Uses
//! `libc::memfd_create` and a private host reservation to exercise real Linux page-table aliasing.
//!
//! Main parts, in order: `TestSpace` RAII host reservation, shared-memfd aliasing test,
//! protection/remapping boundary test, and gap-straddling allocation test.

use super::*;

struct TestSpace {
    memory: GuestMem,
    size: usize,
}

impl TestSpace {
    fn new(size: u32) -> Self {
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                size as usize,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        assert_ne!(base, libc::MAP_FAILED);
        Self {
            memory: GuestMem::from_raw_for_test(base as *mut u8),
            size: size as usize,
        }
    }
}

impl Drop for TestSpace {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.memory.host(0).cast(), self.size);
        }
    }
}

#[test]
fn shared_memfd_aliases_inside_prot_none_reservation_share_writes() {
    let space = TestSpace::new(0x0040_0000);
    let mut arena = VirtualMemoryArena::new(0x0001_0000, 0x0040_0000);
    let descriptor = unsafe { libc::memfd_create(c"alias_test".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(descriptor >= 0);
    assert_eq!(unsafe { libc::ftruncate(descriptor, 0x10000) }, 0);

    let reserved = arena
        .map_region(
            space.memory,
            0,
            0x0010_0000,
            0,
            PROT_ALLOWED_MASK,
            libc::MAP_PRIVATE as u32 | libc::MAP_ANONYMOUS as u32,
            -1,
            0,
        )
        .expect("reserve PROT_NONE arena");
    assert!(!arena.is_accessible(reserved.address, u64::from(reserved.address) + 0x1000));

    let first_alias = reserved.address + 0x0001_0000;
    let second_alias = reserved.address + 0x0004_0000;
    let read_write = PROT_READ_BIT | PROT_WRITE_BIT;
    let fixed_shared = libc::MAP_FIXED as u32 | libc::MAP_SHARED as u32;
    arena
        .map_region(
            space.memory,
            first_alias,
            0x10000,
            read_write,
            PROT_ALLOWED_MASK,
            fixed_shared,
            descriptor,
            0,
        )
        .expect("map first mirror");
    arena
        .map_region(
            space.memory,
            second_alias,
            0x10000,
            read_write,
            PROT_ALLOWED_MASK,
            fixed_shared,
            descriptor,
            0,
        )
        .expect("map second mirror");

    space.memory.write_u32(first_alias + 0x124, 0xDEAD_BEEF);
    assert_eq!(space.memory.read_u32(second_alias + 0x124), 0xDEAD_BEEF);
    assert!(arena.is_accessible(first_alias, u64::from(first_alias) + 0x10000));
    assert!(!arena.is_accessible(reserved.address, u64::from(first_alias)));

    let step = host_page_size();
    arena
        .unmap_region(space.memory, first_alias + step, step * 2)
        .expect("partial unmap");
    assert!(arena.is_accessible(first_alias, u64::from(first_alias) + u64::from(step)));
    assert!(!arena.is_accessible(first_alias + step, u64::from(first_alias) + u64::from(step) * 3));
    assert!(arena.is_accessible(first_alias + step * 3, u64::from(first_alias) + 0x10000));
    assert_eq!(space.memory.read_u32(second_alias + 0x124), 0xDEAD_BEEF);

    unsafe { libc::close(descriptor) };
}

#[test]
fn protect_remap_max_protection_and_straddling_gap_work() {
    let space = TestSpace::new(0x0020_0000);
    let mut arena = VirtualMemoryArena::new(0x0001_0000, 0x0020_0000);
    let step = host_page_size();
    let read_write = PROT_READ_BIT | PROT_WRITE_BIT;
    let anonymous_private = libc::MAP_PRIVATE as u32 | libc::MAP_ANONYMOUS as u32;

    let first = arena
        .map_region(
            space.memory,
            0,
            step * 4,
            read_write,
            PROT_ALLOWED_MASK,
            anonymous_private,
            -1,
            0,
        )
        .expect("initial map");
    space.memory.write_u32(first.address, 0x1234_5678);
    assert_eq!(
        arena.map_region(
            space.memory,
            first.address,
            step,
            read_write,
            PROT_ALLOWED_MASK,
            anonymous_private | MAP_FIXED_NOREPLACE,
            -1,
            0
        ),
        Err(libc::EEXIST)
    );

    let invalidated = arena
        .protect_region(space.memory, first.address + step, step, PROT_READ_BIT | PROT_EXEC_BIT)
        .expect("partial mprotect");
    assert!(invalidated);
    assert!(arena.is_executable(first.address + step));
    assert!(!arena.is_executable(first.address));

    let moved = arena
        .remap_region(space.memory, first.address, step * 4, step * 6, MREMAP_MAYMOVE, 0)
        .expect("mremap grow");
    assert_eq!(space.memory.read_u32(moved.address), 0x1234_5678);
    assert!(arena.is_executable(moved.address + step));
    assert!(!arena.is_executable(moved.address));

    let read_only = arena
        .map_region(
            space.memory,
            0,
            step,
            PROT_READ_BIT,
            PROT_READ_BIT,
            anonymous_private,
            -1,
            0,
        )
        .expect("read-only cap map");
    assert_eq!(
        arena.protect_region(space.memory, read_only.address, step, read_write),
        Err(libc::EACCES)
    );
    assert_eq!(
        arena.advise_region(space.memory, read_only.address, step, 99999),
        Err(libc::EINVAL)
    );
}

#[test]
fn internal_aliased_region_shares_pages_and_blocks_guest_mutations() {
    let space = TestSpace::new(0x0020_0000);
    let mut arena = VirtualMemoryArena::new(0x0001_0000, 0x0020_0000);
    let step = host_page_size();
    let region = arena
        .reserve_internal_aliased(space.memory, step * 2, step)
        .expect("reserve aliased region");

    unsafe {
        *(region.host_alias as *mut u32) = 0xCAFE_BABE;
    }
    assert_eq!(space.memory.read_u32(region.guest_base), 0xCAFE_BABE);

    let read_write = PROT_READ_BIT | PROT_WRITE_BIT;
    let fixed_anonymous = libc::MAP_FIXED as u32 | libc::MAP_PRIVATE as u32 | libc::MAP_ANONYMOUS as u32;
    assert_eq!(
        arena.unmap_region(space.memory, region.guest_base, step),
        Err(libc::ENOMEM)
    );
    assert_eq!(
        arena.protect_region(space.memory, region.guest_base, step, PROT_READ_BIT),
        Err(libc::EACCES)
    );
    assert_eq!(
        arena.map_region(
            space.memory,
            region.guest_base,
            step,
            read_write,
            PROT_ALLOWED_MASK,
            fixed_anonymous,
            -1,
            0,
        ),
        Err(libc::ENOMEM)
    );
    assert_eq!(
        arena.remap_region(space.memory, region.guest_base, step, step * 2, MREMAP_MAYMOVE, 0),
        Err(libc::ENOMEM)
    );
    assert_eq!(
        arena.advise_region(space.memory, region.guest_base, step, libc::MADV_DONTNEED),
        Err(libc::ENOMEM)
    );

    unsafe {
        libc::munmap(region.host_alias as *mut libc::c_void, region.size as usize);
    }
    arena
        .unmap_internal(space.memory, region.guest_base, region.size)
        .expect("internal release");
    assert!(!arena.is_accessible(region.guest_base, u64::from(region.guest_base) + u64::from(step)));
}
