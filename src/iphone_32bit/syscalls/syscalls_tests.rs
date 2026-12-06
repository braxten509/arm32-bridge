//! Unit tests for 32-bit Apple direct system calls, Mach traps, and machine-dependent calls.
//!
//! Used by `cargo test -p arm32-bridge` via `super::syscalls`. Exercises `super::{bsd, files,
//! mach}` directly against a mapped guest memory region to verify Darwin ABI layouts, errno
//! translation, `EFAULT` bounds checks, and BSD `pipe`/`lseek`/`stat64`/`ptrace`/`csops` calls.
//!
//! Main parts, in order: test memory setup helper, BSD file/process/socket syscall tests, and
//! Mach trap / machine call tests.

use std::sync::{Mutex, OnceLock};

use crate::engine::{memory, runtime};

use super::{bsd, files, mach};

const TEST_SIZE: u32 = 0x4000;

fn syscall_test_guard() -> (std::sync::MutexGuard<'static, ()>, u32) {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    static BASE: OnceLock<u32> = OnceLock::new();
    let guard = LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let base = *BASE.get_or_init(|| {
        runtime::init(false);
        let address = runtime::heap().memalign(0x1000, TEST_SIZE);
        assert_ne!(address, 0);
        address
    });
    (guard, base)
}

#[test]
fn pipe_read_write_and_close_work_over_direct_syscalls() {
    let (_guard, base) = syscall_test_guard();
    let (read_descriptor, write_descriptor) = files::dispatch_file_syscall(42, [0; 7])
        .expect("SYS_pipe")
        .expect("pipe succeeds");

    let write_buffer = base + 0x100;
    let read_buffer = base + 0x200;
    runtime::mem().write_bytes(write_buffer, b"hello-darwin");

    let (written, _) = files::dispatch_file_syscall(4, [write_descriptor, write_buffer, 12, 0, 0, 0, 0])
        .expect("SYS_write")
        .expect("write succeeds");
    assert_eq!(written, 12);

    let (read_count, _) = files::dispatch_file_syscall(3, [read_descriptor, read_buffer, 32, 0, 0, 0, 0])
        .expect("SYS_read")
        .expect("read succeeds");
    assert_eq!(read_count, 12);
    assert_eq!(runtime::mem().bytes(read_buffer, 12), b"hello-darwin");

    assert!(files::dispatch_file_syscall(6, [read_descriptor, 0, 0, 0, 0, 0, 0])
        .unwrap()
        .is_ok());
    assert!(files::dispatch_file_syscall(6, [write_descriptor, 0, 0, 0, 0, 0, 0])
        .unwrap()
        .is_ok());
}

#[test]
fn open_lseek_stat64_and_unlink_follow_darwin_layouts() {
    let (_guard, base) = syscall_test_guard();
    let path_string = format!("/tmp/arm32-bridge-darwin-syscall-{}.tmp", std::process::id());
    let path_address = base + 0x400;
    let data_address = base + 0x500;
    let stat_address = base + 0x600;
    let guest_memory = runtime::mem();
    guest_memory.write_bytes(path_address, path_string.as_bytes());
    guest_memory.write_u8(path_address + path_string.len() as u32, 0);
    guest_memory.write_bytes(data_address, b"0123456789abcdef");

    // Darwin flags: O_RDWR (2) | O_CREAT (0x200) | O_TRUNC (0x400).
    let (descriptor, _) = files::dispatch_file_syscall(5, [path_address, 0x602, 0o600, 0, 0, 0, 0])
        .expect("SYS_open")
        .expect("open succeeds");
    files::dispatch_file_syscall(4, [descriptor, data_address, 16, 0, 0, 0, 0])
        .unwrap()
        .expect("write");

    // SYS_lseek (199): 64-bit packed offset (args[1], args[2]), whence in args[3].
    let (offset_low, offset_high) =
        files::dispatch_file_syscall(199, [descriptor, 4, 0, libc::SEEK_SET as u32, 0, 0, 0])
            .expect("SYS_lseek")
            .expect("lseek succeeds");
    assert_eq!((offset_low, offset_high), (4, 0));

    // SYS_fstat64 (339): size lives at offset 60 in Darwin's 108-byte struct stat64.
    files::dispatch_file_syscall(339, [descriptor, stat_address, 0, 0, 0, 0, 0])
        .expect("SYS_fstat64")
        .expect("fstat64 succeeds");
    assert_eq!(guest_memory.read_u64(stat_address + 60), 16);

    files::dispatch_file_syscall(6, [descriptor, 0, 0, 0, 0, 0, 0])
        .unwrap()
        .expect("close");
    files::dispatch_file_syscall(10, [path_address, 0, 0, 0, 0, 0, 0])
        .unwrap()
        .expect("unlink");
}

#[test]
fn unmapped_buffer_returns_efault() {
    let (_guard, _) = syscall_test_guard();
    // Unmapped address 0x0000_1000 must return EFAULT (14), never crash the host.
    let result = files::dispatch_file_syscall(4, [1, 0x1000, 8, 0, 0, 0, 0]).unwrap();
    assert_eq!(result, Err(14));
}

#[test]
fn ptrace_deny_attach_csops_sysctl_and_mach_traps_succeed() {
    let (_guard, base) = syscall_test_guard();
    let guest_memory = runtime::mem();
    // Mach traps: task_self (-28), host_self (-29), timebase_info (-89).
    let info_address = base + 0x800;
    assert_eq!(mach::dispatch_mach_trap(-28, &[0; 16]), Some(0x103));
    assert_eq!(mach::dispatch_mach_trap(-29, &[0; 16]), Some(0x203));
    let mut registers = [0u32; 16];
    registers[0] = info_address;
    assert_eq!(mach::dispatch_mach_trap(-89, &registers), Some(0));
    assert_eq!(guest_memory.read_u32(info_address), 1);
    assert_eq!(guest_memory.read_u32(info_address + 4), 1);

    let status_address = base + 0x820;
    let mib_address = base + 0x840;
    let output_address = base + 0x860;
    let length_address = base + 0x880;
    guest_memory.write_u32(mib_address, 6); // CTL_HW
    guest_memory.write_u32(mib_address + 4, 7); // HW_PAGESIZE
    guest_memory.write_u32(length_address, 4);

    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    assert_eq!(
        bsd::dispatch_bsd_syscall(uc, 26, [31, 0, 0, 0, 0, 0, 0]),
        Some(Ok((0, 0)))
    );
    assert_eq!(
        bsd::dispatch_bsd_syscall(uc, 169, [0, 0, status_address, 4, 0, 0, 0]),
        Some(Ok((0, 0)))
    );
    assert_eq!(guest_memory.read_u32(status_address), 1);
    assert_eq!(
        bsd::dispatch_bsd_syscall(uc, 202, [mib_address, 2, output_address, length_address, 0, 0, 0]),
        Some(Ok((0, 0)))
    );
    assert_eq!(guest_memory.read_u32(output_address), memory::PAGE);
    assert_eq!(
        bsd::dispatch_bsd_syscall(uc, 20, [0; 7]),
        Some(Ok((unsafe { libc::getpid() as u32 }, 0)))
    );
}
