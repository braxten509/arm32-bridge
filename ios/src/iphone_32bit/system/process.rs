//! Darwin process queries, clocks, `dlopen`/`dlsym`, `atexit`/`exit`, `reallocf`, and interfaces.
//!
//! Used by `super::register` and tested by `crate::iphone_32bit::darwin_abi_tests` and
//! `crate::iphone_32bit::runtime_libraries_tests`. Uses `crate::apple_system::{extra, phone_models, system_information}`,
//! `arm32_bridge::{engine::runtime, iphone_32bit}`, and `super::text::darwin_strerror`.
//!
//! Main parts, in order: Darwin system/clock/interface constants, `register`, and private
//! `sysctl` and `getifaddrs` helpers.

use std::sync::atomic::{AtomicBool, Ordering};

use arm32_bridge::engine::runtime::{self, call_guest, mem, shared, stop_with_fault, ArgSource, Ret, Uc};
use arm32_bridge::handler;
use arm32_bridge::iphone_32bit;

use super::super::{alloc, cstring_permanent, free, function, main_image};
use super::text::darwin_strerror;
use super::{bionic, forward, guest_export};
use crate::apple_system::{extra, mach, phone_models, system_information};

const DARWIN_EPERM: u32 = 1;
const DARWIN_ENOENT: u32 = 2;
const DARWIN_EFAULT: u32 = 14;
const DARWIN_ENOMEM: u32 = 12;
const DARWIN_EINVAL: u32 = 22;

const PAGE_SIZE: i32 = 4096;
const CPU_TYPE_ARM: i32 = 12;
const CPU_SUBTYPE_ARMV7: i32 = 9;
const KINFO_PROC_SIZE: usize = 492;
const UTSNAME_FIELD_SIZE: usize = 256;
const RTLD_NOLOAD: u32 = 0x10;
const RTLD_FIRST: u32 = 0x100;
/// What `dlopen(NULL)` gives instead of a real handle: search everything, or only the program.
const RTLD_DEFAULT: u32 = -2i32 as u32;
const RTLD_MAIN_ONLY: u32 = -5i32 as u32;

const IFADDRS_BLOCK_SIZE: u32 = 512;
const IFADDRS_NODE_SIZE: u32 = 28;
const IFF_UP: u32 = 0x1;
const IFF_BROADCAST: u32 = 0x2;
const IFF_LOOPBACK: u32 = 0x8;
const IFF_RUNNING: u32 = 0x40;
const IFF_MULTICAST: u32 = 0x8000;

/// The address of something the program itself offers by name.
fn own_export(name: &str) -> Option<u32> {
    shared().macho_exports.get("")?.get(name).copied()
}

/// Registers Darwin process/system queries, clocks, dynamic lookup, `exit`, `reallocf`, and interfaces.
pub(super) fn register() {
    function(
        "sysctlbyname",
        handler!(|uc, args| {
            let (name, old, old_length) = (args.u32(), args.u32(), args.u32());
            let name = mem().string(name);
            match sysctl_value32(&name) {
                Some(value) => sysctl_answer(uc, &value, old, old_length),
                None => sysctl_unknown(uc, name),
            }
        })
        .unwrap(),
    );
    function(
        "sysctl",
        handler!(|uc, args| {
            let (mib, count, old, old_length) = (args.u32(), args.u32(), args.u32(), args.u32());
            let parts: Vec<i32> = (0..count.min(8)).map(|i| mem().read_u32(mib + i * 4) as i32).collect();
            if let Some(value) = system_information::sysctl_name(&parts).and_then(sysctl_value32) {
                return sysctl_answer(uc, &value, old, old_length);
            }
            if let Some(value) = system_information::sysctl_numeric(&parts) {
                return sysctl_answer(uc, &value, old, old_length);
            }
            if let [1, 14, ..] = parts.as_slice() {
                // Process information (a debugger check): all zero means not traced.
                return sysctl_answer(uc, &[0u8; KINFO_PROC_SIZE], old, old_length);
            }
            sysctl_unknown(uc, format!("{parts:?}"))
        })
        .unwrap(),
    );
    // struct utsname: five 256-byte strings (bionic uses 65 bytes), using the 64-bit layer's values.
    function(
        "uname",
        handler!(|uc, args| {
            let names = args.u32();
            for (index, text) in extra::uname_fields().iter().enumerate() {
                let field = names + index as u32 * UTSNAME_FIELD_SIZE as u32;
                let mut bytes = [0u8; UTSNAME_FIELD_SIZE];
                let count = text.len().min(UTSNAME_FIELD_SIZE - 1);
                bytes[..count].copy_from_slice(&text.as_bytes()[..count]);
                mem().write_bytes(field, &bytes);
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    // The iOS sandbox lets no app start a process: no shell (system(NULL) is 0), commands get EPERM.
    function(
        "system",
        handler!(|uc, args| {
            if args.u32() == 0 {
                return Ret::U32(0);
            }
            mem().write_u32(uc.get_data().errno_slot, DARWIN_EPERM);
            Ret::U32(u32::MAX)
        })
        .unwrap(),
    );
    // Darwin's _SC_ numbers.
    function(
        "sysconf",
        handler!(|uc, args| {
            let value = match args.i32() {
                3 => unsafe { libc::sysconf(libc::_SC_CLK_TCK) },
                5 => unsafe { libc::sysconf(libc::_SC_OPEN_MAX) },
                29 => PAGE_SIZE as libc::c_long,
                57 => unsafe { libc::sysconf(libc::_SC_NPROCESSORS_CONF) },
                58 => unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) },
                200 => (phone_models::memory_bytes() / 4096) as libc::c_long,
                other => {
                    crate::log!("32-bit sysconf {other}: not known");
                    -1
                }
            };
            Ret::U32(value as u32)
        })
        .unwrap(),
    );
    // Apple Libc routes atexit through __cxa_atexit and runs __cxa_finalize(NULL) on exit; _exit runs none.
    function(
        "atexit",
        handler!(|uc, args| {
            let routine = args.u32();
            let Some(register) = guest_export("__cxa_atexit") else {
                shared().state.at_exit.push((routine, 0));
                return Ret::U32(0);
            };
            match call_guest(uc, register, &[routine, 0, 0]) {
                Ok(result) => Ret::U32(result as u32),
                Err(error) => {
                    stop_with_fault(uc, error);
                    Ret::Void
                }
            }
        })
        .unwrap(),
    );
    function(
        "exit",
        handler!(|uc, args| {
            static FINALIZING: AtomicBool = AtomicBool::new(false);
            let code = args.u32();
            if let Some(finalize) = guest_export("__cxa_finalize") {
                if !FINALIZING.swap(true, Ordering::SeqCst) {
                    if let Err(error) = call_guest(uc, finalize, &[0]) {
                        stop_with_fault(uc, error);
                        return Ret::Void;
                    }
                }
            }
            forward(uc, bionic!("exit"), [code, 0, 0, 0])
        })
        .unwrap(),
    );
    function(
        "clock_gettime",
        handler!(|uc, args| Ret::U32(read_clock(uc, args.u32(), args.u32(), false))).unwrap(),
    );
    function(
        "clock_getres",
        handler!(|uc, args| Ret::U32(read_clock(uc, args.u32(), args.u32(), true))).unwrap(),
    );
    function(
        "clock_gettime_nsec_np",
        handler!(|uc, args| {
            let Some(clock) = mach::host_clock(args.u32()) else {
                mem().write_u32(uc.get_data().errno_slot, DARWIN_EINVAL);
                return Ret::U64(0);
            };
            Ret::U64(mach::host_nanoseconds(clock))
        })
        .unwrap(),
    );
    // RTLD_NOLOAD probes (such as libc++ probing libstdc++) return NULL; other opens forward to bionic.
    function(
        "dlopen",
        handler!(|uc, args| {
            let (name, flags) = (args.u32(), args.u32());
            // Mono looks a game's own functions up in its own list only when it gets exactly this value.
            if name == 0 {
                return Ret::U32(if flags & RTLD_FIRST != 0 {
                    RTLD_MAIN_ONLY
                } else {
                    RTLD_DEFAULT
                });
            }
            if flags & RTLD_NOLOAD != 0 {
                return Ret::U32(0);
            }
            forward(uc, bionic!("dlopen"), [name, flags, 0, 0])
        })
        .unwrap(),
    );
    function(
        "dlclose",
        handler!(|uc, args| {
            let handle = args.u32();
            if matches!(handle, RTLD_DEFAULT | RTLD_MAIN_ONLY) {
                return Ret::U32(0);
            }
            forward(uc, bionic!("dlclose"), [handle, 0, 0, 0])
        })
        .unwrap(),
    );
    // dlsym(handle, name): the program's own names, then (unless only those are asked for) the libraries' and ours.
    function(
        "dlsym",
        handler!(|uc, args| {
            let (handle, name) = (args.u32(), args.u32());
            let name = mem().string(name);
            let own = own_export(&name);
            if handle == RTLD_MAIN_ONLY {
                return Ret::U32(own.unwrap_or(0));
            }
            let address = own
                .or_else(|| guest_export(&name))
                .or_else(|| iphone_32bit::data_address(&name))
                .or_else(|| iphone_32bit::provides_function(&name).then(|| runtime::stub_for(&name)))
                .unwrap_or(0);
            Ret::U32(address)
        })
        .unwrap(),
    );
    // Nanosecond ticks: mach_timebase_info reports 1/1.
    for name in ["mach_absolute_time", "mach_approximate_time"] {
        function(name, handler!(|uc, args| Ret::U64(mach::now_nanos())).unwrap());
    }
    for name in ["mach_continuous_time", "mach_continuous_approximate_time"] {
        function(
            name,
            handler!(|uc, args| Ret::U64(mach::host_nanoseconds(libc::CLOCK_BOOTTIME))).unwrap(),
        );
    }
    function(
        "mach_timebase_info",
        handler!(|uc, args| {
            let info = args.u32();
            mem().write_u32(info, 1);
            mem().write_u32(info + 4, 1);
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "getifaddrs",
        handler!(|uc, args| Ret::U32(interface_list(args.u32()))).unwrap(),
    );
    function(
        "freeifaddrs",
        handler!(|uc, args| {
            let list = args.u32();
            if list != 0 {
                free(list);
            }
            Ret::Void
        })
        .unwrap(),
    );
    function(
        "if_nametoindex",
        handler!(|uc, args| Ret::U32(match mem().string(args.u32()).as_str() {
            "lo0" => 1,
            "en0" => 2,
            _ => 0,
        }))
        .unwrap(),
    );
    function(
        "if_indextoname",
        handler!(|engine, arguments| {
            let (index, output) = (arguments.u32(), arguments.u32());
            let name: &[u8] = match index {
                1 => b"lo0\0",
                2 => b"en0\0",
                _ => {
                    mem().write_u32(engine.get_data().errno_slot, super::darwin_errno(libc::ENXIO) as u32);
                    return Ret::U32(0);
                }
            };
            mem().write_bytes(output, name);
            Ret::U32(output)
        })
        .unwrap(),
    );
    // The program file's basename, matching argv[0].
    function(
        "getprogname",
        handler!(|uc, args| {
            let path = main_image().map_or("", |image| image.2.as_str());
            Ret::U32(cstring_permanent(path.rsplit('/').next().unwrap_or(path)))
        })
        .unwrap(),
    );
    // _NSGetExecutablePath(buffer, uint32_t *size): returns 0, or -1 after storing the required size.
    function(
        "_NSGetExecutablePath",
        handler!(|uc, args| {
            let (buffer, size) = (args.u32(), args.u32());
            let path = main_image().map_or("", |image| image.2.as_str()).as_bytes();
            let needed = path.len() as u32 + 1;
            if mem().read_u32(size) < needed {
                mem().write_u32(size, needed);
                return Ret::U32(u32::MAX);
            }
            mem().write_bytes(buffer, path);
            mem().write_u8(buffer + path.len() as u32, 0);
            Ret::U32(0)
        })
        .unwrap(),
    );
    // mmap(addr, len, prot, flags, fd, off_t offset): translates Darwin MAP_* flags and 64-bit offset.
    function(
        "mmap",
        handler!(|uc, args| {
            let (address, length, protection, flags, descriptor, offset) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u64());
            iphone_32bit::map_darwin_memory(
                uc,
                address,
                length,
                protection,
                flags,
                descriptor,
                offset as u32,
                (offset >> 32) as u32,
            )
        })
        .unwrap(),
    );
    function("madvise", |engine, arguments| {
        const DARWIN_MADV_FREE: i32 = 5;
        let (address, length, advice) = (arguments.u32(), arguments.u32(), arguments.i32());
        let advice = match advice {
            libc::MADV_NORMAL
            | libc::MADV_RANDOM
            | libc::MADV_SEQUENTIAL
            | libc::MADV_WILLNEED
            | libc::MADV_DONTNEED => advice,
            DARWIN_MADV_FREE => libc::MADV_FREE,
            _ => {
                mem().write_u32(engine.get_data().errno_slot, DARWIN_EINVAL);
                return Ret::U32(u32::MAX);
            }
        };
        super::bionic!("madvise")(
            engine,
            &mut arm32_bridge::engine::runtime::Args::new([address, length, advice as u32, 0], 0),
        )
    });
    // reallocf: realloc that frees the original block when reallocation fails.
    function(
        "reallocf",
        handler!(|uc, args| {
            let (block, size) = (args.u32(), args.u32());
            let moved = runtime::heap().realloc(block, size);
            if moved == 0 && block != 0 && size != 0 {
                free(block);
            }
            Ret::U32(moved)
        })
        .unwrap(),
    );
    function(
        "malloc_good_size",
        handler!(|_uc, args| {
            let size = args.u32();
            Ret::U32(size.max(16).saturating_add(15) & !15)
        })
        .unwrap(),
    );
    // Apple keeps a list of registered allocator zones for leak tools and heap reports. Programs
    // register their own zones only for that bookkeeping (JavaScriptCore's FastMalloc zone, for
    // one) and keep allocating through their own code, so the zone is accepted and nothing else
    // changes.
    for name in ["malloc_zone_register", "malloc_zone_unregister"] {
        function(name, handler!(|_uc, _args| Ret::Void).unwrap());
    }
    // perror(prefix): writes "prefix: text\n" for the guest's Darwin errno to stderr.
    function(
        "perror",
        handler!(|uc, args| {
            let prefix = args.u32();
            let text = darwin_strerror(mem().read_u32(uc.get_data().errno_slot) as i32);
            let prefix = if prefix == 0 {
                String::new()
            } else {
                mem().string(prefix)
            };
            let line = if prefix.is_empty() {
                format!("{text}\n")
            } else {
                format!("{prefix}: {text}\n")
            };
            unsafe { libc::write(2, line.as_ptr().cast(), line.len()) };
            Ret::Void
        })
        .unwrap(),
    );
}

fn sysctl_answer(uc: &Uc, value: &[u8], old: u32, old_length: u32) -> Ret {
    let memory = mem();
    if old_length == 0 {
        return Ret::U32(0);
    }
    if old == 0 {
        memory.write_u32(old_length, value.len() as u32);
        return Ret::U32(0);
    }
    if (memory.read_u32(old_length) as usize) < value.len() {
        memory.write_u32(uc.get_data().errno_slot, DARWIN_ENOMEM);
        return Ret::U32(u32::MAX);
    }
    memory.write_bytes(old, value);
    memory.write_u32(old_length, value.len() as u32);
    Ret::U32(0)
}

/// Answers a sysctl key by name using the 64-bit layer with armv7 CPU/page overrides.
fn sysctl_value32(name: &str) -> Option<Vec<u8>> {
    Some(match name {
        "hw.pagesize" => PAGE_SIZE.to_le_bytes().to_vec(),
        "hw.cputype" => CPU_TYPE_ARM.to_le_bytes().to_vec(),
        "hw.cpusubtype" => CPU_SUBTYPE_ARMV7.to_le_bytes().to_vec(),
        // A 32-bit `struct timeval`: the low halves of the 64-bit one's seconds and microseconds.
        "kern.boottime" => {
            let wide = system_information::sysctl_value(name)?;
            [&wide[..4], &wide[8..12]].concat()
        }
        _ => system_information::sysctl_value(name)?,
    })
}

fn sysctl_unknown(uc: &Uc, what: String) -> Ret {
    crate::log!("32-bit sysctl {what}: not known, answered 'no such entry'");
    mem().write_u32(uc.get_data().errno_slot, DARWIN_ENOENT);
    Ret::U32(u32::MAX)
}

/// Builds a single-allocation Darwin `ifaddrs` chain for `lo0` and `en0` (IPv4 and iOS 7+ MAC).
///
/// Darwin's `struct ifaddrs` is seven 32-bit words (`next`, `name`, `flags`, `addr`, `netmask`,
/// `dstaddr`, `data`), and BSD `sockaddr` values begin with a length byte.
fn interface_list(out: u32) -> u32 {
    let block = alloc(IFADDRS_BLOCK_SIZE);
    let memory = mem();
    unsafe { std::ptr::write_bytes(memory.host(block), 0, IFADDRS_BLOCK_SIZE as usize) };
    let names = block + 3 * IFADDRS_NODE_SIZE;
    memory.write_bytes(names, b"lo0\0en0\0");
    let sockaddrs = names + 8;
    let inet = |at: u32, address: [u8; 4]| {
        memory.write_bytes(at, &[16, 2, 0, 0]);
        memory.write_bytes(at + 4, &address);
    };
    inet(sockaddrs, [127, 0, 0, 1]);
    inet(sockaddrs + 16, [255, 0, 0, 0]);
    inet(sockaddrs + 32, [10, 0, 2, 15]);
    inet(sockaddrs + 48, [255, 255, 255, 0]);
    // sockaddr_dl: len, AF_LINK 18, index 2, IFT_ETHER 6, name length 3, address length 6, "en0", MAC.
    let link = sockaddrs + 64;
    memory.write_bytes(link, &[20, 18, 2, 0, 6, 3, 6, 0]);
    memory.write_bytes(link + 8, &[b'e', b'n', b'0', 0x02, 0, 0, 0, 0, 0]);
    let nodes = [
        (
            names,
            IFF_UP | IFF_LOOPBACK | IFF_RUNNING | IFF_MULTICAST,
            sockaddrs,
            sockaddrs + 16,
        ),
        (names + 4, IFF_UP | IFF_BROADCAST | IFF_RUNNING | IFF_MULTICAST, link, 0),
        (
            names + 4,
            IFF_UP | IFF_BROADCAST | IFF_RUNNING | IFF_MULTICAST,
            sockaddrs + 32,
            sockaddrs + 48,
        ),
    ];
    for (i, (name, flags, address, netmask)) in nodes.iter().enumerate() {
        let node = block + i as u32 * IFADDRS_NODE_SIZE;
        let next = if i + 1 < nodes.len() {
            node + IFADDRS_NODE_SIZE
        } else {
            0
        };
        for (j, word) in [next, *name, *flags, *address, *netmask, 0, 0].iter().enumerate() {
            memory.write_u32(node + j as u32 * 4, *word);
        }
    }
    memory.write_u32(out, block);
    0
}

/// Writes the guest's two 32-bit timespec fields using the shared Darwin clock table.
fn read_clock(engine: &Uc, clock: u32, output: u32, resolution: bool) -> u32 {
    let Some(host) = mach::host_clock(clock) else {
        mem().write_u32(engine.get_data().errno_slot, DARWIN_EINVAL);
        return u32::MAX;
    };
    if output == 0 {
        if resolution {
            return 0;
        }
        mem().write_u32(engine.get_data().errno_slot, DARWIN_EFAULT);
        return u32::MAX;
    }
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    let result = unsafe {
        if resolution {
            libc::clock_getres(host, &mut time)
        } else {
            libc::clock_gettime(host, &mut time)
        }
    };
    if result != 0 {
        mem().write_u32(engine.get_data().errno_slot, DARWIN_EINVAL);
        return u32::MAX;
    }
    mem().write_u32(output, time.tv_sec as u32);
    mem().write_u32(output + 4, time.tv_nsec as u32);
    0
}
