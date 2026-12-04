//! Wide-character `stdio` (`*wprintf`, `*wscanf`), BSD `err`/`warn`, `syslog`, and `psignal`.
//!
//! Used by `super::handler`. Uses `super` helpers (`guest_wide_text`, `set_errno`,
//! `write_wide_text`), `super::characters_format::log_line`, `super::stdio_extra`
//! (`read_line_bytes`, `stdin_handle`), `super::stdio_streams` (`read_wide_char`, `write_to_file`),
//! `super::super::{printf, scanf}`, and `crate::engine::runtime`.
//!
//! Main parts, in order: syslog mask state, `handler` dispatch (wide streams/printf/scanf and
//! BSD `err`/`warn`/`syslog`/`psignal`), and formatting/scanning/diagnostic helpers.

use std::ffi::CStr;
use std::sync::atomic::{AtomicI32, Ordering};

use super::super::{printf, scanf};
use super::characters_format::log_line;
use super::stdio_extra::{push_back_bytes, read_line_bytes, stdin_handle};
use super::stdio_streams::{read_wide_char, write_to_file};
use super::{guest_wide_text, set_errno, write_wide_text};
use crate::engine::runtime::{mem, ArgSource, GuestCpu, Handler, Ret, Uc, VaList};
use crate::handler;

static LOG_MASK: AtomicI32 = AtomicI32::new(0xFF);

/// Whether syslog priority `priority` is enabled under the current `setlogmask` bitmask.
pub(super) fn syslog_enabled(priority: u32) -> bool {
    let bit = 1i32 << (priority & 7);
    LOG_MASK.load(Ordering::Relaxed) & bit != 0
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- wide stdio, wide printf, and wide scanf ----
        "getwchar" => handler!(|uc, args| {
            Ret::U32(match read_wide_char(uc, stdin_handle()) {
                Ok(Some(code)) => code,
                Ok(None) | Err(()) => u32::MAX,
            })
        }),
        "putwchar" => handler!(|uc, args| {
            let code = args.u32();
            let mut buffer = [0u8; 4];
            let encoded = char::from_u32(code).unwrap_or('?').encode_utf8(&mut buffer);
            let wrote = unsafe { libc::write(1, encoded.as_ptr().cast(), encoded.len()) };
            Ret::U32(if wrote == encoded.len() as isize {
                code
            } else {
                u32::MAX
            })
        }),
        "fputws" => handler!(|uc, args| {
            let (text, file) = (args.u32(), args.u32());
            let utf8: String = guest_wide_text(text).into_iter().collect();
            let wrote = write_to_file(file, utf8.as_bytes());
            Ret::U32(if wrote == utf8.len() { 1 } else { u32::MAX })
        }),
        "fgetws" => handler!(|uc, args| {
            let (buffer, count, file) = (args.u32(), args.i32(), args.u32());
            if buffer == 0 || count <= 0 {
                return Ret::U32(0);
            }
            if count == 1 {
                mem().write_u32(buffer, 0);
                return Ret::U32(buffer);
            }
            let mut written = 0u32;
            while written + 1 < count as u32 {
                match read_wide_char(uc, file) {
                    Ok(Some(code)) => {
                        mem().write_u32(buffer + written * 4, code);
                        written += 1;
                        if code == '\n' as u32 {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(()) => return Ret::U32(0),
                }
            }
            if written == 0 {
                return Ret::U32(0);
            }
            mem().write_u32(buffer + written * 4, 0);
            Ret::U32(buffer)
        }),
        "swprintf" => handler!(|uc, args| {
            let (buffer, count, format) = (args.u32(), args.u32(), args.u32());
            format_wide_into(uc, buffer, count, format, args)
        }),
        "wprintf" => handler!(|uc, args| {
            let format = args.u32();
            let text = format_wide_utf8(format, args);
            unsafe { libc::write(1, text.as_ptr().cast(), text.len()) };
            Ret::U32(String::from_utf8_lossy(&text).chars().count() as u32)
        }),
        "vwprintf" => handler!(|uc, args| {
            let (format, list) = (args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            let text = format_wide_utf8(format, &mut list);
            unsafe { libc::write(1, text.as_ptr().cast(), text.len()) };
            Ret::U32(String::from_utf8_lossy(&text).chars().count() as u32)
        }),
        "fwprintf" => handler!(|uc, args| {
            let (file, format) = (args.u32(), args.u32());
            let text = format_wide_utf8(format, args);
            write_to_file(file, &text);
            Ret::U32(String::from_utf8_lossy(&text).chars().count() as u32)
        }),
        "vfwprintf" => handler!(|uc, args| {
            let (file, format, list) = (args.u32(), args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            let text = format_wide_utf8(format, &mut list);
            write_to_file(file, &text);
            Ret::U32(String::from_utf8_lossy(&text).chars().count() as u32)
        }),
        "swscanf" => handler!(|uc, args| {
            let (input, format) = (args.u32(), args.u32());
            let input_utf8: String = guest_wide_text(input).into_iter().collect();
            let format_utf8: String = guest_wide_text(format).into_iter().collect();
            Ret::U32(scanf::scan_text(mem(), input_utf8.as_bytes(), format_utf8.as_bytes(), args) as u32)
        }),
        "vswscanf" => handler!(|uc, args| {
            let (input, format, list) = (args.u32(), args.u32(), args.u32());
            let input_utf8: String = guest_wide_text(input).into_iter().collect();
            let format_utf8: String = guest_wide_text(format).into_iter().collect();
            let mut list = VaList { pointer: list };
            Ret::U32(scanf::scan_text(mem(), input_utf8.as_bytes(), format_utf8.as_bytes(), &mut list) as u32)
        }),
        "wscanf" => handler!(|uc, args| {
            let format = args.u32();
            scan_wide_stream(stdin_handle(), format, args)
        }),
        "vwscanf" => handler!(|uc, args| {
            let (format, list) = (args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            scan_wide_stream(stdin_handle(), format, &mut list)
        }),
        "fwscanf" => handler!(|uc, args| {
            let (file, format) = (args.u32(), args.u32());
            scan_wide_stream(file, format, args)
        }),
        "vfwscanf" => handler!(|uc, args| {
            let (file, format, list) = (args.u32(), args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            scan_wide_stream(file, format, &mut list)
        }),

        // ---- BSD err/warn, syslog, and psignal ----
        "warn" => handler!(|uc, args| {
            let format = args.u32();
            report_diagnostic(uc, format, args, true);
            Ret::Void
        }),
        "warnx" => handler!(|uc, args| {
            let format = args.u32();
            report_diagnostic(uc, format, args, false);
            Ret::Void
        }),
        "vwarn" => handler!(|uc, args| {
            let (format, list) = (args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            report_diagnostic(uc, format, &mut list, true);
            Ret::Void
        }),
        "vwarnx" => handler!(|uc, args| {
            let (format, list) = (args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            report_diagnostic(uc, format, &mut list, false);
            Ret::Void
        }),
        "err" => handler!(|uc, args| {
            let (status, format) = (args.i32(), args.u32());
            report_diagnostic(uc, format, args, true);
            uc.get_data_mut().exit_code = Some(status);
            uc.stop();
            Ret::Void
        }),
        "errx" => handler!(|uc, args| {
            let (status, format) = (args.i32(), args.u32());
            report_diagnostic(uc, format, args, false);
            uc.get_data_mut().exit_code = Some(status);
            uc.stop();
            Ret::Void
        }),
        "verr" => handler!(|uc, args| {
            let (status, format, list) = (args.i32(), args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            report_diagnostic(uc, format, &mut list, true);
            uc.get_data_mut().exit_code = Some(status);
            uc.stop();
            Ret::Void
        }),
        "verrx" => handler!(|uc, args| {
            let (status, format, list) = (args.i32(), args.u32(), args.u32());
            let mut list = VaList { pointer: list };
            report_diagnostic(uc, format, &mut list, false);
            uc.get_data_mut().exit_code = Some(status);
            uc.stop();
            Ret::Void
        }),
        "openlog" | "closelog" => handler!(|uc, args| Ret::Void),
        "setlogmask" => handler!(|uc, args| {
            let mask = args.i32();
            let previous = if mask == 0 {
                LOG_MASK.load(Ordering::Relaxed)
            } else {
                LOG_MASK.swap(mask, Ordering::Relaxed)
            };
            Ret::U32(previous as u32)
        }),
        "vsyslog" => handler!(|uc, args| {
            let (priority, format, list) = (args.u32(), args.u32(), args.u32());
            if format != 0 && syslog_enabled(priority) {
                let mut list = VaList { pointer: list };
                let text = printf::format(mem(), format, &mut list);
                log_line(priority & 7, "syslog", &text);
            }
            Ret::Void
        }),
        "psignal" => handler!(|uc, args| {
            let (signal, prefix) = (args.i32(), args.u32());
            let name = unsafe { CStr::from_ptr(libc::strsignal(signal)) }.to_string_lossy();
            if prefix != 0 {
                let prefix_text = mem().string(prefix);
                if !prefix_text.is_empty() {
                    eprintln!("{prefix_text}: {name}");
                    return Ret::Void;
                }
            }
            eprintln!("{name}");
            Ret::Void
        }),
        "psiginfo" => handler!(|uc, args| {
            let (info, prefix) = (args.u32(), args.u32());
            let signal = if info != 0 { mem().read_u32(info) as i32 } else { 0 };
            let name = unsafe { CStr::from_ptr(libc::strsignal(signal)) }.to_string_lossy();
            if prefix != 0 {
                let prefix_text = mem().string(prefix);
                if !prefix_text.is_empty() {
                    eprintln!("{prefix_text}: {name}");
                    return Ret::Void;
                }
            }
            eprintln!("{name}");
            Ret::Void
        }),
        _ => None,
    }
}

fn scan_wide_stream(file: u32, format: u32, args: &mut dyn ArgSource) -> Ret {
    let Some(line) = read_line_bytes(file) else {
        return Ret::U32(u32::MAX);
    };
    let format_utf8: String = guest_wide_text(format).into_iter().collect();
    let (stored, consumed) = scanf::scan_text_consumed(mem(), &line, format_utf8.as_bytes(), args);
    if consumed < line.len() {
        push_back_bytes(file, &line[consumed..]);
    }
    Ret::U32(stored as u32)
}

fn format_wide_utf8(format: u32, args: &mut dyn ArgSource) -> Vec<u8> {
    let format_utf8: String = guest_wide_text(format).into_iter().collect();
    printf::format_text(mem(), format_utf8.as_bytes(), args)
}

fn format_wide_into(uc: &Uc, buffer: u32, count: u32, format: u32, args: &mut dyn ArgSource) -> Ret {
    let utf8 = format_wide_utf8(format, args);
    let chars: Vec<char> = String::from_utf8_lossy(&utf8).chars().collect();
    if count == 0 {
        set_errno(uc, libc::EOVERFLOW);
        return Ret::U32(u32::MAX);
    }
    if chars.len() >= count as usize {
        write_wide_text(buffer, &chars[..count as usize - 1]);
        set_errno(uc, libc::EOVERFLOW);
        return Ret::U32(u32::MAX);
    }
    write_wide_text(buffer, &chars);
    Ret::U32(chars.len() as u32)
}

fn report_diagnostic(uc: &Uc, format: u32, args: &mut dyn ArgSource, with_errno: bool) {
    let message = if format == 0 {
        String::new()
    } else {
        String::from_utf8_lossy(&printf::format(mem(), format, args)).into_owned()
    };
    if with_errno {
        let error = std::io::Error::from_raw_os_error(mem().read_u32(uc.get_data().errno_slot) as i32);
        if message.is_empty() {
            eprintln!("game: {error}");
        } else {
            eprintln!("game: {message}: {error}");
        }
    } else {
        eprintln!("game: {message}");
    }
}
