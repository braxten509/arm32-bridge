//! BSD sockets, `fcntl`/`select`, and offline-first name lookups for 32-bit iPhone games.
//!
//! Used by `super::register_all` and `super::net_tests`. Uses `crate::apple_system::net` for
//! 64-bit socket and address translation, `super::system` for Darwin `O_*` flag conversion, and
//! `arm32_bridge::engine::{apple_error_numbers, runtime}`.
//!
//! Socket addresses share the same length and family header at 32-bit and 64-bit widths, so
//! socket operations delegate directly to `apple_system::net`. Structures that differ (`addrinfo`,
//! `hostent`, 32-bit `timeval`, `fcntl` flags, and Darwin errno numbers) are converted here.
//!
//! Main parts, in order: Darwin networking constants, public `register` and `timeval`, and
//! private helpers for sockets, options, control (`fcntl`/`select`), and name resolution.

use arm32_bridge::engine::apple_error_numbers::darwin_errno;
use arm32_bridge::engine::runtime::{self, mem, ArgSource, Ret, Uc};
use arm32_bridge::handler;

use super::system::{apple_status_flags, bionic, host_open_flags};
use super::{data_address, function};
use crate::apple_system::kernel_queue;
use crate::apple_system::net::{self, AddressEntry, Hints};

const APPLE_SOL_SOCKET: i32 = 0xFFFF;
const APPLE_SO_SNDTIMEO: i32 = 0x1005;
const APPLE_SO_RCVTIMEO: i32 = 0x1006;

const FCNTL_DUP_FD: i32 = 0;
const FCNTL_GET_FD: i32 = 1;
const FCNTL_SET_FD: i32 = 2;
const FCNTL_GET_FLAGS: i32 = 3;
const FCNTL_SET_FLAGS: i32 = 4;
const FCNTL_READ_AHEAD: i32 = 45;
const FCNTL_NO_CACHE: i32 = 48;
const FCNTL_FULL_FSYNC: i32 = 51;
const FCNTL_DUP_FD_CLOEXEC: i32 = 67;

/// Apple 32-bit `struct addrinfo` size: flags, family, socktype, protocol, addrlen, canonname, addr, next.
const ADDRINFO_SIZE: u32 = 32;
const EAI_MEMORY: u32 = 6;
const APPLE_AF_INET: u32 = 2;
const IPV4_BYTES: u32 = 4;

/// Per-thread scratch buffer holding 32-bit `struct hostent` (20 bytes), lists, address, and name.
const HOSTENT_AREA: u32 = 512;

extern "C" {
    fn inet_addr(text: *const libc::c_char) -> u32;
    fn inet_aton(text: *const libc::c_char, out: *mut u32) -> i32;
}

/// Registers 32-bit BSD socket, option, control, and name-lookup C functions.
pub fn register() {
    sockets();
    socket_options();
    control();
    event_queue();
    names();
}

/// Converts Darwin armv7 `struct timeval` (two 32-bit words) into the 64-bit host layout.
pub(crate) fn timeval(value: u32) -> [u8; 16] {
    let mut time = [0u8; 16];
    time[..8].copy_from_slice(&(mem().read_u32(value) as i32 as i64).to_ne_bytes());
    time[8..12].copy_from_slice(&mem().read_u32(value + 4).to_ne_bytes());
    time
}

/// Converts a guest pointer to a host pointer (preserving null).
fn host_pointer(guest: u32) -> *mut u8 {
    mem().host_or_null(guest)
}

fn host_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Returns `result` and records the translated Darwin errno when `result` is negative.
fn finish(uc: &Uc, result: i64, error: i32) -> Ret {
    if result < 0 {
        mem().write_u32(uc.get_data().errno_slot, darwin_errno(error) as u32);
    }
    Ret::U32(result as i32 as u32)
}

/// Runs a potentially blocking syscall with the guest lock released, then translates errno.
fn blocking(uc: &Uc, work: impl FnOnce() -> i64) -> Ret {
    let (result, error) = runtime::without_gil(|| {
        let result = work();
        (result, host_errno())
    });
    finish(uc, result, error)
}

fn sockets() {
    function(
        "socket",
        handler!(|uc, args| {
            let (family, kind, protocol) = (args.i32(), args.i32(), args.i32());
            let result = net::ios_socket(family, kind, protocol);
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
    function(
        "bind",
        handler!(|uc, args| {
            let (descriptor, address, length) = (args.i32(), args.u32(), args.u32());
            let result = net::ios_bind(descriptor, host_pointer(address), length);
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
    function(
        "connect",
        handler!(|uc, args| {
            let (descriptor, address, length) = (args.i32(), args.u32(), args.u32());
            let address = host_pointer(address);
            blocking(uc, move || net::ios_connect(descriptor, address, length) as i64)
        })
        .unwrap(),
    );
    function(
        "accept",
        handler!(|uc, args| {
            let (descriptor, address, length) = (args.i32(), args.u32(), args.u32());
            let (address, length) = (host_pointer(address), host_pointer(length).cast::<u32>());
            blocking(uc, move || net::ios_accept(descriptor, address, length) as i64)
        })
        .unwrap(),
    );
    function(
        "listen",
        handler!(|uc, args| {
            let (descriptor, backlog) = (args.i32(), args.i32());
            let result = net::ios_listen(descriptor, backlog);
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
    function(
        "shutdown",
        handler!(|uc, args| {
            let (descriptor, how) = (args.i32(), args.i32());
            let result = unsafe { libc::shutdown(descriptor, how) };
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
    function(
        "getsockname",
        handler!(|uc, args| {
            let (descriptor, address, length) = (args.i32(), args.u32(), args.u32());
            let (address, length) = (host_pointer(address), host_pointer(length).cast::<u32>());
            let result = net::ios_getsockname(descriptor, address, length);
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
    function(
        "getpeername",
        handler!(|uc, args| {
            let (descriptor, address, length) = (args.i32(), args.u32(), args.u32());
            let (address, length) = (host_pointer(address), host_pointer(length).cast::<u32>());
            let result = net::ios_getpeername(descriptor, address, length);
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
    function(
        "send",
        handler!(|uc, args| {
            let (descriptor, data, length, flags) = (args.i32(), args.u32(), args.u32(), args.i32());
            let data = host_pointer(data).cast();
            blocking(uc, move || {
                net::ios_send(descriptor, data, length as usize, flags) as i64
            })
        })
        .unwrap(),
    );
    function(
        "sendto",
        handler!(|uc, args| {
            let (descriptor, data, length, flags) = (args.i32(), args.u32(), args.u32(), args.i32());
            let (address, address_length) = (args.u32(), args.u32());
            let (data, address) = (host_pointer(data).cast(), host_pointer(address));
            blocking(uc, move || {
                net::ios_sendto(descriptor, data, length as usize, flags, address, address_length) as i64
            })
        })
        .unwrap(),
    );
    function(
        "recv",
        handler!(|uc, args| {
            let (descriptor, data, length, flags) = (args.i32(), args.u32(), args.u32(), args.i32());
            let data = host_pointer(data).cast();
            blocking(uc, move || {
                net::ios_recv(descriptor, data, length as usize, flags) as i64
            })
        })
        .unwrap(),
    );
    function(
        "recvfrom",
        handler!(|uc, args| {
            let (descriptor, data, length, flags) = (args.i32(), args.u32(), args.u32(), args.i32());
            let (address, address_length) = (args.u32(), args.u32());
            let (data, address, address_length) = (
                host_pointer(data).cast(),
                host_pointer(address),
                host_pointer(address_length).cast::<u32>(),
            );
            blocking(uc, move || {
                net::ios_recvfrom(descriptor, data, length as usize, flags, address, address_length) as i64
            })
        })
        .unwrap(),
    );
}

fn socket_options() {
    function(
        "setsockopt",
        handler!(|uc, args| {
            let (descriptor, level, name, value, length) = (args.i32(), args.i32(), args.i32(), args.u32(), args.u32());
            let guest = value;
            let value = host_pointer(value).cast::<u8>();
            if level == APPLE_SOL_SOCKET && matches!(name, APPLE_SO_SNDTIMEO | APPLE_SO_RCVTIMEO) {
                if value.is_null() || length < 8 {
                    return finish(uc, -1, libc::EINVAL);
                }
                let time = timeval(guest);
                let result = net::ios_setsockopt(descriptor, level, name, time.as_ptr(), time.len() as u32);
                return finish(uc, result as i64, host_errno());
            }
            let result = net::ios_setsockopt(descriptor, level, name, value, length);
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
    function(
        "getsockopt",
        handler!(|uc, args| {
            let (descriptor, level, name, value, length) = (args.i32(), args.i32(), args.i32(), args.u32(), args.u32());
            let (value, length) = (host_pointer(value), host_pointer(length).cast::<u32>());
            if level == APPLE_SOL_SOCKET && matches!(name, APPLE_SO_SNDTIMEO | APPLE_SO_RCVTIMEO) {
                if length.is_null() || value.is_null() || unsafe { *length } < 8 {
                    return finish(uc, -1, libc::EINVAL);
                }
                let mut time = [0u8; 16];
                let mut size = time.len() as u32;
                let result = net::ios_getsockopt(descriptor, level, name, time.as_mut_ptr(), &mut size);
                if result < 0 {
                    return finish(uc, result as i64, host_errno());
                }
                unsafe {
                    (value as *mut u32)
                        .write_unaligned(i64::from_ne_bytes(time[..8].try_into().unwrap()) as i32 as u32);
                    (value.add(4) as *mut u32)
                        .write_unaligned(i32::from_ne_bytes(time[8..12].try_into().unwrap()) as u32);
                    *length = 8;
                }
                return Ret::U32(0);
            }
            let result = net::ios_getsockopt(descriptor, level, name, value, length);
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
}

fn control() {
    function(
        "fcntl",
        handler!(|uc, args| {
            let (descriptor, command) = (args.i32(), args.i32());
            let argument = args.u32();
            match command {
                FCNTL_GET_FD | FCNTL_SET_FD => {
                    let result = unsafe { libc::fcntl(descriptor, command, argument as i32) };
                    finish(uc, result as i64, host_errno())
                }
                FCNTL_DUP_FD | FCNTL_DUP_FD_CLOEXEC => {
                    let command = if command == FCNTL_DUP_FD {
                        libc::F_DUPFD
                    } else {
                        libc::F_DUPFD_CLOEXEC
                    };
                    let result = kernel_queue::duplicate(descriptor, || unsafe {
                        libc::fcntl(descriptor, command, argument as i32)
                    });
                    finish(uc, result as i64, host_errno())
                }
                FCNTL_GET_FLAGS => {
                    let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL) };
                    if flags < 0 {
                        finish(uc, -1, host_errno())
                    } else {
                        Ret::U32(apple_status_flags(flags))
                    }
                }
                FCNTL_SET_FLAGS => {
                    let result = unsafe { libc::fcntl(descriptor, libc::F_SETFL, host_open_flags(argument)) };
                    finish(uc, result as i64, host_errno())
                }
                // F_RDAHEAD, F_NOCACHE, F_FULLFSYNC: advisory I/O hints.
                FCNTL_READ_AHEAD | FCNTL_NO_CACHE | FCNTL_FULL_FSYNC => Ret::U32(0),
                _ => {
                    crate::log!("32-bit fcntl command {command} not translated, refusing");
                    mem().write_u32(uc.get_data().errno_slot, darwin_errno(libc::EINVAL) as u32);
                    Ret::U32(u32::MAX)
                }
            }
        })
        .unwrap(),
    );
    let select = || {
        handler!(|uc, args| {
            let (count, read, write, error) = (args.i32(), args.u32(), args.u32(), args.u32());
            let timeout = args.u32();
            let (read, write, error) = (
                host_pointer(read).cast::<libc::fd_set>(),
                host_pointer(write).cast::<libc::fd_set>(),
                host_pointer(error).cast::<libc::fd_set>(),
            );
            let time = (timeout != 0).then(|| timeval(timeout));
            blocking(uc, move || {
                let time = time.as_ref().map_or(std::ptr::null(), |time| time.as_ptr());
                net::ios_select(count, read, write, error, time) as i64
            })
        })
        .unwrap()
    };
    function("select", select());
    function("select$DARWIN_EXTSN", select());
}

fn event_queue() {
    function(
        "kqueue",
        handler!(|uc, _args| finish(uc, kernel_queue::open() as i64, host_errno())).unwrap(),
    );
    function(
        "close",
        handler!(|uc, args| { kernel_queue::close_with(args.registers[0] as i32, || bionic!("close")(uc, args)) })
            .unwrap(),
    );
    function(
        "dup",
        handler!(|uc, args| {
            let source = args.registers[0] as i32;
            let result = kernel_queue::duplicate(source, || descriptor_result(bionic!("dup")(uc, args)));
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
    function(
        "dup2",
        handler!(|uc, args| {
            let [source, destination, ..] = args.registers;
            let result = kernel_queue::duplicate_to_with(source as i32, destination as i32, || {
                descriptor_result(bionic!("dup2")(uc, args))
            });
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
    function(
        "kevent",
        handler!(|uc, args| {
            let descriptor = args.i32();
            let (changes, change_count, events, event_count) = (args.u32(), args.i32(), args.u32(), args.i32());
            let timeout = queue_timeout(args.u32());
            let (changes, events) = (host_pointer(changes).cast(), host_pointer(events).cast());
            blocking(uc, move || unsafe {
                kernel_queue::event_narrow(descriptor, changes, change_count, events, event_count, timeout) as i64
            })
        })
        .unwrap(),
    );
    function(
        "kevent64",
        handler!(|uc, args| {
            let descriptor = args.i32();
            let (changes, change_count, events, event_count) = (args.u32(), args.i32(), args.u32(), args.i32());
            let flags = args.u32();
            let timeout = queue_timeout(args.u32());
            let (changes, events) = (host_pointer(changes).cast(), host_pointer(events).cast());
            blocking(uc, move || unsafe {
                let timeout = timeout.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
                kernel_queue::event_extended(descriptor, changes, change_count, events, event_count, flags, timeout)
                    as i64
            })
        })
        .unwrap(),
    );
}

fn descriptor_result(result: Ret) -> i32 {
    match result {
        Ret::U32(value) => value as i32,
        _ => unreachable!("descriptor calls return one word"),
    }
}

fn queue_timeout(address: u32) -> Option<libc::timespec> {
    (address != 0).then(|| {
        let words = host_pointer(address).cast::<i32>();
        unsafe {
            libc::timespec {
                tv_sec: words.read_unaligned().into(),
                tv_nsec: words.add(1).read_unaligned().into(),
            }
        }
    })
}

/// Builds a guest-heap linked list of 32-bit `addrinfo` nodes, freeing partial nodes on failure.
fn guest_chain(entries: &[AddressEntry]) -> Option<u32> {
    let mut head = 0;
    let mut tail = 0u32;
    for entry in entries {
        let name = entry.canonname.as_deref().unwrap_or(&[]);
        let node = super::alloc(ADDRINFO_SIZE + entry.address.len() as u32 + name.len() as u32);
        if node == 0 {
            let mut rest = head;
            while rest != 0 {
                let next = mem().read_u32(rest + 28);
                super::free(rest);
                rest = next;
            }
            return None;
        }
        let address_at = node + ADDRINFO_SIZE;
        let name_at = address_at + entry.address.len() as u32;
        let memory = mem();
        memory.write_u32(node, entry.flags as u32);
        memory.write_u32(node + 4, entry.family as u32);
        memory.write_u32(node + 8, entry.socktype as u32);
        memory.write_u32(node + 12, entry.protocol as u32);
        memory.write_u32(node + 16, entry.address.len() as u32);
        memory.write_u32(node + 20, if name.is_empty() { 0 } else { name_at });
        memory.write_u32(node + 24, address_at);
        memory.write_u32(node + 28, 0);
        memory.write_bytes(address_at, &entry.address);
        if !name.is_empty() {
            memory.write_bytes(name_at, name);
        }
        if tail == 0 {
            head = node;
        } else {
            memory.write_u32(tail + 28, node);
        }
        tail = node;
    }
    Some(head)
}

fn guest_hints(guest: u32) -> Option<Hints> {
    if guest == 0 {
        return None;
    }
    Some(Hints {
        flags: mem().read_u32(guest) as i32,
        family: mem().read_u32(guest + 4) as i32,
        socktype: mem().read_u32(guest + 8) as i32,
        protocol: mem().read_u32(guest + 12) as i32,
    })
}

fn guest_hostent(host: usize) -> u32 {
    if host == 0 {
        return 0;
    }
    // Mirror the host's per-thread static hostent with a per-thread guest scratch buffer.
    thread_local! {
        static AREA: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    let area = AREA.with(|slot| {
        if slot.get() == 0 {
            slot.set(super::alloc_permanent(HOSTENT_AREA, 4));
        }
        slot.get()
    });
    #[repr(C)]
    struct Hostent {
        name: *const libc::c_char,
        aliases: *const *const libc::c_char,
        addrtype: i32,
        length: i32,
        addresses: *const *const u8,
    }
    let entry = unsafe { &*(host as *const Hostent) };
    if entry.addresses.is_null() || entry.length < IPV4_BYTES as i32 {
        return 0;
    }
    let address = unsafe { *entry.addresses };
    if address.is_null() {
        return 0;
    }
    let name = if entry.name.is_null() {
        &b""[..]
    } else {
        unsafe { std::ffi::CStr::from_ptr(entry.name) }.to_bytes()
    };
    let name = &name[..name.len().min((HOSTENT_AREA - 40) as usize)];
    let memory = mem();
    memory.write_u32(area, area + 36); // h_name
    memory.write_u32(area + 4, area + 20); // h_aliases: single NULL
    memory.write_u32(area + 8, APPLE_AF_INET); // h_addrtype
    memory.write_u32(area + 12, IPV4_BYTES); // h_length
    memory.write_u32(area + 16, area + 24); // h_addr_list: one address then NULL
    memory.write_u32(area + 20, 0);
    memory.write_u32(area + 24, area + 32);
    memory.write_u32(area + 28, 0);
    memory.write_bytes(area + 32, unsafe { std::slice::from_raw_parts(address, 4) });
    memory.write_bytes(area + 36, name);
    memory.write_u8(area + 36 + name.len() as u32, 0);
    area
}

fn names() {
    function(
        "getaddrinfo",
        handler!(|uc, args| {
            let (node, service, hints, out) = (args.u32(), args.u32(), args.u32(), args.u32());
            let result = net::find_addresses(
                host_pointer(node).cast(),
                host_pointer(service).cast(),
                guest_hints(hints),
            );
            match result {
                Ok(entries) => match guest_chain(&entries) {
                    Some(list) => {
                        if out != 0 {
                            mem().write_u32(out, list);
                        }
                        Ret::U32(0)
                    }
                    None => Ret::U32(EAI_MEMORY),
                },
                Err(error) => Ret::U32(net::apple_lookup_error(error) as u32),
            }
        })
        .unwrap(),
    );
    function(
        "freeaddrinfo",
        handler!(|_uc, args| {
            let mut node = args.u32();
            while node != 0 {
                let next = mem().read_u32(node + 28);
                super::free(node);
                node = next;
            }
            Ret::Void
        })
        .unwrap(),
    );
    function(
        "gethostbyname",
        handler!(|_uc, args| {
            let entry = net::ios_gethostbyname(host_pointer(args.u32()).cast());
            if entry == 0 {
                if let Some(address) = data_address("h_errno") {
                    mem().write_u32(address, net::last_lookup_error() as u32);
                }
            }
            Ret::U32(guest_hostent(entry))
        })
        .unwrap(),
    );
    function(
        "getnameinfo",
        handler!(|_uc, args| {
            let (address, length) = (args.u32(), args.u32());
            let (name, name_length, service, service_length, flags) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.i32());
            let result = net::ios_getnameinfo(
                host_pointer(address),
                length,
                host_pointer(name).cast(),
                name_length,
                host_pointer(service).cast(),
                service_length,
                flags,
            );
            // getnameinfo returns Apple's EAI_* codes directly (no errno).
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    function(
        "inet_addr",
        handler!(|_uc, args| Ret::U32(unsafe { inet_addr(host_pointer(args.u32()).cast()) })).unwrap(),
    );
    function(
        "inet_ntop",
        handler!(|uc, args| {
            let (family, source, out, size) = (args.i32(), args.u32(), args.u32(), args.u32());
            let result = net::ios_inet_ntop(family, host_pointer(source), host_pointer(out).cast(), size);
            if result == 0 {
                mem().write_u32(uc.get_data().errno_slot, darwin_errno(host_errno()) as u32);
                Ret::U32(0)
            } else {
                Ret::U32(out)
            }
        })
        .unwrap(),
    );
    function(
        "inet_pton",
        handler!(|uc, args| {
            let (family, text, out) = (args.i32(), args.u32(), args.u32());
            let result = net::ios_inet_pton(family, host_pointer(text).cast(), host_pointer(out));
            if result < 0 {
                finish(uc, result as i64, host_errno())
            } else {
                Ret::U32(result as u32)
            }
        })
        .unwrap(),
    );
    function(
        "inet_aton",
        handler!(|_uc, args| {
            let (text, out) = (args.u32(), args.u32());
            let result = unsafe { inet_aton(host_pointer(text).cast(), host_pointer(out).cast()) };
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    function(
        "gai_strerror",
        handler!(|_uc, args| {
            let code = args.i32();
            let text = crate::loader::symbols::lookup("gai_strerror")
                .map(|(address, _)| {
                    let host_function: extern "C" fn(i32) -> usize = unsafe { std::mem::transmute(address) };
                    super::apple::guest_text(host_function(code))
                })
                .unwrap_or_else(|| super::cstring_permanent("unknown error"));
            Ret::U32(text)
        })
        .unwrap(),
    );
    function(
        "link_ntoa",
        handler!(|_uc, args| {
            let address = args.u32();
            if address == 0 {
                return Ret::U32(super::cstring_permanent(""));
            }
            let memory = mem();
            let name_length = memory.read_u8(address + 5) as u32;
            let address_length = memory.read_u8(address + 6) as u32;
            let data = address + 8;
            let name = String::from_utf8_lossy(memory.bytes(data, name_length as usize)).into_owned();
            let mut formatted = name;
            if address_length > 0 {
                formatted.push(':');
                for (index, byte) in memory
                    .bytes(data + name_length, address_length as usize)
                    .iter()
                    .enumerate()
                {
                    if index > 0 {
                        formatted.push('.');
                    }
                    formatted.push_str(&format!("{byte:x}"));
                }
            }
            Ret::U32(super::cstring_permanent(&formatted))
        })
        .unwrap(),
    );
    function(
        "pipe",
        handler!(|uc, args| {
            let descriptors = args.u32();
            let mut pair = [0i32; 2];
            let result = unsafe { libc::pipe(pair.as_mut_ptr()) };
            if result == 0 {
                mem().write_u32(descriptors, pair[0] as u32);
                mem().write_u32(descriptors + 4, pair[1] as u32);
            }
            finish(uc, result as i64, host_errno())
        })
        .unwrap(),
    );
}
