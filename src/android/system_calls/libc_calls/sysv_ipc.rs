//! Android API 26 System V IPC handlers (`msg*`, `sem*`, `shm*`).
//!
//! Used by `super::handler` to dispatch the 12 System V message-queue, semaphore, and
//! shared-memory calls. Uses `super::{blocking, checked, failed, last_errno, set_errno}` and
//! `crate::engine::runtime`.
//!
//! Translates 32-bit ARM `struct msgbuf` (4-byte `mtype`), `struct msqid_ds` (88 bytes),
//! `struct semid_ds` (64 bytes), and `struct shmid_ds` (84 bytes) to host Linux 64-bit UAPI
//! structs (`ipc64_perm`, `msqid64_ds`, `semid64_ds`, `shmid64_ds`).
//!
//! Main parts, in order: ABI constants and kernel UAPI structs, `handler` dispatch, control-op
//! helpers, and 32-bit guest struct translators.

use super::{blocking, checked, failed, last_errno, set_errno};
use crate::engine::memory::layout;
use crate::engine::runtime::{mem, without_gil, ArgSource, Handler, Ret, Uc};
use crate::handler;

const IPC_RMID: i32 = 0;
const IPC_SET: i32 = 1;
const IPC_STAT: i32 = 2;
const MESSAGE_STAT: i32 = 11;
const SHM_STAT: i32 = 13;
const SEM_GETALL: i32 = 13;
const SEM_SETVAL: i32 = 16;
const SEM_SETALL: i32 = 17;
const SEM_STAT: i32 = 18;
const MAX_MESSAGE_BYTES: usize = 64 * 1024;
const GUEST_MSQID_DS_BYTES: usize = 88;
const GUEST_SEMID_DS_BYTES: usize = 64;
const GUEST_SHMID_DS_BYTES: usize = 84;

/// Linux 64-bit kernel `struct ipc64_perm` (`asm-generic/ipcbuf.h`, 48 bytes on x86_64 and aarch64).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct KernelIpcPerm {
    key: i32,
    uid: u32,
    gid: u32,
    cuid: u32,
    cgid: u32,
    mode: u32,
    sequence: u16,
    padding: u16,
    unused_one: u64,
    unused_two: u64,
}

/// Linux 64-bit kernel `struct msqid64_ds` (`asm-generic/msgbuf.h`, 120 bytes on x86_64 and aarch64).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct KernelMsqidDs {
    permissions: KernelIpcPerm,
    send_time: i64,
    receive_time: i64,
    change_time: i64,
    current_bytes: u64,
    message_count: u64,
    queue_bytes: u64,
    last_sender_pid: i32,
    last_receiver_pid: i32,
    unused_four: u64,
    unused_five: u64,
}

/// Linux 64-bit kernel `struct semid64_ds` (104 bytes on x86_64, 88 bytes on aarch64).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct KernelSemidDs {
    permissions: KernelIpcPerm,
    operation_time: i64,
    #[cfg(target_arch = "x86_64")]
    unused_one: u64,
    change_time: i64,
    #[cfg(target_arch = "x86_64")]
    unused_two: u64,
    semaphore_count: u64,
    unused_three: u64,
    unused_four: u64,
}

/// Linux 64-bit kernel `struct shmid64_ds` (`asm-generic/shmbuf.h`, 112 bytes on x86_64 and aarch64).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct KernelShmidDs {
    permissions: KernelIpcPerm,
    segment_size: usize,
    attach_time: i64,
    detach_time: i64,
    change_time: i64,
    creator_pid: i32,
    last_pid: i32,
    attach_count: u64,
    unused_four: u64,
    unused_five: u64,
}

/// Dispatches all 12 System V IPC calls (`msgget`/`msgsnd`/`msgrcv`/`msgctl`, `sem*`, `shm*`).
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "msgget" => handler!(|uc, args| {
            let (key, flags) = (args.i32(), args.i32());
            checked(uc, unsafe { libc::syscall(libc::SYS_msgget, key, flags) } as i64)
        }),
        "msgsnd" => handler!(|uc, args| {
            let (queue_id, message_address, size, flags) = (args.i32(), args.u32(), args.u32(), args.i32());
            if message_address == 0 {
                return failed(uc, libc::EFAULT);
            }
            if size as usize > MAX_MESSAGE_BYTES {
                return failed(uc, libc::EINVAL);
            }
            if !layout().mapped(message_address, u64::from(message_address) + 4 + u64::from(size)) {
                return failed(uc, libc::EFAULT);
            }
            let message_type = mem().read_u32(message_address) as i32 as libc::c_long;
            let payload = mem().bytes(message_address + 4, size as usize).to_vec();
            let mut host_message = Vec::with_capacity(std::mem::size_of::<libc::c_long>() + payload.len());
            host_message.extend_from_slice(&message_type.to_ne_bytes());
            host_message.extend_from_slice(&payload);
            let pointer = host_message.as_ptr() as usize;
            blocking(
                uc,
                move || unsafe { libc::syscall(libc::SYS_msgsnd, queue_id, pointer, size as usize, flags) } as i64,
            )
        }),
        "msgrcv" => handler!(|uc, args| {
            let (queue_id, message_address, size, wanted_type, flags) =
                (args.i32(), args.u32(), args.u32(), args.i32(), args.i32());
            if message_address == 0 {
                return failed(uc, libc::EFAULT);
            }
            let limit = (size as usize).min(MAX_MESSAGE_BYTES);
            if !layout().mapped(message_address, u64::from(message_address) + 4 + limit as u64) {
                return failed(uc, libc::EFAULT);
            }
            let header_bytes = std::mem::size_of::<libc::c_long>();
            let mut host_message = vec![0u8; header_bytes + limit];
            let pointer = host_message.as_mut_ptr() as usize;
            let (received, error) = without_gil(move || {
                let count = unsafe {
                    libc::syscall(
                        libc::SYS_msgrcv,
                        queue_id,
                        pointer,
                        limit,
                        wanted_type as libc::c_long,
                        flags,
                    )
                };
                (count, last_errno())
            });
            if received < 0 {
                set_errno(uc, error);
                return Ret::U32(u32::MAX);
            }
            let mut type_bytes = [0u8; std::mem::size_of::<libc::c_long>()];
            type_bytes.copy_from_slice(&host_message[..header_bytes]);
            let message_type = libc::c_long::from_ne_bytes(type_bytes) as i32;
            let memory = mem();
            memory.write_u32(message_address, message_type as u32);
            let copy_length = (received as usize).min(limit);
            if copy_length > 0 {
                memory.write_bytes(
                    message_address + 4,
                    &host_message[header_bytes..header_bytes + copy_length],
                );
            }
            Ret::U32(received as u32)
        }),
        "msgctl" => handler!(|uc, args| {
            let (queue_id, command, buffer) = (args.i32(), args.i32(), args.u32());
            handle_message_control(uc, queue_id, command, buffer)
        }),
        "semget" => handler!(|uc, args| {
            let (key, count, flags) = (args.i32(), args.i32(), args.i32());
            checked(uc, unsafe { libc::syscall(libc::SYS_semget, key, count, flags) } as i64)
        }),
        "semop" => handler!(|uc, args| {
            let (semaphore_id, operations, count) = (args.i32(), args.u32(), args.u32());
            if count > 0 && !layout().mapped(operations, u64::from(operations) + u64::from(count) * 6) {
                return failed(uc, libc::EFAULT);
            }
            // `struct sembuf` is 6 bytes (`u16, i16, i16`) on both ARM32 and LP64.
            let pointer = mem().host_or_null(operations) as usize;
            blocking(
                uc,
                move || unsafe { libc::syscall(libc::SYS_semop, semaphore_id, pointer, count as usize) } as i64,
            )
        }),
        "semtimedop" => handler!(|uc, args| {
            let (semaphore_id, operations, count, timeout_address) = (args.i32(), args.u32(), args.u32(), args.u32());
            if count > 0 && !layout().mapped(operations, u64::from(operations) + u64::from(count) * 6) {
                return failed(uc, libc::EFAULT);
            }
            if timeout_address != 0 && !layout().mapped(timeout_address, u64::from(timeout_address) + 8) {
                return failed(uc, libc::EFAULT);
            }
            let pointer = mem().host_or_null(operations) as usize;
            let timeout = (timeout_address != 0).then(|| libc::timespec {
                tv_sec: mem().read_u32(timeout_address) as i32 as libc::time_t,
                tv_nsec: mem().read_u32(timeout_address + 4) as i32 as libc::c_long,
            });
            blocking(uc, move || {
                let timeout_pointer = timeout.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
                let result = unsafe {
                    libc::syscall(
                        libc::SYS_semtimedop,
                        semaphore_id,
                        pointer,
                        count as usize,
                        timeout_pointer,
                    )
                };
                result as i64
            })
        }),
        "semctl" => handler!(|uc, args| {
            let (semaphore_id, semaphore_index, command) = (args.i32(), args.i32(), args.i32());
            handle_semaphore_control(uc, semaphore_id, semaphore_index, command, args)
        }),
        "shmget" => handler!(|uc, args| {
            let (key, size, flags) = (args.i32(), args.u32(), args.i32());
            checked(
                uc,
                unsafe { libc::syscall(libc::SYS_shmget, key, size as usize, flags) } as i64,
            )
        }),
        "shmat" => handler!(|uc, args| {
            let (_segment_id, _address, _flags) = (args.i32(), args.u32(), args.i32());
            // Host 64-bit `shmat` mappings lie outside the 32-bit guest address space.
            failed(uc, libc::ENOSYS)
        }),
        "shmdt" => handler!(|uc, args| {
            let _address = args.u32();
            failed(uc, libc::EINVAL)
        }),
        "shmctl" => handler!(|uc, args| {
            let (segment_id, command, buffer) = (args.i32(), args.i32(), args.u32());
            handle_shared_memory_control(uc, segment_id, command, buffer)
        }),
        _ => None,
    }
}

fn handle_message_control(uc: &Uc, queue_id: i32, command: i32, buffer: u32) -> Ret {
    match command {
        IPC_RMID => {
            checked(
                uc,
                unsafe { libc::syscall(libc::SYS_msgctl, queue_id, command, std::ptr::null_mut::<u8>()) } as i64,
            )
        }
        IPC_STAT | MESSAGE_STAT => {
            if !layout().mapped(buffer, u64::from(buffer) + GUEST_MSQID_DS_BYTES as u64) {
                return failed(uc, libc::EFAULT);
            }
            let mut host = KernelMsqidDs::default();
            let status = unsafe { libc::syscall(libc::SYS_msgctl, queue_id, command, &mut host) };
            if status >= 0 {
                write_guest_msqid_ds(buffer, &host);
            }
            checked(uc, status as i64)
        }
        IPC_SET => {
            if !layout().mapped(buffer, u64::from(buffer) + GUEST_MSQID_DS_BYTES as u64) {
                return failed(uc, libc::EFAULT);
            }
            let mut host = KernelMsqidDs::default();
            read_guest_ipc_perm(buffer, &mut host.permissions);
            host.queue_bytes = u64::from(mem().read_u32(buffer + 68));
            checked(uc, unsafe { libc::syscall(libc::SYS_msgctl, queue_id, command, &host) }
                as i64)
        }
        _ => failed(uc, libc::EINVAL),
    }
}

fn handle_semaphore_control(
    uc: &Uc,
    semaphore_id: i32,
    semaphore_index: i32,
    command: i32,
    args: &mut dyn ArgSource,
) -> Ret {
    match command {
        IPC_RMID => {
            checked(
                uc,
                unsafe { libc::syscall(libc::SYS_semctl, semaphore_id, semaphore_index, command, 0usize) } as i64,
            )
        }
        IPC_STAT | SEM_STAT => {
            let buffer = args.u32();
            if !layout().mapped(buffer, u64::from(buffer) + GUEST_SEMID_DS_BYTES as u64) {
                return failed(uc, libc::EFAULT);
            }
            let mut host = KernelSemidDs::default();
            let status = unsafe {
                libc::syscall(
                    libc::SYS_semctl,
                    semaphore_id,
                    semaphore_index,
                    command,
                    &mut host as *mut KernelSemidDs,
                )
            };
            if status >= 0 {
                write_guest_semid_ds(buffer, &host);
            }
            checked(uc, status as i64)
        }
        IPC_SET => {
            let buffer = args.u32();
            if !layout().mapped(buffer, u64::from(buffer) + GUEST_SEMID_DS_BYTES as u64) {
                return failed(uc, libc::EFAULT);
            }
            let mut host = KernelSemidDs::default();
            read_guest_ipc_perm(buffer, &mut host.permissions);
            checked(uc, unsafe {
                libc::syscall(
                    libc::SYS_semctl,
                    semaphore_id,
                    semaphore_index,
                    command,
                    &host as *const KernelSemidDs,
                )
            } as i64)
        }
        SEM_SETVAL => {
            let value = args.i32();
            checked(
                uc,
                unsafe { libc::syscall(libc::SYS_semctl, semaphore_id, semaphore_index, command, value) } as i64,
            )
        }
        SEM_GETALL | SEM_SETALL => {
            let array = args.u32();
            if array == 0 {
                return failed(uc, libc::EFAULT);
            }
            let mut info = KernelSemidDs::default();
            if unsafe {
                libc::syscall(
                    libc::SYS_semctl,
                    semaphore_id,
                    0,
                    IPC_STAT,
                    &mut info as *mut KernelSemidDs,
                )
            } < 0
            {
                return failed(uc, last_errno());
            }
            let byte_length = info.semaphore_count.saturating_mul(2);
            if byte_length > 0 && !layout().mapped(array, u64::from(array) + byte_length) {
                return failed(uc, libc::EFAULT);
            }
            let host_pointer = mem().host(array);
            checked(
                uc,
                unsafe { libc::syscall(libc::SYS_semctl, semaphore_id, semaphore_index, command, host_pointer) } as i64,
            )
        }
        _ => checked(
            uc,
            unsafe { libc::syscall(libc::SYS_semctl, semaphore_id, semaphore_index, command, 0usize) } as i64,
        ),
    }
}

fn handle_shared_memory_control(uc: &Uc, segment_id: i32, command: i32, buffer: u32) -> Ret {
    match command {
        IPC_RMID => {
            checked(
                uc,
                unsafe { libc::syscall(libc::SYS_shmctl, segment_id, command, std::ptr::null_mut::<u8>()) } as i64,
            )
        }
        IPC_STAT | SHM_STAT => {
            if !layout().mapped(buffer, u64::from(buffer) + GUEST_SHMID_DS_BYTES as u64) {
                return failed(uc, libc::EFAULT);
            }
            let mut host = KernelShmidDs::default();
            let status = unsafe { libc::syscall(libc::SYS_shmctl, segment_id, command, &mut host) };
            if status >= 0 {
                write_guest_shmid_ds(buffer, &host);
            }
            checked(uc, status as i64)
        }
        IPC_SET => {
            if !layout().mapped(buffer, u64::from(buffer) + GUEST_SHMID_DS_BYTES as u64) {
                return failed(uc, libc::EFAULT);
            }
            let mut host = KernelShmidDs::default();
            read_guest_ipc_perm(buffer, &mut host.permissions);
            checked(
                uc,
                unsafe { libc::syscall(libc::SYS_shmctl, segment_id, command, &host) } as i64,
            )
        }
        _ => failed(uc, libc::EINVAL),
    }
}

fn write_guest_ipc_perm(address: u32, permissions: &KernelIpcPerm) {
    let memory = mem();
    memory.write_u32(address, permissions.key as u32);
    memory.write_u32(address + 4, permissions.uid);
    memory.write_u32(address + 8, permissions.gid);
    memory.write_u32(address + 12, permissions.cuid);
    memory.write_u32(address + 16, permissions.cgid);
    memory.write_u32(address + 20, permissions.mode);
    memory.write_u16(address + 24, permissions.sequence);
}

fn read_guest_ipc_perm(address: u32, permissions: &mut KernelIpcPerm) {
    let memory = mem();
    permissions.uid = memory.read_u32(address + 4);
    permissions.gid = memory.read_u32(address + 8);
    permissions.mode = memory.read_u32(address + 20) & 0xFFFF;
}

fn write_split_timestamp(address: u32, timestamp: i64) {
    let memory = mem();
    let bits = timestamp as u64;
    memory.write_u32(address, bits as u32);
    memory.write_u32(address + 4, (bits >> 32) as u32);
}

fn write_guest_msqid_ds(address: u32, host: &KernelMsqidDs) {
    let memory = mem();
    unsafe { std::ptr::write_bytes(memory.host(address), 0, GUEST_MSQID_DS_BYTES) };
    write_guest_ipc_perm(address, &host.permissions);
    write_split_timestamp(address + 36, host.send_time);
    write_split_timestamp(address + 44, host.receive_time);
    write_split_timestamp(address + 52, host.change_time);
    memory.write_u32(address + 60, host.current_bytes as u32);
    memory.write_u32(address + 64, host.message_count as u32);
    memory.write_u32(address + 68, host.queue_bytes as u32);
    memory.write_u32(address + 72, host.last_sender_pid as u32);
    memory.write_u32(address + 76, host.last_receiver_pid as u32);
}

fn write_guest_semid_ds(address: u32, host: &KernelSemidDs) {
    let memory = mem();
    unsafe { std::ptr::write_bytes(memory.host(address), 0, GUEST_SEMID_DS_BYTES) };
    write_guest_ipc_perm(address, &host.permissions);
    write_split_timestamp(address + 36, host.operation_time);
    write_split_timestamp(address + 44, host.change_time);
    memory.write_u32(address + 52, host.semaphore_count as u32);
}

fn write_guest_shmid_ds(address: u32, host: &KernelShmidDs) {
    let memory = mem();
    unsafe { std::ptr::write_bytes(memory.host(address), 0, GUEST_SHMID_DS_BYTES) };
    write_guest_ipc_perm(address, &host.permissions);
    memory.write_u32(address + 36, host.segment_size as u32);
    write_split_timestamp(address + 40, host.attach_time);
    write_split_timestamp(address + 48, host.detach_time);
    write_split_timestamp(address + 56, host.change_time);
    memory.write_u32(address + 64, host.creator_pid as u32);
    memory.write_u32(address + 68, host.last_pid as u32);
    memory.write_u32(address + 72, host.attach_count as u32);
}
