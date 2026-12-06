//! Standard C `FILE*` stream handlers (`fopen`, `fread`, `fwrite`, `fseek`, `popen`, `fscanf`).
//!
//! Used by `super::handler` and `super::characters_format` (`write_to_file`). Uses `super`
//! errno/text helpers, `super::files_directories::emulated_cpu_file`, `super::super::{scanf, HostFile}`,
//! and `crate::engine::runtime`.
//!
//! Main parts, in order: `handler` dispatch for `FILE*` streams and `write_to_file`, followed by
//! stream lookup, registration, and 32-bit `ftello` position helpers.

use super::super::{scanf, HostFile, BIONIC_FILE_EOF, BIONIC_FILE_ERROR, BIONIC_FILE_SIZE};
use super::files_directories::emulated_cpu_file;
use super::stdio_header::{
    clear_descriptor_flags, descriptor_has_flag, mark_descriptor_flag, read_descriptor_byte, reconcile_guest_clearerr,
    sync_all_open_file_flags, sync_file_flags, write_guest_file_descriptor,
};
use super::storage_fallback::{run_fopen, run_freopen};
use super::{checked, host_text, last_errno, set_errno, static_text, sync_errno};
use crate::engine::runtime::{self, mem, shared, without_gil, ArgSource, Handler, Ret, Uc};
use crate::handler;

pub(in crate::android::system_calls) fn write_to_file(guest_file: u32, bytes: &[u8]) -> usize {
    match host_file(guest_file) {
        Some(HostFile::Descriptor(fd)) => {
            let written = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
            if written < 0 {
                mark_descriptor_flag(guest_file, BIONIC_FILE_ERROR);
                0
            } else {
                written as usize
            }
        }
        Some(HostFile::Stream(stream)) => {
            reconcile_guest_clearerr(guest_file);
            let written = unsafe { libc::fwrite(bytes.as_ptr().cast(), 1, bytes.len(), stream as *mut libc::FILE) };
            sync_file_flags(guest_file);
            written
        }
        None => 0,
    }
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "fopen" | "fopen64" => handler!(|uc, args| {
            let (path, mode) = (args.u32(), args.u32());
            let stream = match emulated_cpu_file(path) {
                Some(fd) => {
                    let opened = unsafe { libc::fdopen(fd, host_text(mode)) };
                    if opened.is_null() {
                        sync_errno(uc);
                        unsafe { libc::close(fd) };
                        return Ret::U32(0);
                    }
                    opened
                }
                None => {
                    let opened = run_fopen(uc, path, mode);
                    if opened.is_null() {
                        return Ret::U32(0);
                    }
                    opened
                }
            };
            Ret::U32(register_file(uc, stream))
        }),
        "fdopen" => handler!(|uc, args| {
            let (fd, mode) = (args.i32(), args.u32());
            let stream = unsafe { libc::fdopen(fd, host_text(mode)) };
            Ret::U32(register_file(uc, stream))
        }),
        "fclose" => handler!(|uc, args| {
            let file = args.u32();
            super::stdio_extensions::clear_forced_error(file);
            super::stdio_extra::forget_stream_state(file);
            let removed = shared().state.files.remove(&file);
            match removed {
                Some(HostFile::Stream(stream)) => {
                    let result = unsafe { libc::fclose(stream as *mut libc::FILE) };
                    super::memory_streams::after_close_stream(file);
                    runtime::heap().free(file);
                    Ret::U32(result as u32)
                }
                Some(other) => {
                    shared().state.files.insert(file, other);
                    Ret::U32(0)
                }
                None => Ret::U32(u32::MAX),
            }
        }),
        "fread" | "fread_unlocked" => handler!(|uc, args| {
            let (buffer, size, count, file) = (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(read_from_file(buffer, size, count, file))
        }),
        "fwrite" | "fwrite_unlocked" => handler!(|uc, args| {
            let (buffer, size, count, file) = (args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(write_elements_to_file(buffer, size, count, file))
        }),
        "fputs" | "fputs_unlocked" => handler!(|uc, args| {
            let (text, file) = (args.u32(), args.u32());
            let bytes = mem().null_terminated(text).to_bytes().to_vec();
            let written = write_to_file(file, &bytes);
            Ret::U32(if written == bytes.len() { 1 } else { u32::MAX })
        }),
        "fputc" | "putc" | "fputc_unlocked" => handler!(|uc, args| {
            let (byte, file) = (args.u32(), args.u32());
            let written = write_to_file(file, &[byte as u8]);
            Ret::U32(if written == 1 { byte & 0xFF } else { u32::MAX })
        }),
        "fputwc" | "putwc" => handler!(|uc, args| {
            let (code, file) = (args.u32(), args.u32());
            let mut buffer = [0u8; 4];
            let text = char::from_u32(code).unwrap_or('?').encode_utf8(&mut buffer);
            write_to_file(file, text.as_bytes());
            Ret::U32(code)
        }),
        "putchar" => handler!(|uc, args| {
            let byte = args.u32();
            unsafe { libc::write(1, [byte as u8].as_ptr().cast(), 1) };
            Ret::U32(byte & 0xFF)
        }),
        "puts" => handler!(|uc, args| {
            let mut bytes = mem().null_terminated(args.u32()).to_bytes().to_vec();
            bytes.push(b'\n');
            unsafe { libc::write(1, bytes.as_ptr().cast(), bytes.len()) };
            Ret::U32(1)
        }),
        "perror" => handler!(|uc, args| {
            let text = args.u32();
            let error = std::io::Error::from_raw_os_error(mem().read_u32(uc.get_data().errno_slot) as i32);
            if text != 0 {
                eprintln!("{}: {error}", mem().string(text));
            } else {
                eprintln!("{error}");
            }
            Ret::Void
        }),
        "feof" | "feof_unlocked" | "ferror" | "ferror_unlocked" | "fileno" | "fileno_unlocked" | "clearerr"
        | "clearerr_unlocked" => handler!(|uc, args| {
            let file = args.u32();
            let call = uc.get_data().current_call;
            let host = host_file(file);
            Ret::U32(match call {
                "feof" | "feof_unlocked" => match host {
                    Some(HostFile::Stream(stream)) => {
                        reconcile_guest_clearerr(file);
                        (unsafe { libc::feof(stream as *mut libc::FILE) }) as u32
                    }
                    Some(HostFile::Descriptor(_)) => u32::from(descriptor_has_flag(file, BIONIC_FILE_EOF)),
                    None => 0,
                },
                "ferror" | "ferror_unlocked" => match host {
                    Some(HostFile::Stream(stream)) => {
                        reconcile_guest_clearerr(file);
                        if super::stdio_extensions::has_forced_error(file) {
                            1
                        } else {
                            (unsafe { libc::ferror(stream as *mut libc::FILE) }) as u32
                        }
                    }
                    Some(HostFile::Descriptor(_)) => {
                        reconcile_guest_clearerr(file);
                        u32::from(
                            super::stdio_extensions::has_forced_error(file)
                                || descriptor_has_flag(file, BIONIC_FILE_ERROR),
                        )
                    }
                    None => 0,
                },
                "fileno" | "fileno_unlocked" => match host {
                    Some(HostFile::Stream(stream)) => {
                        let descriptor = unsafe { libc::fileno(stream as *mut libc::FILE) };
                        if descriptor < 0 {
                            sync_errno(uc);
                        }
                        descriptor as u32
                    }
                    Some(HostFile::Descriptor(fd)) => fd as u32,
                    None => {
                        set_errno(uc, libc::EBADF);
                        u32::MAX
                    }
                },
                _ => {
                    super::stdio_extensions::clear_forced_error(file);
                    match host {
                        Some(HostFile::Stream(stream)) => {
                            unsafe { libc::clearerr(stream as *mut libc::FILE) };
                            sync_file_flags(file);
                        }
                        Some(HostFile::Descriptor(_)) => clear_descriptor_flags(file),
                        None => {}
                    }
                    0
                }
            })
        }),
        "fgets" | "fgets_unlocked" => handler!(|uc, args| {
            let (buffer, size, file) = (args.u32(), args.i32(), args.u32());
            Ret::U32(fgets_into(buffer, size, file))
        }),
        "getc" | "fgetc" | "fgetc_unlocked" => handler!(|uc, args| {
            let file = args.u32();
            match host_file(file) {
                Some(HostFile::Stream(stream)) => {
                    reconcile_guest_clearerr(file);
                    let byte = unsafe { libc::fgetc(stream as *mut libc::FILE) };
                    sync_file_flags(file);
                    Ret::U32(byte as u32)
                }
                Some(HostFile::Descriptor(fd)) => Ret::U32(read_descriptor_byte(file, fd) as u32),
                _ => Ret::U32(u32::MAX),
            }
        }),
        "ungetc" => handler!(|uc, args| {
            let (byte, file) = (args.i32(), args.u32());
            match host_file(file) {
                Some(HostFile::Stream(stream)) => {
                    reconcile_guest_clearerr(file);
                    let result = unsafe { libc::ungetc(byte, stream as *mut libc::FILE) };
                    sync_file_flags(file);
                    Ret::U32(result as u32)
                }
                _ => Ret::U32(u32::MAX),
            }
        }),
        "getwc" | "fgetwc" => handler!(|uc, args| {
            Ret::U32(match read_wide_char(uc, args.u32()) {
                Ok(Some(code)) => code,
                Ok(None) | Err(()) => u32::MAX,
            })
        }),
        "ungetwc" => handler!(|uc, args| {
            let (character, file) = (args.u32(), args.u32());
            let (Some(scalar), Some(HostFile::Stream(stream))) = (char::from_u32(character), host_file(file)) else {
                return Ret::U32(u32::MAX);
            };
            reconcile_guest_clearerr(file);
            let mut buffer = [0u8; 4];
            // Pushed back last byte first, so they are read again in order.
            for &byte in scalar.encode_utf8(&mut buffer).as_bytes().iter().rev() {
                if unsafe { libc::ungetc(byte as i32, stream as *mut libc::FILE) } < 0 {
                    sync_file_flags(file);
                    return Ret::U32(u32::MAX);
                }
            }
            sync_file_flags(file);
            Ret::U32(character)
        }),
        "fseek" | "fseeko" => handler!(|uc, args| {
            let (file, offset, whence) = (args.u32(), args.i32(), args.i32());
            match host_file(file) {
                Some(HostFile::Stream(stream)) => {
                    reconcile_guest_clearerr(file);
                    let result = unsafe { libc::fseeko(stream as *mut libc::FILE, offset as libc::off_t, whence) };
                    let reply = checked(uc, result as i64);
                    sync_file_flags(file);
                    reply
                }
                _ => Ret::U32(u32::MAX),
            }
        }),
        "fseeko64" => {
            handler!(|uc, args| {
                let (file, offset, whence) = (args.u32(), args.i64(), args.i32());
                match host_file(file) {
                    Some(HostFile::Stream(stream)) => {
                        reconcile_guest_clearerr(file);
                        let reply = checked(uc, unsafe {
                            libc::fseeko(stream as *mut libc::FILE, offset as libc::off_t, whence)
                        } as i64);
                        sync_file_flags(file);
                        reply
                    }
                    _ => Ret::U32(u32::MAX),
                }
            })
        }
        "ftello64" => handler!(|uc, args| {
            let Some(HostFile::Stream(stream)) = host_file(args.u32()) else {
                return Ret::U64(u64::MAX);
            };
            let at = unsafe { libc::ftello(stream as *mut libc::FILE) } as i64;
            if at < 0 {
                sync_errno(uc);
            }
            Ret::U64(at as u64)
        }),
        // off_t is 32 bits: like bionic, a position past 2 GB is -1 with EOVERFLOW.
        "ftell" | "ftello" => handler!(|uc, args| {
            let Some(HostFile::Stream(stream)) = host_file(args.u32()) else {
                return Ret::U32(u32::MAX);
            };
            Ret::U32(position_32(uc, stream) as u32)
        }),
        // fpos_t is a 32-bit off_t on 32-bit bionic, whose fgetpos is `*pos = ftello(fp)`:
        // a failure (EOVERFLOW past 2 GB) stores -1 too.
        "fgetpos" => handler!(|uc, args| {
            let (file, position) = (args.u32(), args.u32());
            let Some(HostFile::Stream(stream)) = host_file(file) else {
                return Ret::U32(u32::MAX);
            };
            let at = position_32(uc, stream);
            mem().write_u32(position, at as u32);
            Ret::U32(if at == -1 { u32::MAX } else { 0 })
        }),
        "fsetpos" => handler!(|uc, args| {
            let (file, position) = (args.u32(), args.u32());
            let Some(HostFile::Stream(stream)) = host_file(file) else {
                return Ret::U32(u32::MAX);
            };
            reconcile_guest_clearerr(file);
            let at = mem().read_u32(position) as i32;
            let reply =
                checked(
                    uc,
                    unsafe { libc::fseeko(stream as *mut libc::FILE, at as libc::off_t, libc::SEEK_SET) } as i64,
                );
            sync_file_flags(file);
            reply
        }),
        "rewind" => handler!(|uc, args| {
            let file = args.u32();
            super::stdio_extensions::clear_forced_error(file);
            match host_file(file) {
                Some(HostFile::Stream(stream)) => {
                    unsafe { libc::rewind(stream as *mut libc::FILE) };
                    sync_file_flags(file);
                }
                Some(HostFile::Descriptor(_)) => clear_descriptor_flags(file),
                None => {}
            }
            Ret::Void
        }),
        "fflush" | "fflush_unlocked" => handler!(|uc, args| {
            let file = args.u32();
            if file == 0 {
                let status = unsafe { libc::fflush(std::ptr::null_mut()) };
                let flush_errno = last_errno();
                let synced = super::memory_streams::sync_all_memory_streams();
                let reply = if status != 0 || !synced {
                    if status != 0 {
                        set_errno(uc, flush_errno);
                    } else {
                        set_errno(uc, libc::ENOMEM);
                    }
                    Ret::U32(u32::MAX)
                } else {
                    Ret::U32(0)
                };
                sync_all_open_file_flags();
                return reply;
            }
            if let Some(HostFile::Stream(stream)) = host_file(file) {
                reconcile_guest_clearerr(file);
                let status = unsafe { libc::fflush(stream as *mut libc::FILE) };
                let flush_errno = last_errno();
                let synced = super::memory_streams::sync_memory_stream(file);
                let reply = if status != 0 || !synced {
                    if status != 0 {
                        set_errno(uc, flush_errno);
                    } else {
                        set_errno(uc, libc::ENOMEM);
                    }
                    Ret::U32(u32::MAX)
                } else {
                    Ret::U32(0)
                };
                sync_file_flags(file);
                return reply;
            }
            Ret::U32(0)
        }),
        "setvbuf" => handler!(|uc, args| Ret::U32(0)),
        "setbuf" => handler!(|uc, args| Ret::Void),
        // A file with no name, deleted when closed.
        "tmpfile" | "tmpfile64" => handler!(|uc, args| {
            let fd = unsafe { libc::memfd_create(c"tmpfile".as_ptr(), libc::MFD_CLOEXEC) };
            if fd < 0 {
                sync_errno(uc);
                return Ret::U32(0);
            }
            let stream = unsafe { libc::fdopen(fd, c"w+".as_ptr()) };
            if stream.is_null() {
                unsafe { libc::close(fd) };
            }
            Ret::U32(register_file(uc, stream))
        }),
        "tmpnam" => handler!(|uc, args| {
            let out = args.u32();
            static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let name = format!("{}/tmp.{}.{count}", std::env::temp_dir().display(), unsafe {
                libc::getpid()
            });
            if out == 0 {
                return Ret::U32(static_text(name.as_bytes()));
            }
            // L_tmpnam is 4096 on bionic.
            let length = name.len().min(4095);
            mem().write_bytes(out, &name.as_bytes()[..length]);
            mem().write_u8(out + length as u32, 0);
            Ret::U32(out)
        }),
        "popen" => handler!(|uc, args| {
            let (command, mode) = (args.u32(), args.u32());
            let stream = unsafe { libc::popen(host_text(command), host_text(mode)) };
            Ret::U32(register_file(uc, stream))
        }),
        "pclose" => handler!(|uc, args| {
            let file = args.u32();
            let Some(HostFile::Stream(stream)) = host_file(file) else {
                return Ret::U32(u32::MAX);
            };
            shared().state.files.remove(&file);
            runtime::heap().free(file);
            // Waits for the command to finish.
            let status = without_gil(move || unsafe { libc::pclose(stream as *mut libc::FILE) });
            checked(uc, status as i64)
        }),
        "freopen" | "freopen64" => handler!(|uc, args| {
            let (path, mode, file) = (args.u32(), args.u32(), args.u32());
            super::stdio_extensions::clear_forced_error(file);
            super::stdio_extra::forget_stream_state(file);
            let removed = shared().state.files.remove(&file);
            match removed {
                Some(HostFile::Stream(stream)) => {
                    let reopened = run_freopen(uc, path, mode, stream as *mut libc::FILE);
                    super::memory_streams::after_close_stream(file);
                    if reopened.is_null() {
                        runtime::heap().free(file);
                        return Ret::U32(0);
                    }
                    shared().state.files.insert(file, HostFile::Stream(reopened as usize));
                    write_guest_file_descriptor(file, reopened);
                    sync_file_flags(file);
                    Ret::U32(file)
                }
                Some(other) => {
                    shared().state.files.insert(file, other);
                    Ret::U32(0)
                }
                None => Ret::U32(0),
            }
        }),
        // Reads one line and scans it: enough for the /proc and /sys values games read.
        "fscanf" => handler!(|uc, args| {
            let (file, format) = (args.u32(), args.u32());
            let Some(HostFile::Stream(stream)) = host_file(file) else {
                return Ret::U32(u32::MAX);
            };
            reconcile_guest_clearerr(file);
            let mut line = [0u8; 1024];
            let got = unsafe { libc::fgets(line.as_mut_ptr().cast(), line.len() as i32, stream as *mut libc::FILE) };
            sync_file_flags(file);
            if got.is_null() {
                return Ret::U32(u32::MAX);
            }
            let length = line.iter().position(|&byte| byte == 0).unwrap_or(line.len() - 1);
            let input = runtime::heap().malloc(length as u32 + 1);
            mem().write_bytes(input, &line[..=length.min(line.len() - 1)]);
            mem().write_u8(input + length as u32, 0);
            let result = scanf::scan(mem(), input, format, args);
            runtime::heap().free(input);
            Ret::U32(result as u32)
        }),
        _ => None,
    }
}

pub(super) fn fgets_into(buffer: u32, size: i32, file: u32) -> u32 {
    if buffer == 0 || size <= 0 {
        return 0;
    }
    match host_file(file) {
        Some(HostFile::Stream(stream)) => {
            reconcile_guest_clearerr(file);
            let result = unsafe { libc::fgets(host_text(buffer), size, stream as *mut libc::FILE) };
            sync_file_flags(file);
            if result.is_null() {
                0
            } else {
                buffer
            }
        }
        Some(HostFile::Descriptor(fd)) => {
            if size == 1 {
                mem().write_u8(buffer, 0);
                return buffer;
            }
            let mut count = 0usize;
            while count + 1 < size as usize {
                let mut byte = 0u8;
                let got = unsafe { libc::read(fd, (&mut byte as *mut u8).cast(), 1) };
                if got <= 0 {
                    mark_descriptor_flag(file, if got == 0 { BIONIC_FILE_EOF } else { BIONIC_FILE_ERROR });
                    break;
                }
                mem().write_u8(buffer + count as u32, byte);
                count += 1;
                if byte == b'\n' {
                    break;
                }
            }
            if count == 0 {
                return 0;
            }
            mem().write_u8(buffer + count as u32, 0);
            buffer
        }
        None => 0,
    }
}

/// Reads one UTF-8 character from guest stream `file`: `Ok(Some(ch))`, `Ok(None)` on EOF, or `Err(())` on `EILSEQ`.
pub(super) fn read_wide_char(uc: &Uc, file: u32) -> Result<Option<u32>, ()> {
    reconcile_guest_clearerr(file);
    let next_byte = || match host_file(file) {
        Some(HostFile::Stream(stream)) => unsafe { libc::fgetc(stream as *mut libc::FILE) },
        Some(HostFile::Descriptor(fd)) => read_descriptor_byte(file, fd),
        None => -1,
    };
    let first = next_byte();
    if first < 0 {
        sync_file_flags(file);
        return Ok(None);
    }
    let length = match first {
        0..0x80 => 1,
        _ if first >> 5 == 0b110 => 2,
        _ if first >> 4 == 0b1110 => 3,
        _ if first >> 3 == 0b11110 => 4,
        _ => 0,
    };
    let mut bytes = vec![first as u8];
    while bytes.len() < length {
        let next = next_byte();
        if next < 0 {
            break;
        }
        bytes.push(next as u8);
    }
    sync_file_flags(file);
    match std::str::from_utf8(&bytes).ok().and_then(|text| text.chars().next()) {
        Some(character) => Ok(Some(character as u32)),
        None => {
            set_errno(uc, libc::EILSEQ);
            Err(())
        }
    }
}

pub(super) fn read_from_file(buffer: u32, size: u32, count: u32, file: u32) -> u32 {
    if size == 0 || count == 0 {
        return 0;
    }
    let host = mem().host(buffer);
    let total = (size as usize).saturating_mul(count as usize);
    crate::engine::write_watch::prepare_kernel_write(host as usize, total);
    match host_file(file) {
        Some(HostFile::Stream(stream)) => {
            reconcile_guest_clearerr(file);
            let count_read =
                unsafe { libc::fread(host.cast(), size as usize, count as usize, stream as *mut libc::FILE) as u32 };
            sync_file_flags(file);
            count_read
        }
        Some(HostFile::Descriptor(fd)) => {
            let total = (size as usize).saturating_mul(count as usize);
            let got = unsafe { libc::read(fd, host.cast(), total) };
            if got <= 0 {
                mark_descriptor_flag(file, if got == 0 { BIONIC_FILE_EOF } else { BIONIC_FILE_ERROR });
                0
            } else {
                (got as u32) / size
            }
        }
        None => 0,
    }
}

pub(super) fn write_elements_to_file(buffer: u32, size: u32, count: u32, file: u32) -> u32 {
    if size == 0 || count == 0 {
        return 0;
    }
    let total = (size as usize).saturating_mul(count as usize);
    let bytes = mem().bytes(buffer, total).to_vec();
    write_to_file(file, &bytes) as u32 / size
}

pub(super) fn host_file(guest: u32) -> Option<HostFile> {
    shared().state.files.get(&guest).copied()
}

pub(super) fn register_file(uc: &mut Uc, stream: *mut libc::FILE) -> u32 {
    if stream.is_null() {
        sync_errno(uc);
        return 0;
    }
    let handle = runtime::heap().calloc(1, BIONIC_FILE_SIZE);
    if handle == 0 {
        unsafe { libc::fclose(stream) };
        set_errno(uc, libc::ENOMEM);
        return 0;
    }
    write_guest_file_descriptor(handle, stream);
    shared().state.files.insert(handle, HostFile::Stream(stream as usize));
    sync_file_flags(handle);
    handle
}

/// bionic's 32-bit ftello: the stream position, or -1 with errno (EOVERFLOW past 2 GB).
fn position_32(uc: &Uc, stream: usize) -> i32 {
    let at = unsafe { libc::ftello(stream as *mut libc::FILE) } as i64;
    if at < 0 {
        sync_errno(uc);
        return -1;
    }
    if at > i32::MAX as i64 {
        set_errno(uc, libc::EOVERFLOW);
        return -1;
    }
    at as i32
}
