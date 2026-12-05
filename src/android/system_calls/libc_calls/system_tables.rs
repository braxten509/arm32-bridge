//! Passwd, group, login, mount-table, and utmp lookups for 32-bit Android guests.
//!
//! Used by `super::handler` and `super::process_time`. Uses `super::{checked, failed, host_text,
//! stdio_extra, stdio_streams}` and `crate::engine::runtime`.
//!
//! Translates 32-bit ARM `struct passwd` (24 bytes, without LP64 `pw_gecos`), `struct group`
//! (16 bytes), and `struct mntent` (24 bytes), and implements bionic's `<utmp.h>` no-op stubs.
//!
//! Main parts, in order: constants and lock, `lookup_passwd_by_uid`, `handler` dispatch,
//! passwd/group readers and writers, and mount-table parsing.

use std::sync::{Mutex, OnceLock};

use super::super::HostFile;
use super::stdio_extra::{forget_stream_state, read_line_bytes};
use super::stdio_streams::{host_file, register_file};
use super::{checked, failed, host_text};
use crate::engine::runtime::{heap, mem, shared, ArgSource, Handler, Ret};
use crate::handler;

const GUEST_PASSWD_SIZE: u32 = 24;
const GUEST_GROUP_SIZE: u32 = 16;
const GUEST_MNTENT_SIZE: u32 = 24;
const STATIC_TABLE_BUFFER_SIZE: u32 = 1024;
const HOST_LOOKUP_BUFFER_SIZE: usize = 4096;

pub(super) fn group_lookup_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Looks up a guest `struct passwd *` by numeric user id in the shared static buffer.
pub(super) fn lookup_passwd_by_uid(uid: u32) -> Ret {
    match fetch_passwd_by_uid(uid) {
        Ok(Some(entry)) => Ret::U32(write_static_passwd(&entry)),
        _ => Ret::U32(0),
    }
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- passwd, group, and login ----
        "getpwnam" => handler!(|uc, args| {
            let name_address = args.u32();
            if name_address == 0 {
                return Ret::U32(0);
            }
            match fetch_passwd_by_name(&mem().string(name_address)) {
                Ok(Some(entry)) => Ret::U32(write_static_passwd(&entry)),
                _ => Ret::U32(0),
            }
        }),
        "getpwnam_r" => handler!(|uc, args| {
            let (name_address, passwd_out, buffer, buffer_length, result_out) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if result_out != 0 {
                mem().write_u32(result_out, 0);
            }
            if name_address == 0 || passwd_out == 0 || buffer == 0 || result_out == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            match fetch_passwd_by_name(&mem().string(name_address)) {
                Ok(Some(entry)) => write_passwd_into(passwd_out, buffer, buffer_length, result_out, &entry),
                Ok(None) => Ret::U32(0),
                Err(error) => Ret::U32(error as u32),
            }
        }),
        "getpwuid_r" => handler!(|uc, args| {
            let (uid, passwd_out, buffer, buffer_length, result_out) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            if result_out != 0 {
                mem().write_u32(result_out, 0);
            }
            if passwd_out == 0 || buffer == 0 || result_out == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            match fetch_passwd_by_uid(uid) {
                Ok(Some(entry)) => write_passwd_into(passwd_out, buffer, buffer_length, result_out, &entry),
                Ok(None) => Ret::U32(0),
                Err(error) => Ret::U32(error as u32),
            }
        }),
        "getgrgid" => handler!(|uc, args| {
            let gid = args.u32();
            match fetch_group_by_gid(gid) {
                Some(entry) => Ret::U32(write_static_group(&entry)),
                None => Ret::U32(0),
            }
        }),
        "getgrnam" => handler!(|uc, args| {
            let name_address = args.u32();
            if name_address == 0 {
                return Ret::U32(0);
            }
            match fetch_group_by_name(&mem().string(name_address)) {
                Some(entry) => Ret::U32(write_static_group(&entry)),
                None => Ret::U32(0),
            }
        }),
        "getgrouplist" => handler!(|uc, args| {
            let (user_address, base_group, groups_out, count_address) =
                (args.u32(), args.u32(), args.u32(), args.u32());
            if user_address == 0 || count_address == 0 {
                return failed(uc, libc::EFAULT);
            }
            let capacity = (mem().read_u32(count_address) as i32).max(0);
            let mut host_groups = vec![0 as libc::gid_t; capacity as usize];
            let mut count = capacity;
            let status = unsafe {
                libc::getgrouplist(
                    host_text(user_address),
                    base_group as libc::gid_t,
                    host_groups.as_mut_ptr(),
                    &mut count,
                )
            };
            let memory = mem();
            memory.write_u32(count_address, count as u32);
            if groups_out != 0 {
                let copy_count = count.clamp(0, capacity) as usize;
                for (i, &group_id) in host_groups.iter().take(copy_count).enumerate() {
                    memory.write_u32(groups_out + i as u32 * 4, group_id);
                }
            }
            Ret::U32(status as u32)
        }),
        "initgroups" => handler!(|uc, args| {
            let (user_address, group_id) = (args.u32(), args.u32());
            if user_address == 0 {
                return failed(uc, libc::EFAULT);
            }
            checked(
                uc,
                unsafe { libc::initgroups(host_text(user_address), group_id as libc::gid_t) } as i64,
            )
        }),
        "getlogin" => handler!(|uc, args| {
            let pointer = unsafe { libc::getlogin() };
            if pointer.is_null() {
                return Ret::U32(0);
            }
            let text = unsafe { std::ffi::CStr::from_ptr(pointer) }
                .to_string_lossy()
                .into_owned();
            Ret::U32(shared().cached_cstr(format!("getlogin:{text}"), &text))
        }),

        // ---- mount table ----
        "setmntent" => handler!(|uc, args| {
            let (filename, mode) = (args.u32(), args.u32());
            if filename == 0 || mode == 0 {
                return Ret::U32(0);
            }
            let stream = unsafe { libc::fopen(host_text(filename), host_text(mode)) };
            if stream.is_null() {
                return Ret::U32(0);
            }
            Ret::U32(register_file(uc, stream))
        }),
        "endmntent" => handler!(|uc, args| {
            let file = args.u32();
            if let Some(HostFile::Stream(stream)) = host_file(file) {
                shared().state.files.remove(&file);
                forget_stream_state(file);
                unsafe { libc::fclose(stream as *mut libc::FILE) };
                heap().free(file);
            }
            Ret::U32(1)
        }),
        "getmntent_r" => handler!(|uc, args| {
            let (file, entry_out, buffer, buffer_length) = (args.u32(), args.u32(), args.u32(), args.i32());
            Ret::U32(read_mount_entry(file, entry_out, buffer, buffer_length))
        }),
        "getmntent" => handler!(|uc, args| {
            let file = args.u32();
            let (entry_out, buffer) = static_mntent_buffers();
            Ret::U32(read_mount_entry(
                file,
                entry_out,
                buffer,
                STATIC_TABLE_BUFFER_SIZE as i32,
            ))
        }),

        // ---- utmp (bionic no-ops per <utmp.h>) ----
        "utmpname" => handler!(|uc, args| failed(uc, libc::ENOTSUP)),
        "setutent" | "endutent" => handler!(|uc, args| Ret::Void),
        "getutent" | "pututline" => handler!(|uc, args| Ret::U32(0)),
        _ => None,
    }
}

pub(super) struct PasswdRecord {
    name: Vec<u8>,
    password: Vec<u8>,
    uid: u32,
    gid: u32,
    directory: Vec<u8>,
    shell: Vec<u8>,
}

fn cstr_bytes(pointer: *const libc::c_char) -> Vec<u8> {
    if pointer.is_null() {
        Vec::new()
    } else {
        unsafe { std::ffi::CStr::from_ptr(pointer) }.to_bytes().to_vec()
    }
}

pub(super) fn extract_passwd(entry: &libc::passwd) -> PasswdRecord {
    PasswdRecord {
        name: cstr_bytes(entry.pw_name),
        password: cstr_bytes(entry.pw_passwd),
        uid: entry.pw_uid,
        gid: entry.pw_gid,
        directory: cstr_bytes(entry.pw_dir),
        shell: cstr_bytes(entry.pw_shell),
    }
}

fn fetch_passwd_by_name(name: &str) -> Result<Option<PasswdRecord>, i32> {
    let Ok(name_text) = std::ffi::CString::new(name) else {
        return Ok(None);
    };
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0u8; HOST_LOOKUP_BUFFER_SIZE];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    let status = unsafe {
        libc::getpwnam_r(
            name_text.as_ptr(),
            &mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 {
        return Err(status);
    }
    Ok((!found.is_null()).then(|| extract_passwd(&entry)))
}

fn fetch_passwd_by_uid(uid: u32) -> Result<Option<PasswdRecord>, i32> {
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0u8; HOST_LOOKUP_BUFFER_SIZE];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    let status = unsafe {
        libc::getpwuid_r(
            uid as libc::uid_t,
            &mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 {
        return Err(status);
    }
    Ok((!found.is_null()).then(|| extract_passwd(&entry)))
}

fn write_passwd_into(passwd_out: u32, buffer: u32, buffer_length: u32, result_out: u32, record: &PasswdRecord) -> Ret {
    let needed =
        record.name.len() + 1 + record.password.len() + 1 + record.directory.len() + 1 + record.shell.len() + 1;
    if needed > buffer_length as usize {
        return Ret::U32(libc::ERANGE as u32);
    }
    let memory = mem();
    let mut cursor = buffer;
    let mut write_field = |bytes: &[u8]| -> u32 {
        let start = cursor;
        memory.write_bytes(start, bytes);
        memory.write_u8(start + bytes.len() as u32, 0);
        cursor += bytes.len() as u32 + 1;
        start
    };
    let name_address = write_field(&record.name);
    let password_address = write_field(&record.password);
    let directory_address = write_field(&record.directory);
    let shell_address = write_field(&record.shell);
    memory.write_u32(passwd_out, name_address);
    memory.write_u32(passwd_out + 4, password_address);
    memory.write_u32(passwd_out + 8, record.uid);
    memory.write_u32(passwd_out + 12, record.gid);
    memory.write_u32(passwd_out + 16, directory_address);
    memory.write_u32(passwd_out + 20, shell_address);
    if result_out != 0 {
        memory.write_u32(result_out, passwd_out);
    }
    Ret::U32(0)
}

pub(super) fn write_static_passwd(record: &PasswdRecord) -> u32 {
    let base = {
        let mut runtime = shared();
        if runtime.state.passwd_buffer == 0 {
            let area = runtime.misc_alloc(GUEST_PASSWD_SIZE + STATIC_TABLE_BUFFER_SIZE, 4);
            runtime.state.passwd_buffer = area;
        }
        runtime.state.passwd_buffer
    };
    let _ = write_passwd_into(base, base + GUEST_PASSWD_SIZE, STATIC_TABLE_BUFFER_SIZE, 0, record);
    base
}

pub(super) struct GroupRecord {
    pub(super) name: Vec<u8>,
    pub(super) password: Vec<u8>,
    pub(super) gid: u32,
    pub(super) members: Vec<Vec<u8>>,
}

pub(super) fn extract_group(pointer: *mut libc::group) -> Option<GroupRecord> {
    if pointer.is_null() {
        return None;
    }
    let entry = unsafe { &*pointer };
    let mut members = Vec::new();
    if !entry.gr_mem.is_null() {
        let mut cursor = entry.gr_mem;
        while members.len() < 64 {
            let member = unsafe { *cursor };
            if member.is_null() {
                break;
            }
            members.push(cstr_bytes(member));
            cursor = unsafe { cursor.add(1) };
        }
    }
    Some(GroupRecord {
        name: cstr_bytes(entry.gr_name),
        password: cstr_bytes(entry.gr_passwd),
        gid: entry.gr_gid,
        members,
    })
}

fn fetch_group_by_gid(gid: u32) -> Option<GroupRecord> {
    let _guard = group_lookup_lock().lock().unwrap_or_else(|poison| poison.into_inner());
    extract_group(unsafe { libc::getgrgid(gid as libc::gid_t) })
}

fn fetch_group_by_name(name: &str) -> Option<GroupRecord> {
    let Ok(name_text) = std::ffi::CString::new(name) else {
        return None;
    };
    let _guard = group_lookup_lock().lock().unwrap_or_else(|poison| poison.into_inner());
    extract_group(unsafe { libc::getgrnam(name_text.as_ptr()) })
}

pub(super) fn write_static_group(record: &GroupRecord) -> u32 {
    let base = {
        let mut runtime = shared();
        if runtime.state.group_buffer == 0 {
            let area = runtime.misc_alloc(GUEST_GROUP_SIZE + STATIC_TABLE_BUFFER_SIZE, 4);
            runtime.state.group_buffer = area;
        }
        runtime.state.group_buffer
    };
    let memory = mem();
    let end = base + GUEST_GROUP_SIZE + STATIC_TABLE_BUFFER_SIZE;
    let list_start = base + GUEST_GROUP_SIZE;
    let max_members = record.members.len().min(32);
    let mut cursor = list_start + (max_members as u32 + 1) * 4;
    let mut write_text = |bytes: &[u8]| -> u32 {
        let available = end.saturating_sub(cursor) as usize;
        if available == 0 {
            return base + GUEST_GROUP_SIZE;
        }
        let copy_length = bytes.len().min(available - 1);
        let start = cursor;
        memory.write_bytes(start, &bytes[..copy_length]);
        memory.write_u8(start + copy_length as u32, 0);
        cursor += copy_length as u32 + 1;
        start
    };
    let name_address = write_text(&record.name);
    let password_address = write_text(&record.password);
    for (i, member) in record.members.iter().take(max_members).enumerate() {
        let member_address = write_text(member);
        memory.write_u32(list_start + i as u32 * 4, member_address);
    }
    memory.write_u32(list_start + max_members as u32 * 4, 0);
    memory.write_u32(base, name_address);
    memory.write_u32(base + 4, password_address);
    memory.write_u32(base + 8, record.gid);
    memory.write_u32(base + 12, list_start);
    base
}

fn static_mntent_buffers() -> (u32, u32) {
    let mut runtime = shared();
    if runtime.state.mntent_buffer == 0 {
        let area = runtime.misc_alloc(GUEST_MNTENT_SIZE + STATIC_TABLE_BUFFER_SIZE, 4);
        runtime.state.mntent_buffer = area;
    }
    let base = runtime.state.mntent_buffer;
    (base, base + GUEST_MNTENT_SIZE)
}

fn unescape_mount_field(bytes: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && (b'0'..=b'7').contains(&bytes[i + 1])
            && (b'0'..=b'7').contains(&bytes[i + 2])
            && (b'0'..=b'7').contains(&bytes[i + 3])
        {
            let value = ((bytes[i + 1] - b'0') << 6) | ((bytes[i + 2] - b'0') << 3) | (bytes[i + 3] - b'0');
            output.push(value);
            i += 4;
        } else {
            output.push(bytes[i]);
            i += 1;
        }
    }
    output
}

fn split_ascii_whitespace_bytes(line: &[u8]) -> Vec<&[u8]> {
    line.split(|&byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
        .filter(|slice| !slice.is_empty())
        .collect()
}

fn read_mount_entry(file: u32, entry_out: u32, buffer: u32, buffer_length: i32) -> u32 {
    if file == 0 || entry_out == 0 || buffer == 0 || buffer_length <= 0 {
        return 0;
    }
    loop {
        let Some(raw_line) = read_line_bytes(file) else {
            return 0;
        };
        let fields = split_ascii_whitespace_bytes(&raw_line);
        let Some(&first) = fields.first() else {
            continue;
        };
        if first.starts_with(b"#") || fields.len() < 4 {
            continue;
        }
        let fsname = unescape_mount_field(fields[0]);
        let directory = unescape_mount_field(fields[1]);
        let kind = unescape_mount_field(fields[2]);
        let options = unescape_mount_field(fields[3]);
        let frequency = fields
            .get(4)
            .and_then(|value| std::str::from_utf8(value).ok())
            .and_then(|value| value.parse::<i32>().ok())
            .unwrap_or(0);
        let pass_number = fields
            .get(5)
            .and_then(|value| std::str::from_utf8(value).ok())
            .and_then(|value| value.parse::<i32>().ok())
            .unwrap_or(0);
        let needed = fsname.len() + 1 + directory.len() + 1 + kind.len() + 1 + options.len() + 1;
        if needed > buffer_length as usize {
            return 0;
        }
        let memory = mem();
        let mut cursor = buffer;
        let mut write_field = |bytes: &[u8]| -> u32 {
            let start = cursor;
            memory.write_bytes(start, bytes);
            memory.write_u8(start + bytes.len() as u32, 0);
            cursor += bytes.len() as u32 + 1;
            start
        };
        let fsname_address = write_field(&fsname);
        let directory_address = write_field(&directory);
        let kind_address = write_field(&kind);
        let options_address = write_field(&options);
        memory.write_u32(entry_out, fsname_address);
        memory.write_u32(entry_out + 4, directory_address);
        memory.write_u32(entry_out + 8, kind_address);
        memory.write_u32(entry_out + 12, options_address);
        memory.write_u32(entry_out + 16, frequency as u32);
        memory.write_u32(entry_out + 20, pass_number as u32);
        return entry_out;
    }
}
