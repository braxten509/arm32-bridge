//! Darwin's `fcntl` commands on the system's: file locks, flushes, room set aside, paths and hints.
//!
//! Used by `super::io` (the 64-bit `fcntl`) and `crate::iphone_32bit::net` (the 32-bit one): the
//! structures have the same shape on both. Uses the system's `fcntl` and `super::host_errno`.
//!
//! SQLite, which many games bring along, locks its files with these and trusts what they answer.
//!
//! Main parts, in order: Darwin numbers and structures, `control`, and one function per kind of command.

use super::set_host_errno;

const APPLE_DUPLICATE_CLOSE_ON_EXEC: i32 = 67;
const APPLE_GET_LOCK: i32 = 7;
const APPLE_SET_LOCK: i32 = 8;
const APPLE_SET_LOCK_WAIT: i32 = 9;
const APPLE_SET_FILE_LOCK: i32 = 90;
const APPLE_SET_FILE_LOCK_WAIT: i32 = 91;
const APPLE_GET_FILE_LOCK: i32 = 92;
const APPLE_SET_ROOM_ASIDE: i32 = 42;
const APPLE_READ_ADVICE: i32 = 44;
const APPLE_READ_AHEAD: i32 = 45;
const APPLE_NO_CACHE: i32 = 48;
const APPLE_GET_PATH: i32 = 50;
const APPLE_FULL_FLUSH: i32 = 51;
const APPLE_NO_CACHE_FOR_ALL: i32 = 55;
const APPLE_SET_NO_SIGPIPE: i32 = 73;
const APPLE_GET_NO_SIGPIPE: i32 = 74;
const APPLE_FLUSH_IN_ORDER: i32 = 85;
const APPLE_GET_PATH_WITHOUT_LINKS: i32 = 102;

/// Darwin's `MAXPATHLEN`, the room the caller gives for a path.
const PATH_BYTES: usize = 1024;
/// `fstore_t.fst_posmode`: from the end of the file's room.
const FROM_PHYSICAL_END: i32 = 3;

/// Darwin's `struct flock`, the same for 32-bit games.
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct Lock {
    start: i64,
    length: i64,
    process: i32,
    kind: i16,
    from: i16,
}

/// Darwin's `fstore_t`.
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct Room {
    flags: u32,
    from: i32,
    offset: i64,
    length: i64,
    given: i64,
}

/// Whether the command's argument is the address of a structure.
pub(crate) fn takes_address(command: i32) -> bool {
    matches!(
        command,
        APPLE_GET_LOCK
            | APPLE_SET_LOCK
            | APPLE_SET_LOCK_WAIT
            | APPLE_GET_FILE_LOCK
            | APPLE_SET_FILE_LOCK
            | APPLE_SET_FILE_LOCK_WAIT
            | APPLE_SET_ROOM_ASIDE
            | APPLE_GET_PATH
            | APPLE_GET_PATH_WITHOUT_LINKS
    )
}

/// Runs an `fcntl` command that needs more than another number.
///
/// None when Darwin has no such command, or the caller handles it (descriptor and status flags).
///
/// # Safety
/// `argument` is what the command asks for: a number, or a pointer to its structure.
pub(crate) unsafe fn control(descriptor: i32, command: i32, argument: usize) -> Option<i32> {
    Some(match command {
        APPLE_DUPLICATE_CLOSE_ON_EXEC => libc::fcntl(descriptor, libc::F_DUPFD_CLOEXEC, argument as i32),
        APPLE_GET_LOCK => lock(descriptor, libc::F_GETLK, argument as *mut Lock),
        APPLE_SET_LOCK => lock(descriptor, libc::F_SETLK, argument as *mut Lock),
        APPLE_SET_LOCK_WAIT => super::threads::blocking(|| lock(descriptor, libc::F_SETLKW, argument as *mut Lock)),
        APPLE_GET_FILE_LOCK => lock(descriptor, libc::F_OFD_GETLK, argument as *mut Lock),
        APPLE_SET_FILE_LOCK => lock(descriptor, libc::F_OFD_SETLK, argument as *mut Lock),
        APPLE_SET_FILE_LOCK_WAIT => {
            super::threads::blocking(|| lock(descriptor, libc::F_OFD_SETLKW, argument as *mut Lock))
        }
        APPLE_FULL_FLUSH => libc::fsync(descriptor),
        APPLE_FLUSH_IN_ORDER => libc::fdatasync(descriptor),
        APPLE_SET_ROOM_ASIDE => set_room_aside(descriptor, argument as *mut Room),
        APPLE_GET_PATH | APPLE_GET_PATH_WITHOUT_LINKS => path(descriptor, argument as *mut u8),
        // Hints, and what is so already; still an error for a descriptor that is not open.
        APPLE_READ_ADVICE
        | APPLE_READ_AHEAD
        | APPLE_NO_CACHE
        | APPLE_NO_CACHE_FOR_ALL
        | APPLE_SET_NO_SIGPIPE
        | APPLE_GET_NO_SIGPIPE => match libc::fcntl(descriptor, libc::F_GETFD) {
            -1 => -1,
            _ => i32::from(command == APPLE_GET_NO_SIGPIPE),
        },
        _ => return None,
    })
}

unsafe fn lock(descriptor: i32, host_command: i32, given: *mut Lock) -> i32 {
    /// The kinds of lock, Darwin's (read, unlock, write are 1, 2, 3) and the system's.
    const KINDS: [(i16, i32); 3] = [
        (1, libc::F_RDLCK as i32),
        (2, libc::F_UNLCK as i32),
        (3, libc::F_WRLCK as i32),
    ];
    if given.is_null() {
        return refused(libc::EFAULT);
    }
    let wanted = given.read_unaligned();
    let kind = wanted.kind;
    let Some(&(_, host_kind)) = KINDS.iter().find(|&&(apple, _)| apple == kind) else {
        return refused(libc::EINVAL);
    };
    let mut host: libc::flock = std::mem::zeroed();
    host.l_type = host_kind as _;
    host.l_whence = wanted.from as _;
    host.l_start = wanted.start as _;
    host.l_len = wanted.length as _;
    let result = libc::fcntl(descriptor, host_command, &mut host);
    if result == 0 && matches!(host_command, libc::F_GETLK | libc::F_OFD_GETLK) {
        let found = KINDS.iter().find(|&&(_, number)| number == host.l_type as i32);
        given.write_unaligned(Lock {
            start: host.l_start as i64,
            length: host.l_len as i64,
            process: host.l_pid,
            kind: found.map_or(2, |&(apple, _)| apple),
            from: host.l_whence as i16,
        });
    }
    result
}

/// `F_PREALLOCATE`: takes room on the disk without making the file longer.
unsafe fn set_room_aside(descriptor: i32, given: *mut Room) -> i32 {
    if given.is_null() {
        return refused(libc::EFAULT);
    }
    let mut room = given.read_unaligned();
    let mut start = room.offset;
    if room.from == FROM_PHYSICAL_END {
        let mut file: libc::stat = std::mem::zeroed();
        if libc::fstat(descriptor, &mut file) != 0 {
            return -1;
        }
        start = file.st_size as i64;
    }
    let result = libc::fallocate(descriptor, libc::FALLOC_FL_KEEP_SIZE, start as _, room.length as _);
    if result == 0 {
        room.given = room.length;
        given.write_unaligned(room);
    }
    result
}

unsafe fn path(descriptor: i32, room: *mut u8) -> i32 {
    if room.is_null() {
        return refused(libc::EFAULT);
    }
    if libc::fcntl(descriptor, libc::F_GETFD) == -1 {
        return -1;
    }
    let Ok(path) = std::fs::read_link(format!("/proc/self/fd/{descriptor}")) else {
        return refused(libc::ENOENT);
    };
    let bytes = path.as_os_str().as_encoded_bytes();
    if bytes.len() >= PATH_BYTES {
        return refused(libc::ENOSPC);
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), room, bytes.len());
    *room.add(bytes.len()) = 0;
    0
}

fn refused(error: i32) -> i32 {
    set_host_errno(error);
    -1
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    /// SQLite asks whether anybody holds a lock, takes one, and trusts a flush only when it is real.
    #[own_test]
    fn locks_and_flushes_answer_as_darwins() {
        let path = std::env::temp_dir().join(format!("file-control-{}", std::process::id()));
        let [first, second] = [(); 2].map(|()| {
            let mut options = std::fs::OpenOptions::new();
            options
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .unwrap()
        });
        let run = |file: &std::fs::File, command: i32, lock: &mut Lock| unsafe {
            control(file.as_raw_fd(), command, lock as *mut Lock as usize)
        };
        let write_lock = Lock {
            start: 100,
            length: 1,
            process: 0,
            kind: 3,
            from: 0,
        };
        assert_eq!(run(&first, APPLE_SET_FILE_LOCK, &mut write_lock.clone()), Some(0));
        assert_eq!(run(&second, APPLE_SET_FILE_LOCK, &mut write_lock.clone()), Some(-1));
        let mut asked = Lock { kind: 1, ..write_lock };
        assert_eq!(run(&second, APPLE_GET_FILE_LOCK, &mut asked), Some(0));
        let (kind, start) = (asked.kind, asked.start);
        assert_eq!((kind, start), (3, 100), "held for writing");
        assert_eq!(unsafe { control(first.as_raw_fd(), APPLE_FULL_FLUSH, 0) }, Some(0));
        assert_eq!(unsafe { control(-1, APPLE_FULL_FLUSH, 0) }, Some(-1));
        std::fs::remove_file(&path).unwrap();
    }
}
