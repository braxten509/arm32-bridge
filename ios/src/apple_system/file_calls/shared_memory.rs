//! In-process System V shared memory (`shmget`, `shmat`, `shmdt`, `shmctl`).
//!
//! Android kernels omit System V IPC shared memory; this table keeps segments inside the process
//! with Apple's flag numbers and `struct shmid_ds` layout so libraries using `shm*` work cleanly.
//!
//! Used by `super::register`. Uses `crate::apple_system::{set_host_errno, user_accounts::MOBILE_ID}`
//! and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: Apple constants and `AppleShmidDs`, in-process segment table, `register`,
//! and the four `shm*` C entry points.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple_system::set_host_errno;
use crate::apple_system::user_accounts::MOBILE_ID;
use crate::loader::symbols::Registry;

const IPC_PRIVATE: i32 = 0;
const IPC_CREAT: i32 = 0o1000;
const IPC_EXCL: i32 = 0o2000;
const IPC_RMID: i32 = 0;
const IPC_SET: i32 = 1;
const IPC_STAT: i32 = 2;
const SHM_FAILED: usize = usize::MAX;

/// Apple's `struct ipc_perm` (64-bit Darwin, 24 bytes: 4+4+4+4+2+2+4).
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct AppleIpcPerm {
    uid: u32,
    gid: u32,
    cuid: u32,
    cgid: u32,
    mode: u16,
    sequence: u16,
    key: i32,
}

/// Apple's `struct shmid_ds` (`struct __shmid_ds_new` under `#pragma pack(4)` in `<sys/shm.h>`).
///
/// Field offsets and sizes on 64-bit Darwin:
/// `shm_perm` 0..24 (24) + `shm_segsz` 24..32 (8) + `shm_lpid` 32..36 (4) + `shm_cpid` 36..40 (4)
/// + `shm_nattch` 40..42 (2) + pack(4) pad 42..44 (2) + `shm_atime` 44..52 (8)
/// + `shm_dtime` 52..60 (8) + `shm_ctime` 60..68 (8) + `shm_internal` 68..76 (8) = 76 bytes.
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct AppleShmidDs {
    permissions: AppleIpcPerm,
    size: usize,
    last_pid: i32,
    creator_pid: i32,
    attachments: u16,
    attach_time: i64,
    detach_time: i64,
    change_time: i64,
    internal: usize,
}

const _: () = assert!(std::mem::size_of::<AppleIpcPerm>() == 24);
const _: () = assert!(std::mem::size_of::<AppleShmidDs>() == 76);

struct Segment {
    key: i32,
    mode: u16,
    size: usize,
    pointer: usize,
    creator_pid: i32,
    last_pid: i32,
    attachments: u16,
    attach_time: i64,
    detach_time: i64,
    change_time: i64,
    marked_removed: bool,
}

struct SharedMemoryTable {
    next_id: i32,
    segments: HashMap<i32, Segment>,
    by_pointer: HashMap<usize, i32>,
}

static TABLE: Mutex<Option<SharedMemoryTable>> = Mutex::new(None);

/// Registers `shmget`, `shmat`, `shmdt`, and `shmctl`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("shmget", shared_memory_get as usize);
    registry.function("shmat", shared_memory_attach as usize);
    registry.function("shmdt", shared_memory_detach as usize);
    registry.function("shmctl", shared_memory_control as usize);
}

fn now_seconds() -> i64 {
    unsafe { libc::time(std::ptr::null_mut()) }
}

fn with_table<T>(work: impl FnOnce(&mut SharedMemoryTable) -> T) -> T {
    let mut guard = TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(|| SharedMemoryTable {
        next_id: 1,
        segments: HashMap::new(),
        by_pointer: HashMap::new(),
    });
    work(table)
}

extern "C" fn shared_memory_get(key: i32, size: usize, flags: i32) -> i32 {
    with_table(|table| {
        if key != IPC_PRIVATE {
            if let Some((&id, existing)) = table
                .segments
                .iter()
                .find(|(_, segment)| segment.key == key && !segment.marked_removed)
            {
                if flags & IPC_CREAT != 0 && flags & IPC_EXCL != 0 {
                    set_host_errno(libc::EEXIST);
                    return -1;
                }
                if size > existing.size {
                    set_host_errno(libc::EINVAL);
                    return -1;
                }
                return id;
            }
            if flags & IPC_CREAT == 0 {
                set_host_errno(libc::ENOENT);
                return -1;
            }
        }
        if size == 0 {
            set_host_errno(libc::EINVAL);
            return -1;
        }
        let pointer = unsafe { libc::calloc(1, size) } as usize;
        if pointer == 0 {
            set_host_errno(libc::ENOMEM);
            return -1;
        }
        let id = table.next_id;
        table.next_id = table.next_id.wrapping_add(1).max(1);
        let pid = unsafe { libc::getpid() };
        table.segments.insert(
            id,
            Segment {
                key,
                mode: (flags & 0o777) as u16,
                size,
                pointer,
                creator_pid: pid,
                last_pid: pid,
                attachments: 0,
                attach_time: 0,
                detach_time: 0,
                change_time: now_seconds(),
                marked_removed: false,
            },
        );
        table.by_pointer.insert(pointer, id);
        id
    })
}

extern "C" fn shared_memory_attach(id: i32, _desired_address: usize, _flags: i32) -> usize {
    with_table(|table| {
        let Some(segment) = table.segments.get_mut(&id) else {
            set_host_errno(libc::EINVAL);
            return SHM_FAILED;
        };
        segment.attachments = segment.attachments.saturating_add(1);
        segment.last_pid = unsafe { libc::getpid() };
        segment.attach_time = now_seconds();
        segment.pointer
    })
}

extern "C" fn shared_memory_detach(address: usize) -> i32 {
    if address == 0 {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    let to_free = with_table(|table| {
        let Some(&id) = table.by_pointer.get(&address) else {
            set_host_errno(libc::EINVAL);
            return Err(());
        };
        let Some(segment) = table.segments.get_mut(&id) else {
            set_host_errno(libc::EINVAL);
            return Err(());
        };
        segment.attachments = segment.attachments.saturating_sub(1);
        segment.last_pid = unsafe { libc::getpid() };
        segment.detach_time = now_seconds();
        if segment.marked_removed && segment.attachments == 0 {
            let removed = table.segments.remove(&id);
            table.by_pointer.remove(&address);
            Ok(removed.map(|entry| entry.pointer))
        } else {
            Ok(None)
        }
    });
    match to_free {
        Ok(Some(pointer)) => {
            unsafe { libc::free(pointer as *mut libc::c_void) };
            0
        }
        Ok(None) => 0,
        Err(()) => -1,
    }
}

unsafe extern "C" fn shared_memory_control(id: i32, command: i32, buffer: *mut AppleShmidDs) -> i32 {
    let to_free = with_table(|table| match command {
        IPC_STAT => {
            if buffer.is_null() {
                set_host_errno(libc::EFAULT);
                return Err(());
            }
            let Some(segment) = table.segments.get(&id) else {
                set_host_errno(libc::EINVAL);
                return Err(());
            };
            std::ptr::write_unaligned(
                buffer,
                AppleShmidDs {
                    permissions: AppleIpcPerm {
                        uid: MOBILE_ID,
                        gid: MOBILE_ID,
                        cuid: MOBILE_ID,
                        cgid: MOBILE_ID,
                        mode: segment.mode,
                        sequence: 0,
                        key: segment.key,
                    },
                    size: segment.size,
                    last_pid: segment.last_pid,
                    creator_pid: segment.creator_pid,
                    attachments: segment.attachments,
                    attach_time: segment.attach_time,
                    detach_time: segment.detach_time,
                    change_time: segment.change_time,
                    internal: 0,
                },
            );
            Ok(None)
        }
        IPC_SET => {
            if buffer.is_null() {
                set_host_errno(libc::EFAULT);
                return Err(());
            }
            let Some(segment) = table.segments.get_mut(&id) else {
                set_host_errno(libc::EINVAL);
                return Err(());
            };
            let incoming = std::ptr::read_unaligned(buffer);
            segment.mode = incoming.permissions.mode & 0o777;
            segment.change_time = now_seconds();
            Ok(None)
        }
        IPC_RMID => {
            let Some(segment) = table.segments.get_mut(&id) else {
                set_host_errno(libc::EINVAL);
                return Err(());
            };
            segment.marked_removed = true;
            segment.change_time = now_seconds();
            if segment.attachments == 0 {
                let pointer = segment.pointer;
                table.segments.remove(&id);
                table.by_pointer.remove(&pointer);
                Ok(Some(pointer))
            } else {
                Ok(None)
            }
        }
        _ => {
            set_host_errno(libc::EINVAL);
            Err(())
        }
    });
    match to_free {
        Ok(Some(pointer)) => {
            libc::free(pointer as *mut libc::c_void);
            0
        }
        Ok(None) => 0,
        Err(()) => -1,
    }
}
