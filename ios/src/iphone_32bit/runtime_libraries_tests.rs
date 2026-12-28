//! Unit tests for 32-bit CommonCrypto, embedded C++ runtime, zlib `r9` safety, and startup tables.
//!
//! Run by `cargo test` via `super::runtime_libraries_tests`. Uses `super::test_support`,
//! `super::objects::{bridge, wire}`, `crate::apple::core_data::crypto`, and
//! `arm32_bridge::{engine::{elf, runtime}, iphone_32bit}`.
//!
//! Main parts, in order: CommonCrypto streaming cryptor tests, embedded `libc++`/`libstdc++`
//! checks, zlib `r9`-preservation round-trip, exit/clock/TLS/mutex tests, registration uniqueness,
//! block-class replacement, and fast-allocator verification.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Once;

use arm32_bridge::engine::elf;
use arm32_bridge::engine::runtime::{self, mem, ArgSource, Args, GuestCpu, Handler, Ret, Uc};
use arm32_bridge::iphone_32bit;

use super::objects::bridge::Special;
use super::objects::wire::{replace_block_classes, test_bridge};
use super::test_support::{alloc, call, cstring, cxx, guest_export, program_import, setup};
use crate::apple::core_data::crypto;

#[own_test]
fn streaming_cryptor_round_trip() {
    // AES-128 CBC with PKCS7 padding (options 1), fed in two chunks each way.
    let (key, init_vector) = (alloc(16), alloc(16));
    mem().write_bytes(key, &[7; 16]);
    mem().write_bytes(init_vector, &[9; 16]);
    let plain: Vec<u8> = (0..40u8).collect();
    let input = alloc(48);
    mem().write_bytes(input, &plain);
    let crypt = |decrypt: u32, input: u32, length: u32, out: u32| -> u32 {
        let reference = alloc(4);
        assert_eq!(
            call("CCCryptorCreate", [decrypt, 0, 1, key], &[16, init_vector, reference]).0,
            0
        );
        let cryptor = mem().read_u32(reference);
        let moved = alloc(4);
        let half = length / 2;
        assert_eq!(call("CCCryptorUpdate", [cryptor, input, half, out], &[64, moved]).0, 0);
        let mut total = mem().read_u32(moved);
        assert_eq!(
            call(
                "CCCryptorUpdate",
                [cryptor, input + half, length - half, out + total],
                &[64, moved]
            )
            .0,
            0
        );
        total += mem().read_u32(moved);
        // Too little room for the final block: kCCBufferTooSmall.
        assert_eq!(
            call("CCCryptorFinal", [cryptor, out + total, 0, moved], &[]).0 as i32,
            -4301
        );
        assert_eq!(call("CCCryptorFinal", [cryptor, out + total, 64, moved], &[]).0, 0);
        total += mem().read_u32(moved);
        assert_eq!(call("CCCryptorRelease", [cryptor, 0, 0, 0], &[]).0, 0);
        total
    };
    let encrypted = alloc(64);
    let length = crypt(0, input, 40, encrypted);
    let expected = crypto::crypt(false, 0, 1, &[7; 16], Some(&[9; 16]), &plain).unwrap();
    assert_eq!(mem().bytes(encrypted, length as usize), &expected[..]);
    let decrypted = alloc(64);
    let length = crypt(1, encrypted, length, decrypted);
    assert_eq!(mem().bytes(decrypted, length as usize), &plain[..]);
}

#[own_test]
fn cryptor_final_measures_the_unpadded_output() {
    // One plaintext byte with AES-CBC PKCS7 padding produces one 16-byte cipher block.
    let (key, init_vector) = (alloc(16), alloc(16));
    mem().write_bytes(key, &[7; 16]);
    mem().write_bytes(init_vector, &[9; 16]);
    let cipher = crypto::crypt(false, 0, 1, &[7; 16], Some(&[9; 16]), &[0x5A]).unwrap();
    let input = alloc(16);
    mem().write_bytes(input, &cipher);
    let decrypt = || {
        let reference = alloc(4);
        assert_eq!(
            call("CCCryptorCreate", [1, 0, 1, key], &[16, init_vector, reference]).0,
            0
        );
        let cryptor = mem().read_u32(reference);
        let moved = alloc(4);
        assert_eq!(
            call("CCCryptorUpdate", [cryptor, input, 16, alloc(16)], &[16, moved]).0,
            0
        );
        assert_eq!(mem().read_u32(moved), 0, "the block is held back for Final");
        (cryptor, moved)
    };
    // Final with room for the single unpadded byte it returns.
    let (cryptor, moved) = decrypt();
    let out = alloc(4);
    assert_eq!(call("CCCryptorFinal", [cryptor, out, 1, moved], &[]).0, 0);
    assert_eq!((mem().read_u32(moved), mem().read_u8(out)), (1, 0x5A));
    // Zero room returns kCCBufferTooSmall while preserving state for retry.
    let (cryptor, moved) = decrypt();
    assert_eq!(call("CCCryptorFinal", [cryptor, out, 0, moved], &[]).0 as i32, -4301);
    mem().write_u8(out, 0);
    assert_eq!(call("CCCryptorFinal", [cryptor, out, 16, moved], &[]).0, 0);
    assert_eq!((mem().read_u32(moved), mem().read_u8(out)), (1, 0x5A));
}

#[own_test]
fn reset_cryptor_starts_again_from_the_new_iv() {
    // AES-128 CBC without padding: one block, reset to another IV, then the same block.
    let (key, init_vector, other_vector) = (alloc(16), alloc(16), alloc(16));
    mem().write_bytes(key, &[7; 16]);
    mem().write_bytes(init_vector, &[9; 16]);
    mem().write_bytes(other_vector, &[3; 16]);
    let (input, out, moved, reference) = (alloc(16), alloc(16), alloc(4), alloc(4));
    mem().write_bytes(input, &[0x42; 16]);
    assert_eq!(
        call("CCCryptorCreate", [0, 0, 0, key], &[16, init_vector, reference]).0,
        0
    );
    let cryptor = mem().read_u32(reference);
    assert_eq!(call("CCCryptorUpdate", [cryptor, input, 16, out], &[16, moved]).0, 0);
    // Reset with a new IV drops pending input and restarts CBC chaining.
    assert_eq!(call("CCCryptorUpdate", [cryptor, input, 5, out], &[16, moved]).0, 0);
    assert_eq!(call("CCCryptorReset", [cryptor, other_vector, 0, 0], &[]).0, 0);
    assert_eq!(call("CCCryptorUpdate", [cryptor, input, 16, out], &[16, moved]).0, 0);
    let expected = crypto::crypt(false, 0, 0, &[7; 16], Some(&[3; 16]), &[0x42; 16]).unwrap();
    assert_eq!((mem().read_u32(moved), mem().bytes(out, 16)), (16, &expected[..]));
    // A NULL IV resets to all zeros.
    assert_eq!(call("CCCryptorReset", [cryptor, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("CCCryptorUpdate", [cryptor, input, 16, out], &[16, moved]).0, 0);
    let expected = crypto::crypt(false, 0, 0, &[7; 16], Some(&[0; 16]), &[0x42; 16]).unwrap();
    assert_eq!(mem().bytes(out, 16), &expected[..]);
    assert_eq!(
        call("CCCryptorReset", [alloc(4), 0, 0, 0], &[]).0 as i32,
        -4300,
        "not a cryptor: kCCParamError"
    );
    call("CCCryptorRelease", [cryptor, 0, 0, 0], &[]);
}

#[own_test]
fn cxx_runtime_imports_are_all_provided() {
    cxx();
    assert_eq!(iphone_32bit::missing_library_imports(), Vec::<String>::new());
}

#[own_test]
fn cxx_runtime_checks_pass_on_this_libc() {
    // Runs guest32-cxx/test/cxxtest.cpp against this layer's C stand-ins.
    fn no_locks_counted(_uc: &mut Uc, _args: &mut Args) -> Ret {
        Ret::U32(0)
    }
    cxx();
    iphone_32bit::register_function("testc_mutexes_held", no_locks_counted);
    let path = Path::new(env!("GUEST32_CXX_OUT_DIR")).join("test/libcxxtest.so");
    let bytes = std::fs::read(&path)
        .unwrap_or_else(|error| panic!("{}: {error} (run guest32-cxx/build.sh test)", path.display()));
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let index = elf::open_bytes(uc, "libcxxtest.so", &bytes, true).unwrap();
    let run_all = elf::with_loader(|loader| loader.libraries[index].export(uc, "run_all")).unwrap();
    let failed = runtime::call_guest(uc, run_all, &[]).unwrap() as u32;
    assert_eq!(failed, 0, "run_all: one bit per failed check");
}

#[own_test]
fn cxx_runtime_gnu_checks_pass_on_this_libc() {
    // Runs guest32-cxx/test/gnutest.cc (GCC 4.2.1 libstdc++ compatibility) on this layer's libc.
    cxx();
    let path = Path::new(env!("GUEST32_CXX_OUT_DIR")).join("test/libgnutest.so");
    let bytes = std::fs::read(&path)
        .unwrap_or_else(|error| panic!("{}: {error} (run guest32-cxx/build.sh test)", path.display()));
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let index = elf::open_bytes(uc, "libgnutest.so", &bytes, true).unwrap();
    let run_all = elf::with_loader(|loader| loader.libraries[index].export(uc, "gnu_run_all")).unwrap();
    let failed = runtime::call_guest(uc, run_all, &[]).unwrap() as u32;
    assert_eq!(failed, 0, "gnu_run_all: one bit per failed check");
}

#[own_test]
fn cxx_runtime_keeps_nothing_in_register_nine_across_game_code() {
    // Apple armv7 callers may clobber r9, so libc++ must not hold live state in r9 across callbacks.
    static SCRATCH: AtomicU32 = AtomicU32::new(0);
    fn overflow(uc: &mut Uc, args: &mut Args) -> Ret {
        let (this, character) = (args.u32(), args.u32());
        let out = mem().read_u32(this + 0x20);
        mem().write_u8(out, character as u8);
        mem().write_u32(this + 0x18, out + 1); // pptr
        mem().write_u32(this + 0x1c, out + 32); // epptr
        uc.set_reg(9, SCRATCH.load(Ordering::SeqCst) - 1);
        Ret::U32(character)
    }
    cxx();
    iphone_32bit::register_function("test_overflow_changing_r9", overflow);
    SCRATCH.store(cstring("###########################"), Ordering::SeqCst);
    // basic_streambuf<char>: vtable, locale, eback/gptr/egptr, pbase/pptr/epptr; +0x20 holds out.
    let (vtable, buffer, out) = (alloc(0x40), alloc(0x24), alloc(64));
    for offset in (0..0x40).step_by(4) {
        mem().write_u32(vtable + offset, 0);
    }
    mem().write_u32(vtable + 0x34, runtime::stub_for("test_overflow_changing_r9"));
    for offset in (0..0x20).step_by(4) {
        mem().write_u32(buffer + offset, 0);
    }
    mem().write_u32(buffer, vtable);
    mem().write_u32(buffer + 0x20, out);
    let text = "hello, world";
    let source = cstring(text);
    let xsputn = guest_export("_ZNSt3__115basic_streambufIcNS_11char_traitsIcEEE6xsputnEPKci");
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let written = runtime::call_guest(uc, xsputn, &[buffer, source, text.len() as u32]).unwrap() as u32;
    assert_eq!(written, text.len() as u32);
    assert_eq!(mem().bytes(out, text.len()), text.as_bytes());
}

#[own_test]
fn zlib_keeps_nothing_in_register_nine_across_game_callbacks() {
    // Android's libz keeps live values in r9 across zalloc/zfree/in/out; wrapped callbacks must restore it.
    const CHANGED_REGISTER_NINE: u32 = 24;
    fn zalloc(uc: &mut Uc, args: &mut Args) -> Ret {
        let (_opaque, items, size) = (args.u32(), args.u32(), args.u32());
        let bytes = items as u64 * size as u64;
        let address = if bytes > 1 << 24 { 0 } else { super::alloc(bytes as u32) };
        if address != 0 {
            mem().write_bytes(address, &vec![0; bytes as usize]);
        }
        uc.set_reg(9, CHANGED_REGISTER_NINE);
        Ret::U32(address)
    }
    fn zfree(uc: &mut Uc, args: &mut Args) -> Ret {
        let (_opaque, address) = (args.u32(), args.u32());
        super::free(address);
        uc.set_reg(9, CHANGED_REGISTER_NINE);
        Ret::Void
    }
    // in(descriptor { data, length }, &next): returns the whole buffer at once.
    fn input(uc: &mut Uc, args: &mut Args) -> Ret {
        let (descriptor, next) = (args.u32(), args.u32());
        let length = mem().read_u32(descriptor + 4);
        mem().write_u32(next, mem().read_u32(descriptor));
        mem().write_u32(descriptor + 4, 0);
        uc.set_reg(9, CHANGED_REGISTER_NINE);
        Ret::U32(length)
    }
    // out(descriptor { output, written }, data, length): appends decoded bytes.
    fn output(uc: &mut Uc, args: &mut Args) -> Ret {
        let (descriptor, data, length) = (args.u32(), args.u32(), args.u32());
        let written = mem().read_u32(descriptor + 4);
        let bytes = mem().bytes(data, length as usize).to_vec();
        mem().write_bytes(mem().read_u32(descriptor) + written, &bytes);
        mem().write_u32(descriptor + 4, written + length);
        uc.set_reg(9, CHANGED_REGISTER_NINE);
        Ret::U32(0)
    }
    setup();
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _gil = runtime::hold_gil();
        super::zlib::open(runtime::engine()).expect("libz loads");
    });
    let handlers: [(&str, Handler); 4] = [
        ("test_zalloc_changing_r9", zalloc),
        ("test_zfree_changing_r9", zfree),
        ("test_in_changing_r9", input),
        ("test_out_changing_r9", output),
    ];
    for (name, handler) in handlers {
        iphone_32bit::register_function(name, handler);
    }
    let text: Vec<u8> = (0..20000u32)
        .map(|i| b"zlib keeps r9? "[(i % 15) as usize] ^ (i / 997) as u8)
        .collect();
    let length = text.len() as u32;
    let plain = alloc(length);
    mem().write_bytes(plain, &text);
    let version = cstring("1.2.11");
    // z_stream (56 bytes): next_in 0, avail_in 4, next_out 0xc, avail_out 0x10, total_out 0x14, zalloc 0x20, zfree 0x24.
    let stream = || {
        let stream = alloc(56);
        mem().write_bytes(stream, &[0; 56]);
        mem().write_u32(stream + 0x20, runtime::stub_for("test_zalloc_changing_r9"));
        mem().write_u32(stream + 0x24, runtime::stub_for("test_zfree_changing_r9"));
        stream
    };
    let (deflating, inflating, back) = (stream(), stream(), stream());
    let (packed, unpacked, unpacked_back, window) = (alloc(length + 64), alloc(length), alloc(length), alloc(1 << 15));
    let (input_descriptor, output_descriptor) = (alloc(8), alloc(8));
    let (input_stub, output_stub) = (
        runtime::stub_for("test_in_changing_r9"),
        runtime::stub_for("test_out_changing_r9"),
    );
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    let mut zlib =
        |name: &str, args: &[u32]| runtime::call_guest(uc, program_import(name), args).unwrap() as u32 as i32;
    let raw = (-15i32) as u32;

    assert_eq!(
        zlib("deflateInit2_", &[deflating, 6, 8, raw, 8, 0, version, 56]),
        0,
        "deflateInit2_ (-4: memLevel lost)"
    );
    for (offset, value) in [(0, plain), (4, length), (0xc, packed), (0x10, length + 64)] {
        mem().write_u32(deflating + offset, value);
    }
    assert_eq!(zlib("deflate", &[deflating, 4]), 1, "deflate finishes");
    let packed_length = mem().read_u32(deflating + 0x14);
    assert_eq!(zlib("deflateEnd", &[deflating]), 0);

    // Inflate in 1000-byte slices so inflate exercises updatewindow.
    assert_eq!(zlib("inflateInit2_", &[inflating, raw, version, 56]), 0);
    mem().write_u32(inflating, packed);
    mem().write_u32(inflating + 4, packed_length);
    let mut result = 0;
    for _ in 0..100 {
        let done = mem().read_u32(inflating + 0x14);
        mem().write_u32(inflating + 0xc, unpacked + done);
        mem().write_u32(inflating + 0x10, (length - done).min(1000));
        result = zlib("inflate", &[inflating, 0]);
        if result != 0 {
            break;
        }
    }
    assert_eq!(result, 1, "inflate reaches the end");
    assert!(mem().bytes(unpacked, text.len()) == text, "inflate gives the text back");
    assert_eq!(zlib("inflateEnd", &[inflating]), 0);

    assert_eq!(zlib("inflateBackInit_", &[back, 15, window, version, 56]), 0);
    mem().write_u32(input_descriptor, packed);
    mem().write_u32(input_descriptor + 4, packed_length);
    mem().write_u32(output_descriptor, unpacked_back);
    mem().write_u32(output_descriptor + 4, 0);
    assert_eq!(
        zlib(
            "inflateBack",
            &[back, input_stub, input_descriptor, output_stub, output_descriptor]
        ),
        1,
        "inflateBack reaches the end"
    );
    assert_eq!(mem().read_u32(output_descriptor + 4), length);
    assert!(
        mem().bytes(unpacked_back, text.len()) == text,
        "inflateBack gives the text back"
    );
    assert_eq!(zlib("inflateBackEnd", &[back]), 0);
}

#[own_test]
fn exit_runs_static_destructors_first() {
    static RAN_WITH: AtomicU32 = AtomicU32::new(0);
    fn destructor(_uc: &mut Uc, args: &mut Args) -> Ret {
        RAN_WITH.store(args.u32(), Ordering::SeqCst);
        Ret::Void
    }
    cxx();
    iphone_32bit::register_function("test_static_destructor", destructor);
    {
        let _gil = runtime::hold_gil();
        let uc = runtime::engine();
        let function = runtime::stub_for("test_static_destructor");
        runtime::call_guest(uc, guest_export("__cxa_atexit"), &[function, 7, 0]).unwrap();
    }
    call("exit", [3, 0, 0, 0], &[]);
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    assert_eq!(uc.get_data().exit_code, Some(3));
    uc.get_data_mut().exit_code = None;
    assert_eq!(
        RAN_WITH.load(Ordering::SeqCst),
        7,
        "__cxa_finalize(NULL) ran the destructor"
    );
}

#[own_test]
fn clocks_use_apples_ids_and_libstdcxx_is_absent() {
    let out = alloc(8);
    // CLOCK_UPTIME_RAW (8; Linux 8 is CLOCK_REALTIME_ALARM): time since boot.
    assert_eq!(call("clock_gettime", [8, out, 0, 0], &[]).0, 0);
    let uptime = mem().read_u32(out);
    assert_eq!(call("clock_gettime", [0, out, 0, 0], &[]).0, 0);
    assert!(uptime < mem().read_u32(out) / 2, "uptime, not the date");
    // CLOCK_THREAD_CPUTIME_ID is 16 on Apple.
    assert_eq!(call("clock_gettime", [16, out, 0, 0], &[]).0, 0);
    // libc++ probes GCC's libstdc++ with RTLD_NOLOAD and expects NULL.
    assert_eq!(
        call("dlopen", [cstring("/usr/lib/libstdc++.6.dylib"), 0x10, 0, 0], &[]).0,
        0
    );
}

#[own_test]
fn sjlj_slot_stays_the_unwinders() {
    // TLS slot 18 holds each thread's SjLj context list and must never be allocated as a key.
    for _ in 0..24 {
        let out = alloc(4);
        assert_eq!(call("pthread_key_create", [out, 0, 0, 0], &[]).0, 0);
        assert_eq!(
            call("pthread_setspecific", [mem().read_u32(out), 0xBAD, 0, 0], &[]).0,
            0
        );
    }
    let _gil = runtime::hold_gil();
    let block = runtime::engine().get_data().tls_block;
    assert_eq!(mem().read_u32(block + 18 * 4), 0);
}

#[own_test]
fn statically_initialized_mutexes_work() {
    // PTHREAD_RECURSIVE_MUTEX_INITIALIZER: locks twice from one thread.
    let recursive = alloc(44);
    unsafe { std::ptr::write_bytes(mem().host(recursive), 0, 44) };
    mem().write_u32(recursive, 0x32AA_ABA2);
    assert_eq!(call("pthread_mutex_lock", [recursive, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("pthread_mutex_trylock", [recursive, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("pthread_mutex_unlock", [recursive, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("pthread_mutex_unlock", [recursive, 0, 0, 0], &[]).0, 0);
    // PTHREAD_MUTEX_INITIALIZER: free at first, then busy (EBUSY 16) while held.
    let normal = alloc(44);
    unsafe { std::ptr::write_bytes(mem().host(normal), 0, 44) };
    mem().write_u32(normal, 0x32AA_ABA7);
    assert_eq!(call("pthread_mutex_trylock", [normal, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("pthread_mutex_trylock", [normal, 0, 0, 0], &[]).0, 16);
    assert_eq!(call("pthread_mutex_unlock", [normal, 0, 0, 0], &[]).0, 0);
}

/// Verifies every function and data name is registered at most once across all 32-bit modules.
#[own_test]
fn register_all_names_each_function_and_data_once() {
    setup();
    super::REGISTERED.with(|names| names.borrow_mut().clear());
    super::register_all();
    let names = super::REGISTERED.with(|names| std::mem::take(&mut *names.borrow_mut()));
    assert!(names.len() > 100, "registrations were not recorded");
    let mut seen = HashSet::new();
    let mut twice: Vec<String> = names
        .iter()
        .filter(|(_, name)| !seen.insert(name.as_str()))
        .map(|(kind, name)| format!("{kind} {name}"))
        .collect();
    twice.sort();
    twice.dedup();
    assert!(twice.is_empty(), "registered more than once: {twice:?}");
}

#[own_test]
fn block_classes_are_replaced_before_anything_binds_them() {
    setup();
    let _ = test_bridge();
    replace_block_classes().expect("nothing has bound the block classes yet");
    let isa = iphone_32bit::data_address("_NSConcreteStackBlock").unwrap();
    assert_eq!(test_bridge().lock().unwrap().special(isa), Some(Special::StackBlock));
    // Once bound (cached), late replacement is refused.
    let error = replace_block_classes().expect_err("a replacement after binding is refused");
    assert!(error.contains("_NSConcreteStackBlock"), "{error}");
}

#[own_test]
fn the_bridges_own_memory_comes_from_the_fast_allocator() {
    let block = Box::new([7u8; 24]);
    assert!(
        unsafe { libmimalloc_sys::mi_is_in_heap_region(block.as_ptr().cast()) },
        "Rust memory still comes from the system's malloc"
    );
}
