//! Unit tests for Darwin 32-bit ABI layouts, packed 64-bit arguments, errno, files, and ctype.
//!
//! Run by `cargo test` via `super::darwin_abi_tests`. Uses `super::test_support`, `super::system`,
//! `crate::apple_system::system_information`, and `arm32_bridge::{engine::{memory, runtime}, iphone_32bit}`.
//!
//! Main parts, in order: stack reclaim and argument-packing tests, Darwin filesystem and directory
//! tests, instruction/math/system/scheduling tests, and locale/poll/ctype/errno/bionic/printf tests.

use arm32_bridge::engine::memory;
use arm32_bridge::engine::runtime::{self, lay_out_arguments, mem, Arg};
use arm32_bridge::iphone_32bit;

use super::system::{RUNE_ALPHA, RUNE_LOWER, RUNE_LOWER_MAP, RUNE_TYPES, RUNE_XDIGIT, STAT_SIZE};
use super::test_support::{alloc, call, call_stub, cstring, errno, setup};
use crate::apple_system::system_information;

#[own_test]
fn host_threads_give_their_guest_stack_back_even_when_android_clears_the_slot_first() {
    // Every dispatch worker takes a 1 MB guest stack and must return it on exit even when
    // Android clears the engine slot before the thread-end hook runs.
    setup();
    for round in 0..300 {
        let ran = std::thread::spawn(|| {
            let _gil = runtime::hold_gil();
            runtime::engine();
            runtime::lose_engine_slot();
        })
        .join();
        assert!(ran.is_ok(), "worker {round} could not get a guest stack");
    }
}

#[own_test]
fn doubles_take_the_next_two_words() {
    // __sincos_stret(struct*, double): the double is in r1:r2, not r2:r3.
    let out = alloc(16);
    let x = 0.5f64.to_bits();
    call("__sincos_stret", [out, x as u32, (x >> 32) as u32, 0xDEAD], &[]);
    assert_eq!(f64::from_bits(mem().read_u64(out)), 0.5f64.sin());
    assert_eq!(f64::from_bits(mem().read_u64(out + 8)), 0.5f64.cos());
    // snprintf(buffer, size, format, double): split between r3 and the first stack word.
    let buffer = alloc(32);
    let format = cstring("%.2f|%d");
    let y = 2.25f64.to_bits();
    call("snprintf", [buffer, 32, format, y as u32], &[(y >> 32) as u32, 7]);
    assert_eq!(mem().string(buffer), "2.25|7");
    // Host calls to guest code pack 64-bit arguments the same way.
    let pair = 0x1111_2222_3333_4444;
    assert_eq!(
        lay_out_arguments(&[Arg::Word(1), Arg::Pair(pair)], true),
        ([1, 0x3333_4444, 0x1111_2222, 0], vec![])
    );
    assert_eq!(
        lay_out_arguments(&[Arg::Word(1), Arg::Word(2), Arg::Word(3), Arg::Pair(pair)], true).1,
        vec![0x1111_2222]
    );
    assert_eq!(
        lay_out_arguments(&[Arg::Word(1), Arg::Pair(pair)], false).0,
        [1, 0, 0x3333_4444, 0x1111_2222]
    );
}

#[own_test]
fn stat_fills_darwins_layout() {
    let path = std::env::temp_dir().join(format!("guest32-stat-{}", std::process::id()));
    std::fs::write(&path, b"12345").unwrap();
    let out = alloc(STAT_SIZE);
    let (result, _) = call("stat", [cstring(path.to_str().unwrap()), out, 0, 0], &[]);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(result, 0);
    assert_eq!(
        mem().read_u16(out + 4) as u32 & 0o170000,
        0o100000,
        "st_mode at 4 says a regular file"
    );
    assert_eq!(mem().read_u64(out + 60), 5, "st_size at 60");
    assert_eq!(mem().read_u32(out + 76), 4096, "st_blksize at 76");
}

#[own_test]
fn statfs_and_statvfs_fill_darwins_layouts() {
    // Darwin armv7 (64-bit inodes): struct statfs is 2168 bytes; struct statvfs is 44 bytes.
    let folder = std::env::temp_dir();
    let host = {
        let path = std::ffi::CString::new(folder.to_str().unwrap()).unwrap();
        let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
        assert_eq!(unsafe { libc::statvfs(path.as_ptr(), &mut stats) }, 0);
        stats
    };
    let host_total = host.f_blocks as u64 * host.f_frsize as u64;
    let close = |bytes: u64| bytes.abs_diff(host_total) <= host_total / 100;
    let out = alloc(2168 + 4);
    mem().write_u32(out + 2168, 0xFEED_F00D);
    assert_eq!(call("statfs", [cstring(folder.to_str().unwrap()), out, 0, 0], &[]).0, 0);
    let block = mem().read_u32(out) as u64;
    assert!(
        block > 0 && close(mem().read_u64(out + 8) * block),
        "f_bsize at 0 and f_blocks at 8 give the disk size"
    );
    assert!(mem().read_u64(out + 24) <= mem().read_u64(out + 8), "f_bavail at 24");
    assert_eq!(mem().string(out + 72), "hfs", "f_fstypename at 72");
    assert_eq!(mem().string(out + 88), "/private/var", "f_mntonname at 88");
    assert_eq!(mem().read_u32(out + 2168), 0xFEED_F00D, "nothing past 2168 bytes");
    let descriptor = unsafe {
        libc::open(
            std::ffi::CString::new(folder.to_str().unwrap()).unwrap().as_ptr(),
            libc::O_RDONLY,
        )
    };
    assert_eq!(call("fstatfs", [descriptor as u32, out, 0, 0], &[]).0, 0);
    unsafe { libc::close(descriptor) };
    assert_eq!(mem().string(out + 72), "hfs");

    let out = alloc(44 + 4);
    mem().write_u32(out + 44, 0xFEED_F00D);
    assert_eq!(
        call("statvfs", [cstring(folder.to_str().unwrap()), out, 0, 0], &[]).0,
        0
    );
    let fragment = mem().read_u32(out + 4) as u64;
    assert!(
        fragment > 0 && close(mem().read_u32(out + 8) as u64 * fragment),
        "f_frsize at 4 and f_blocks at 8"
    );
    assert!(mem().read_u32(out + 16) <= mem().read_u32(out + 8), "f_bavail at 16");
    assert_eq!(mem().read_u32(out + 44), 0xFEED_F00D, "nothing past 44 bytes");
    assert_eq!(
        call("statvfs", [cstring("/no/such/folder"), out, 0, 0], &[]).0 as i32,
        -1
    );
    assert_eq!(errno(), 2, "ENOENT");
}

#[own_test]
fn directories_list_with_darwins_dirent() {
    // struct dirent (64-bit inodes): d_ino 0, d_seekoff 8, d_reclen 16, d_namlen 18, d_type 20, d_name 21.
    let folder = std::env::temp_dir().join(format!("guest32-dir-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    std::fs::write(folder.join("a.txt"), b"x").unwrap();
    let directory = call("opendir", [cstring(folder.to_str().unwrap()), 0, 0, 0], &[]).0;
    assert_ne!(directory, 0);
    let read_all = || {
        let mut names = Vec::new();
        loop {
            let entry = call("readdir", [directory, 0, 0, 0], &[]).0;
            if entry == 0 {
                break;
            }
            let name = mem().string(entry + 21);
            assert_eq!(mem().read_u16(entry + 18) as usize, name.len(), "d_namlen");
            assert!(mem().read_u16(entry + 16) as usize > 21 + name.len(), "d_reclen");
            assert_ne!(mem().read_u64(entry), 0, "d_ino");
            names.push((name, mem().read_u8(entry + 20)));
        }
        names.sort();
        names
    };
    let expected = vec![
        (".".to_string(), 4),
        ("..".to_string(), 4),
        ("a.txt".to_string(), 8),
        ("sub".to_string(), 4),
    ];
    assert_eq!(read_all(), expected, "DT_DIR 4, DT_REG 8");
    call("rewinddir", [directory, 0, 0, 0], &[]);
    let (entry, result) = (alloc(1048), alloc(4));
    assert_eq!(call("readdir_r", [directory, entry, result, 0], &[]).0, 0);
    assert_eq!(mem().read_u32(result), entry, "readdir_r fills the caller's entry");
    assert_eq!(read_all().len(), 3, "the rest after rewinding");
    assert_eq!(call("readdir_r", [directory, entry, result, 0], &[]).0, 0);
    assert_eq!(mem().read_u32(result), 0, "NULL at the end");
    assert_eq!(call("closedir", [directory, 0, 0, 0], &[]).0, 0);
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(call("opendir", [cstring("/no/such/folder"), 0, 0, 0], &[]).0, 0);
    assert_eq!(errno(), 2, "ENOENT");
}

#[own_test]
fn packed_byte_extends_translate() {
    // UXTB16/SXTB16/UXTAB16/SXTAB16, Thumb-2 and ARM: bytes 0 and 2 of rotated Rm expand to halfwords.
    setup();
    let thumb = |instruction: [u16; 2]| {
        let address = alloc(8);
        for (i, half) in [instruction[0], instruction[1], 0x4770].iter().enumerate() {
            mem().write_bytes(address + i as u32 * 2, &half.to_le_bytes()); // ...; bx lr
        }
        address | 1
    };
    let arm = |instruction: u32| {
        let address = alloc(8);
        mem().write_u32(address, instruction);
        mem().write_u32(address + 4, 0xE12F_FF1E); // bx lr
        address
    };
    let (x, addend) = (0x80F1_7F82u32, 0x0001_FFFFu32);
    let cases = [
        ("uxtb16 r0, r0", [0xFA3F, 0xF080], 0xE6CF_0070, 0x00F1_0082u32),
        ("sxtb16 r0, r0", [0xFA2F, 0xF080], 0xE68F_0070, 0xFFF1_FF82),
        ("uxtab16 r0, r1, r0", [0xFA31, 0xF080], 0xE6C1_0070, 0x00F2_0081),
        ("sxtab16 r0, r1, r0", [0xFA21, 0xF080], 0xE681_0070, 0xFFF2_FF81),
        ("uxtb16 r0, r0, ror #8", [0xFA3F, 0xF090], 0xE6CF_0470, 0x0080_007F),
    ];
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    for (name, thumb_form, arm_form, expected) in cases {
        let got = runtime::call_guest(uc, thumb(thumb_form), &[x, addend]).unwrap() as u32;
        assert_eq!(got, expected, "Thumb {name}: {got:#010x}");
        let got = runtime::call_guest(uc, arm(arm_form), &[x, addend]).unwrap() as u32;
        assert_eq!(got, expected, "ARM {name}: {got:#010x}");
    }
}

#[own_test]
fn fmax_and_fmin_take_doubles_and_skip_nan() {
    // Doubles in r0:r1 and r2:r3 (softfp), result in r0:r1.
    let both = |name: &str, x: f64, y: f64| {
        let (x, y) = (x.to_bits(), y.to_bits());
        let (low, high) = call(name, [x as u32, (x >> 32) as u32, y as u32, (y >> 32) as u32], &[]);
        f64::from_bits(low as u64 | (high as u64) << 32)
    };
    assert_eq!(both("fmax", 1.5, -2.0), 1.5);
    assert_eq!(both("fmin", 1.5, -2.0), -2.0);
    assert_eq!(both("fmax", f64::NAN, 3.0), 3.0, "NaN loses");
    assert_eq!(both("fmin", -4.0, f64::NAN), -4.0);
}

#[own_test]
fn system_has_no_shell_as_in_the_ios_sandbox() {
    assert_eq!(call("system", [0; 4], &[]).0, 0, "system(NULL): no command processor");
    assert_eq!(call("system", [cstring("ls"), 0, 0, 0], &[]).0 as i32, -1);
    assert_eq!(errno(), 1, "EPERM: apps may not start processes");
}

#[own_test]
fn uname_fills_darwins_five_256_byte_fields() {
    let names = alloc(5 * 256);
    assert_eq!(call("uname", [names, 0, 0, 0], &[]).0, 0);
    assert_eq!(mem().string(names), "Darwin", "sysname");
    assert!(mem().string(names + 2 * 256).starts_with("14."), "release at 512");
    assert!(
        mem().string(names + 3 * 256).starts_with("Darwin Kernel Version"),
        "version at 768"
    );
    assert_eq!(
        mem().string(names + 4 * 256),
        system_information::device_model(),
        "machine at 1024, as hw.machine"
    );
}

#[own_test]
fn scheduling_uses_darwins_policies_and_priorities() {
    // Darwin: SCHED_OTHER 1, SCHED_RR 2, SCHED_FIFO 4; priorities 15-47 (31 default).
    for policy in [1, 2, 4] {
        assert_eq!(call("sched_get_priority_min", [policy, 0, 0, 0], &[]).0, 15);
        assert_eq!(call("sched_get_priority_max", [policy, 0, 0, 0], &[]).0, 47);
    }
    let (attributes, policy, parameters) = (alloc(40), alloc(4), alloc(8));
    assert_eq!(call("pthread_attr_init", [attributes, 0, 0, 0], &[]).0, 0);
    call("pthread_attr_getschedpolicy", [attributes, policy, 0, 0], &[]);
    call("pthread_attr_getschedparam", [attributes, parameters, 0, 0], &[]);
    assert_eq!(
        (mem().read_u32(policy), mem().read_u32(parameters)),
        (1, 31),
        "SCHED_OTHER at 31 by default"
    );
    assert_eq!(call("pthread_attr_setschedpolicy", [attributes, 4, 0, 0], &[]).0, 0);
    assert_eq!(
        call("pthread_attr_setschedpolicy", [attributes, 3, 0, 0], &[]).0,
        22,
        "no policy 3: EINVAL"
    );
    mem().write_u32(parameters, 40);
    assert_eq!(
        call("pthread_attr_setschedparam", [attributes, parameters, 0, 0], &[]).0,
        0
    );
    mem().write_u32(parameters, 0);
    call("pthread_attr_getschedpolicy", [attributes, policy, 0, 0], &[]);
    call("pthread_attr_getschedparam", [attributes, parameters, 0, 0], &[]);
    assert_eq!((mem().read_u32(policy), mem().read_u32(parameters)), (4, 40));

    let (me, _) = call("pthread_self", [0; 4], &[]);
    assert_eq!(call("pthread_getschedparam", [me, policy, parameters, 0], &[]).0, 0);
    assert_eq!(
        (mem().read_u32(policy), mem().read_u32(parameters)),
        (1, 31),
        "a normal host thread"
    );
    mem().write_u32(parameters, 46);
    assert_eq!(call("pthread_setschedparam", [me, 2, parameters, 0], &[]).0, 0);
    mem().write_u32(parameters, 50);
    assert_eq!(
        call("pthread_setschedparam", [me, 2, parameters, 0], &[]).0,
        22,
        "above 47: EINVAL"
    );
    assert_eq!(call("pthread_getschedparam", [me, policy, parameters, 0], &[]).0, 0);
    assert_eq!(
        (mem().read_u32(policy), mem().read_u32(parameters)),
        (2, 46),
        "what the thread was given"
    );
    // A nonexistent thread yields ESRCH without modifying outputs.
    let gone = 0x7FFF_FFF0;
    mem().write_u32(policy, 0xAAAA);
    assert_eq!(
        call("pthread_getschedparam", [gone, policy, parameters, 0], &[]).0,
        3,
        "ESRCH"
    );
    assert_eq!(mem().read_u32(policy), 0xAAAA, "left alone");
    mem().write_u32(parameters, 40);
    assert_eq!(
        call("pthread_setschedparam", [gone, 2, parameters, 0], &[]).0,
        3,
        "ESRCH"
    );
}

#[own_test]
fn mbrtowc_keeps_partial_character_in_its_state() {
    // UTF-8 é (C3 A9) fed one byte at a time stores state in mbstate_t (128 bytes on Darwin).
    let (out, state, text) = (alloc(4), alloc(128), alloc(4));
    mem().write_bytes(state, &[0; 128]);
    mem().write_bytes(text, &[0xC3, 0xA9, 0x41, 0]);
    assert_eq!(
        call("mbrtowc", [out, text, 1, state], &[]).0,
        u32::MAX - 1,
        "incomplete"
    );
    assert_ne!(mem().read_u32(state), 0, "the first byte is kept");
    assert_eq!(call("mbrtowc", [out, text + 1, 3, state], &[]).0, 1);
    assert_eq!(mem().read_u32(out), 0xE9, "é");
    assert_eq!(mem().read_u32(state), 0, "back to the start");
    assert_eq!(call("mbrtowc", [out, text + 2, 2, state], &[]).0, 1);
    assert_eq!(mem().read_u32(out), 0x41);
    // A NULL state uses the function's internal state.
    assert_eq!(call("mbrtowc", [out, text, 1, 0], &[]).0, u32::MAX - 1);
    assert_eq!(call("mbrtowc", [out, text + 1, 1, 0], &[]).0, 1);
    assert_eq!(mem().read_u32(out), 0xE9);
    // An invalid continuation byte returns EILSEQ and resets state.
    assert_eq!(call("mbrtowc", [out, text, 1, state], &[]).0, u32::MAX - 1);
    assert_eq!(call("mbrtowc", [out, text + 2, 1, state], &[]).0, u32::MAX);
    assert_eq!(errno(), 92, "Darwin's EILSEQ");
    assert_eq!(mem().read_u32(state), 0);
    // mbrlen_l keeps partial state the same way.
    assert_eq!(call("mbrlen_l", [text, 1, state, 0], &[]).0, u32::MAX - 1);
    assert_eq!(call("mbrlen_l", [text + 1, 1, state, 0], &[]).0, 1);
}

#[own_test]
fn poll_and_ioctl_use_darwins_numbers() {
    // GNU libstdc++'s filebuf queries ioctl(FIONREAD) and poll to check readable bytes.
    let mut descriptors = [0i32; 2];
    assert_eq!(unsafe { libc::pipe(descriptors.as_mut_ptr()) }, 0);
    assert_eq!(unsafe { libc::write(descriptors[1], b"abc".as_ptr().cast(), 3) }, 3);
    let count = alloc(4);
    assert_eq!(
        call("ioctl", [descriptors[0] as u32, 0x4004_667F, count, 0], &[]).0,
        0,
        "Darwin's FIONREAD"
    );
    assert_eq!(mem().read_u32(count), 3);
    assert_eq!(
        call("ioctl", [descriptors[0] as u32, 0x4004_7400, count, 0], &[]).0 as i32,
        -1
    );
    assert_eq!(errno(), 25, "ENOTTY for an unknown request");
    // { fd, events, revents } x2: POLLIN|POLLWRBAND (Darwin 0x100) and POLLOUT.
    let list = alloc(16);
    for (i, (descriptor, events)) in [(descriptors[0], 0x101u32), (descriptors[1], 0x4)]
        .into_iter()
        .enumerate()
    {
        mem().write_u32(list + i as u32 * 8, descriptor as u32);
        mem().write_u32(list + i as u32 * 8 + 4, events);
    }
    assert_eq!(call("poll", [list, 2, 0, 0], &[]).0, 2);
    assert_eq!(mem().read_u16(list + 6), 0x1, "readable");
    assert_eq!(
        mem().read_u16(list + 14),
        0x4,
        "writable: Darwin's POLLOUT, not Linux's POLLOUT|POLLWRNORM"
    );
    unsafe { libc::close(descriptors[0]) };
    unsafe { libc::close(descriptors[1]) };
}

#[own_test]
fn ctype_tables_sit_where_inline_code_reads_them() {
    setup();
    let locale = super::data_address("_DefaultRuneLocale").expect("_DefaultRuneLocale is registered");
    let letter = mem().read_u32(locale + RUNE_TYPES + 4 * b'a' as u32);
    assert_eq!(
        letter & (RUNE_ALPHA | RUNE_LOWER | RUNE_XDIGIT),
        RUNE_ALPHA | RUNE_LOWER | RUNE_XDIGIT
    );
    assert_eq!(letter & 0xff, 10, "hex digit value in low byte");
    assert_eq!(mem().read_u32(locale + RUNE_LOWER_MAP + 4 * b'Z' as u32), b'z' as u32);
    assert_eq!(call("__maskrune", [0x263A, RUNE_ALPHA, 0, 0], &[]).0, 0);
}

#[own_test]
fn errno_uses_darwins_numbers() {
    let base = std::env::temp_dir().join(format!("guest32-errno-{}", std::process::id()));
    let (from, to) = (base.join("from"), base.join("to"));
    std::fs::create_dir_all(&from).unwrap();
    std::fs::create_dir_all(to.join("inside")).unwrap();
    let (result, _) = call(
        "rename",
        [cstring(from.to_str().unwrap()), cstring(to.to_str().unwrap()), 0, 0],
        &[],
    );
    let error = errno();
    std::fs::remove_dir_all(&base).unwrap();
    assert_eq!(result as i32, -1);
    assert_eq!(error, 66, "ENOTEMPTY is 66 on Darwin (39 on Linux)");
}

#[own_test]
fn unknown_data_is_zeroed_memory_that_names_itself_when_called() {
    // Only reached through pointers, so treated as data; calling it still hits a named stand-in.
    setup();
    let address = iphone_32bit::unknown_data("glMadeUpEntryPoint");
    assert!(mem().bytes(address, 64).iter().all(|&byte| byte == 0));
    assert!(memory::in_stub_area(address), "a call to it reaches a stand-in");
    let slot = (address - memory::stub_base()) / 8;
    assert_eq!(runtime::stub(slot).map(|stub| stub.name), Some("glMadeUpEntryPoint"));
    assert_eq!(
        iphone_32bit::unknown_data("glMadeUpEntryPoint"),
        address,
        "one block per name"
    );
}

#[own_test]
fn bionic_library_calls_keep_androids_rules() {
    // Built-in libz uses bionic's ABI: lseek64 aligns its off64_t into r2:r3 and uses Linux errno.
    let base = std::env::temp_dir().join(format!("guest32-bionic-{}", std::process::id()));
    std::fs::create_dir_all(base.join("full/inside")).unwrap();
    let file = base.join("data");
    std::fs::write(&file, [7u8; 2000]).unwrap();
    let descriptor = call_stub("bionic:open", [cstring(file.to_str().unwrap()), 0, 0, 0], &[]).0;
    assert_eq!(
        call_stub("bionic:lseek64", [descriptor, 0xDEAD, 1024, 0], &[0]),
        (1024, 0)
    );
    call_stub("bionic:close", [descriptor, 0, 0, 0], &[]);
    // Linux errno: ENOTEMPTY is 39 (Darwin is 66).
    assert_eq!(
        call_stub(
            "bionic:rmdir",
            [cstring(base.join("full").to_str().unwrap()), 0, 0, 0],
            &[]
        )
        .0 as i32,
        -1
    );
    assert_eq!(errno(), 39);
    // Handlers that inspect current_call see the unprefixed name.
    let stream = call_stub(
        "bionic:fopen",
        [cstring(file.to_str().unwrap()), cstring("r"), 0, 0],
        &[],
    )
    .0;
    call_stub("bionic:fseek", [stream, 0, 2, 0], &[]);
    assert_eq!(call_stub("bionic:fgetc", [stream, 0, 0, 0], &[]).0 as i32, -1);
    assert_ne!(
        call_stub("bionic:feof", [stream, 0, 0, 0], &[]).0,
        0,
        "at the end of the file"
    );
    call_stub("bionic:fclose", [stream, 0, 0, 0], &[]);
    std::fs::remove_dir_all(&base).unwrap();
    // Apple calls keep Apple's packed pair rules.
    let x = 0.25f64.to_bits();
    let out = alloc(16);
    call("__sincos_stret", [out, x as u32, (x >> 32) as u32, 0], &[]);
    assert_eq!(f64::from_bits(mem().read_u64(out)), 0.25f64.sin());
}

#[own_test]
fn checked_printf_stops_at_the_object_size() {
    // __sprintf_chk(buffer, flags, object_size, format, ...): faults instead of overflowing.
    let buffer = alloc(16);
    mem().write_bytes(buffer, &[0xEE; 16]);
    call("__sprintf_chk", [buffer, 0, 4, cstring("%s")], &[cstring("abcdef")]);
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let fault = uc.get_data_mut().fault.take();
    assert!(fault.is_some_and(|message| message.contains("overflow")), "stopped");
    assert_eq!(
        mem().bytes(buffer + 4, 12),
        [0xEE; 12],
        "nothing written past the object"
    );
    drop(_gil);
    // __snprintf_chk with max length larger than object_size also stops.
    call("__snprintf_chk", [buffer, 8, 0, 4], &[cstring("%s"), cstring("ab")]);
    let _gil = runtime::hold_gil();
    assert!(
        runtime::engine().get_data_mut().fault.take().is_some(),
        "max length larger than the object stops"
    );
}
