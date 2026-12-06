//! Android API 28 temp-file, timestamp, advisory-lock, directory-scan, system-info, and PTY handlers.
//!
//! Used by `super::handler` to dispatch `mkfifoat`, `mkostemp*`, `mkstemps64`, `futimes*`,
//! `lutimes`, `lockf*`, `seekdir`/`telldir`, `scandirat*`, `get_nprocs*`, `get_*phys_pages`,
//! `getdomainname`/`setdomainname`/`sethostname`, `getlogin_r`, `ctermid`, `openpty`, `forkpty`,
//! and `login_tty`. Uses `super::files_directories` and `crate::engine::runtime`.
//!
//! Translates ARM32 open flags, 8-byte `struct timeval` pairs, `struct dirent` buffers, and
//! 36-byte kernel `struct termios` ioctls so `openpty` works identically on glibc and bionic hosts.
//!
//! Main parts, in order: constants and host FFI, `handler` dispatch, timestamp/lockf/scandirat
//! helpers, and pseudoterminal helpers.

use super::files_directories::{host_open_flags, write_dirent};
use super::storage_fallback::{run_path_create, run_path_read, run_temp_template};
use super::{checked, clear_errno, failed, host_text, last_errno, set_errno, sync_errno};
use crate::engine::memory::layout;
use crate::engine::runtime::{self, call_guest, heap, mem, shared, without_gil, ArgSource, Handler, Ret, Uc};
use crate::handler;

const GUEST_DIRENT_BYTES: u32 = 280;
const LOCK_UNLOCK: i32 = 0;
const LOCK_EXCLUSIVE: i32 = 1;
const LOCK_TRY: i32 = 2;
const LOCK_TEST: i32 = 3;
const IOCTL_TCSETS: libc::c_ulong = 0x5402;
const IOCTL_TIOCSCTTY: libc::c_ulong = 0x540E;
const IOCTL_TIOCSWINSZ: libc::c_ulong = 0x5414;
const MICROSECONDS_PER_SECOND: i32 = 1_000_000;

extern "C" {
    fn mkfifoat(directory_fd: libc::c_int, path: *const libc::c_char, mode: libc::mode_t) -> libc::c_int;
    fn mkostemp(template: *mut libc::c_char, flags: libc::c_int) -> libc::c_int;
    fn mkostemps(template: *mut libc::c_char, suffix_length: libc::c_int, flags: libc::c_int) -> libc::c_int;
    fn mkstemps(template: *mut libc::c_char, suffix_length: libc::c_int) -> libc::c_int;
    fn ptsname_r(fd: libc::c_int, buffer: *mut libc::c_char, length: libc::size_t) -> libc::c_int;
}

/// Dispatches temp-file, timestamp, lockf, directory-scan, system-info, and PTY calls.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- temp files and fifos ----
        "mkfifoat" => handler!(|uc, args| {
            let (directory_fd, path, mode) = (args.i32(), args.u32(), args.u32());
            run_path_create(uc, directory_fd, path, |folder_fd, target| unsafe {
                mkfifoat(folder_fd, target, mode as libc::mode_t)
            } as i64)
        }),
        "mkostemp" | "mkostemp64" => handler!(|uc, args| {
            let (template, flags) = (args.u32(), args.u32());
            let host_flags = host_open_flags(flags);
            match run_temp_template(uc, template, 0, |pointer| unsafe { mkostemp(pointer, host_flags) }
                as i64)
            {
                Some(fd) => Ret::U32(fd as u32),
                None => Ret::U32(u32::MAX),
            }
        }),
        "mkostemps" | "mkostemps64" => handler!(|uc, args| {
            let (template, suffix_length, flags) = (args.u32(), args.i32(), args.u32());
            if suffix_length < 0 {
                return failed(uc, libc::EINVAL);
            }
            let host_flags = host_open_flags(flags);
            match run_temp_template(uc, template, suffix_length as usize, |pointer| unsafe {
                mkostemps(pointer, suffix_length, host_flags)
            } as i64)
            {
                Some(fd) => Ret::U32(fd as u32),
                None => Ret::U32(u32::MAX),
            }
        }),
        "mkstemps64" => handler!(|uc, args| {
            let (template, suffix_length) = (args.u32(), args.i32());
            if suffix_length < 0 {
                return failed(uc, libc::EINVAL);
            }
            match run_temp_template(uc, template, suffix_length as usize, |pointer| unsafe {
                mkstemps(pointer, suffix_length)
            } as i64)
            {
                Some(fd) => Ret::U32(fd as u32),
                None => Ret::U32(u32::MAX),
            }
        }),

        // ---- timestamps ----
        "futimes" => handler!(|uc, args| {
            let (fd, times_address) = (args.i32(), args.u32());
            let times = match read_timeval_pair(times_address) {
                Ok(times) => times,
                Err(error) => return failed(uc, error),
            };
            let pointer = times.as_ref().map_or(std::ptr::null(), |pair| pair.as_ptr());
            checked(uc, unsafe { libc::futimens(fd, pointer) } as i64)
        }),
        "futimesat" => handler!(|uc, args| {
            let (directory_fd, path, times_address) = (args.i32(), args.u32(), args.u32());
            let times = match read_timeval_pair(times_address) {
                Ok(times) => times,
                Err(error) => return failed(uc, error),
            };
            let pointer = times.as_ref().map_or(std::ptr::null(), |pair| pair.as_ptr());
            if path == 0 {
                checked(uc, unsafe { libc::futimens(directory_fd, pointer) } as i64)
            } else {
                run_path_read(uc, directory_fd, path, |folder_fd, target| unsafe {
                    libc::utimensat(folder_fd, target, pointer, 0)
                } as i64)
            }
        }),
        "lutimes" => handler!(|uc, args| {
            let (path, times_address) = (args.u32(), args.u32());
            let times = match read_timeval_pair(times_address) {
                Ok(times) => times,
                Err(error) => return failed(uc, error),
            };
            let pointer = times.as_ref().map_or(std::ptr::null(), |pair| pair.as_ptr());
            run_path_read(uc, libc::AT_FDCWD, path, |folder_fd, target| unsafe {
                libc::utimensat(folder_fd, target, pointer, libc::AT_SYMLINK_NOFOLLOW)
            } as i64)
        }),

        // ---- advisory file locks and directories ----
        "lockf" => handler!(|uc, args| {
            let (fd, command, length) = (args.i32(), args.i32(), args.i32());
            handle_lockf(uc, fd, command, i64::from(length))
        }),
        "lockf64" => handler!(|uc, args| {
            let (fd, command, length) = (args.i32(), args.i32(), args.i64());
            handle_lockf(uc, fd, command, length)
        }),
        "seekdir" => handler!(|uc, args| {
            let (handle, position) = (args.u32(), args.i32());
            if let Some((directory, _)) = shared().state.directories.get(&handle).copied() {
                unsafe { libc::seekdir(directory as *mut libc::DIR, position as libc::c_long) };
            }
            Ret::Void
        }),
        "telldir" => handler!(|uc, args| {
            let handle = args.u32();
            let Some((directory, _)) = shared().state.directories.get(&handle).copied() else {
                return failed(uc, libc::EBADF);
            };
            clear_errno();
            let position = unsafe { libc::telldir(directory as *mut libc::DIR) };
            if position < 0 {
                sync_errno(uc);
                return Ret::U32(u32::MAX);
            }
            Ret::U32(position as i32 as u32)
        }),
        "scandirat" | "scandirat64" => handler!(|uc, args| {
            let (directory_fd, path, list_out, filter, comparator) =
                (args.i32(), args.u32(), args.u32(), args.u32(), args.u32());
            handle_scandirat(uc, directory_fd, path, list_out, filter, comparator)
        }),

        // ---- system topology and host identity ----
        "get_nprocs" => handler!(|uc, args| {
            let count = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
            Ret::U32(count.max(1) as u32)
        }),
        "get_nprocs_conf" => handler!(|uc, args| {
            let count = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_CONF) };
            Ret::U32(count.max(1) as u32)
        }),
        "get_phys_pages" => handler!(|uc, args| {
            let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) };
            Ret::U32(pages.clamp(0, i32::MAX as libc::c_long) as u32)
        }),
        "get_avphys_pages" => handler!(|uc, args| {
            let pages = unsafe { libc::sysconf(libc::_SC_AVPHYS_PAGES) };
            Ret::U32(pages.clamp(0, i32::MAX as libc::c_long) as u32)
        }),
        "getdomainname" => handler!(|uc, args| {
            let (buffer, length) = (args.u32(), args.u32());
            handle_getdomainname(uc, buffer, length)
        }),
        "setdomainname" => handler!(|uc, args| {
            let (name, length) = (args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::syscall(libc::SYS_setdomainname, host_text(name), length as usize) } as i64,
            )
        }),
        "sethostname" => handler!(|uc, args| {
            let (name, length) = (args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::syscall(libc::SYS_sethostname, host_text(name), length as usize) } as i64,
            )
        }),
        "getlogin_r" => handler!(|uc, args| {
            let (buffer, size) = (args.u32(), args.u32());
            handle_getlogin_reentrant(buffer, size)
        }),
        "ctermid" => handler!(|uc, args| {
            let buffer = args.u32();
            if buffer != 0 {
                mem().write_bytes(buffer, b"/dev/tty\0");
                Ret::U32(buffer)
            } else {
                Ret::U32(shared().cached_cstr("ctermid".into(), "/dev/tty"))
            }
        }),

        // ---- pseudoterminals ----
        "openpty" => handler!(|uc, args| {
            let (master_out, slave_out, name_out, termios_address, winsize_address) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            handle_openpty(uc, master_out, slave_out, name_out, termios_address, winsize_address)
        }),
        "forkpty" => handler!(|uc, args| failed(uc, libc::ENOSYS)),
        "login_tty" => handler!(|uc, args| handle_login_tty(uc, args.i32())),
        _ => None,
    }
}

fn read_timeval_pair(address: u32) -> Result<Option<[libc::timespec; 2]>, i32> {
    if address == 0 {
        return Ok(None);
    }
    if !layout().mapped(address, u64::from(address) + 16) {
        return Err(libc::EFAULT);
    }
    let memory = mem();
    let convert = |at: u32| -> Result<libc::timespec, i32> {
        let seconds = memory.read_u32(at) as i32;
        let microseconds = memory.read_u32(at + 4) as i32;
        if !(0..MICROSECONDS_PER_SECOND).contains(&microseconds) {
            return Err(libc::EINVAL);
        }
        Ok(libc::timespec {
            tv_sec: seconds as libc::time_t,
            tv_nsec: i64::from(microseconds) as libc::c_long * 1000,
        })
    };
    Ok(Some([convert(address)?, convert(address + 8)?]))
}

fn handle_lockf(uc: &Uc, fd: i32, command: i32, length: i64) -> Ret {
    let mut lock = libc::flock {
        l_type: libc::F_WRLCK as i16,
        l_whence: libc::SEEK_CUR as i16,
        l_start: 0,
        l_len: length as libc::off_t,
        l_pid: 0,
    };
    match command {
        LOCK_UNLOCK => {
            lock.l_type = libc::F_UNLCK as i16;
            checked(uc, unsafe { libc::fcntl(fd, libc::F_SETLK, &lock) } as i64)
        }
        LOCK_EXCLUSIVE => {
            let (status, error) = without_gil(|| (unsafe { libc::fcntl(fd, libc::F_SETLKW, &lock) }, last_errno()));
            if status < 0 {
                set_errno(uc, error);
            }
            Ret::U32(status as u32)
        }
        LOCK_TRY => checked(uc, unsafe { libc::fcntl(fd, libc::F_SETLK, &lock) } as i64),
        LOCK_TEST => {
            if unsafe { libc::fcntl(fd, libc::F_GETLK, &mut lock) } < 0 {
                sync_errno(uc);
                return Ret::U32(u32::MAX);
            }
            if lock.l_type == libc::F_UNLCK as i16 || lock.l_pid == unsafe { libc::getpid() } {
                Ret::U32(0)
            } else {
                failed(uc, libc::EACCES)
            }
        }
        _ => failed(uc, libc::EINVAL),
    }
}

fn handle_scandirat(uc: &mut Uc, directory_fd: i32, path: u32, list_out: u32, filter: u32, comparator: u32) -> Ret {
    if path == 0 || list_out == 0 {
        return failed(uc, libc::EFAULT);
    }
    let fd = match run_path_read(uc, directory_fd, path, |folder_fd, target| unsafe {
        libc::openat(
            folder_fd,
            target,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            0,
        )
    } as i64)
    {
        Ret::U32(value) => value as i32,
        _ => -1,
    };
    if fd < 0 {
        return Ret::U32(u32::MAX);
    }
    let directory = unsafe { libc::fdopendir(fd) };
    if directory.is_null() {
        let error = last_errno();
        unsafe { libc::close(fd) };
        return failed(uc, error);
    }
    let mut entries: Vec<u32> = Vec::new();
    let mut failure: Option<i32> = None;
    loop {
        clear_errno();
        let entry = unsafe { libc::readdir(directory) };
        if entry.is_null() {
            let error = last_errno();
            if error != 0 {
                failure = Some(error);
            }
            break;
        }
        let guest_entry = heap().calloc(1, GUEST_DIRENT_BYTES);
        if guest_entry == 0 {
            failure = Some(libc::ENOMEM);
            break;
        }
        write_dirent(guest_entry, unsafe { &*entry });
        let keep = if filter == 0 {
            true
        } else {
            match call_guest(uc, filter, &[guest_entry]) {
                Ok(value) => (value as u32) != 0,
                Err(_) => {
                    failure = Some(libc::EFAULT);
                    false
                }
            }
        };
        if keep {
            entries.push(guest_entry);
        } else {
            heap().free(guest_entry);
            if failure.is_some() {
                break;
            }
        }
    }
    unsafe { libc::closedir(directory) };
    if let Some(error) = failure {
        for entry in entries {
            heap().free(entry);
        }
        return failed(uc, error);
    }
    if comparator != 0 && entries.len() > 1 {
        let slots = heap().malloc(8);
        if slots == 0 {
            for entry in entries {
                heap().free(entry);
            }
            return failed(uc, libc::ENOMEM);
        }
        let left_slot = slots;
        let right_slot = slots + 4;
        entries.sort_by(|&left, &right| {
            mem().write_u32(left_slot, left);
            mem().write_u32(right_slot, right);
            match call_guest(uc, comparator, &[left_slot, right_slot]) {
                Ok(value) => (value as u32 as i32).cmp(&0),
                Err(_) => std::cmp::Ordering::Equal,
            }
        });
        heap().free(slots);
    }
    let array_bytes = (entries.len().max(1) as u32).saturating_mul(4);
    let array = heap().malloc(array_bytes);
    if array == 0 {
        for entry in entries {
            heap().free(entry);
        }
        return failed(uc, libc::ENOMEM);
    }
    let memory = mem();
    for (index, &entry) in entries.iter().enumerate() {
        memory.write_u32(array + index as u32 * 4, entry);
    }
    memory.write_u32(list_out, array);
    Ret::U32(entries.len() as u32)
}

fn handle_getdomainname(uc: &Uc, buffer: u32, length: u32) -> Ret {
    if buffer == 0 || (length > 0 && !layout().mapped(buffer, u64::from(buffer) + u64::from(length))) {
        return failed(uc, libc::EFAULT);
    }
    let mut names: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut names) } != 0 {
        sync_errno(uc);
        return Ret::U32(u32::MAX);
    }
    let domain_bytes: Vec<u8> = names
        .domainname
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| byte as u8)
        .collect();
    if domain_bytes.len() + 1 > length as usize {
        return failed(uc, libc::EINVAL);
    }
    mem().write_bytes(buffer, &domain_bytes);
    mem().write_u8(buffer + domain_bytes.len() as u32, 0);
    Ret::U32(0)
}

fn handle_getlogin_reentrant(buffer: u32, size: u32) -> Ret {
    if buffer == 0 {
        return Ret::U32(runtime::guest_errno(libc::EINVAL) as u32);
    }
    let pointer = unsafe { libc::getlogin() };
    if pointer.is_null() {
        let error = last_errno();
        return Ret::U32(runtime::guest_errno(if error != 0 { error } else { libc::ENOENT }) as u32);
    }
    let bytes = unsafe { std::ffi::CStr::from_ptr(pointer) }.to_bytes();
    if bytes.len() + 1 > size as usize {
        return Ret::U32(runtime::guest_errno(libc::ERANGE) as u32);
    }
    mem().write_bytes(buffer, bytes);
    mem().write_u8(buffer + bytes.len() as u32, 0);
    Ret::U32(0)
}

fn handle_openpty(
    uc: &Uc,
    master_out: u32,
    slave_out: u32,
    name_out: u32,
    termios_address: u32,
    winsize_address: u32,
) -> Ret {
    if !layout().mapped(master_out, u64::from(master_out) + 4) || !layout().mapped(slave_out, u64::from(slave_out) + 4)
    {
        return failed(uc, libc::EFAULT);
    }
    let master = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY) };
    if master < 0 {
        sync_errno(uc);
        return Ret::U32(u32::MAX);
    }
    let mut path_buffer = [0 as libc::c_char; 128];
    let setup_failed = unsafe {
        libc::grantpt(master) != 0
            || libc::unlockpt(master) != 0
            || ptsname_r(master, path_buffer.as_mut_ptr(), path_buffer.len()) != 0
    };
    if setup_failed {
        let error = last_errno();
        unsafe { libc::close(master) };
        return failed(uc, error);
    }
    let slave = unsafe { libc::open(path_buffer.as_ptr(), libc::O_RDWR | libc::O_NOCTTY) };
    if slave < 0 {
        let error = last_errno();
        unsafe { libc::close(master) };
        return failed(uc, error);
    }
    if termios_address != 0 {
        if !layout().mapped(termios_address, u64::from(termios_address) + 36) {
            unsafe {
                libc::close(slave);
                libc::close(master);
            }
            return failed(uc, libc::EFAULT);
        }
        unsafe { libc::ioctl(slave, IOCTL_TCSETS as _, mem().host(termios_address)) };
    }
    if winsize_address != 0 {
        if !layout().mapped(winsize_address, u64::from(winsize_address) + 8) {
            unsafe {
                libc::close(slave);
                libc::close(master);
            }
            return failed(uc, libc::EFAULT);
        }
        unsafe { libc::ioctl(slave, IOCTL_TIOCSWINSZ as _, mem().host(winsize_address)) };
    }
    if name_out != 0 {
        let name_bytes = unsafe { std::ffi::CStr::from_ptr(path_buffer.as_ptr()) }.to_bytes();
        mem().write_bytes(name_out, name_bytes);
        mem().write_u8(name_out + name_bytes.len() as u32, 0);
    }
    mem().write_u32(master_out, master as u32);
    mem().write_u32(slave_out, slave as u32);
    Ret::U32(0)
}

fn handle_login_tty(uc: &Uc, fd: i32) -> Ret {
    unsafe {
        let _ = libc::setsid();
        if libc::ioctl(fd, IOCTL_TIOCSCTTY as _, 0 as libc::c_int) < 0 {
            sync_errno(uc);
            return Ret::U32(u32::MAX);
        }
        for target in 0..=2 {
            if libc::dup2(fd, target) < 0 {
                sync_errno(uc);
                return Ret::U32(u32::MAX);
            }
        }
        if fd > 2 {
            libc::close(fd);
        }
    }
    Ret::U32(0)
}
