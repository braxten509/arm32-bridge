//! `CFFTPStream` constructors and Unix/DOS FTP `LIST` resource listing parser.
//!
//! Used by `super::register` to expose all 3 functions from `CFFTPStream.h`.
//!
//! Uses `super::{cfnetwork, transport}`, `crate::apple::core_data::{collections, dates, string}`,
//! `crate::apple::services::extras`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: FTP resource type constants, `register`, FTP read/write stream
//! constructors, `CFFTPCreateParsedResourceListing`, and Unix/DOS line parsing helpers.

use super::cfnetwork::{create_empty_read_stream, release_if_nonzero, store_read_property, StreamKind};
use super::socket_stream::{create_empty_write_stream, store_write_property};
use super::transport::extract_url_string;
use crate::apple::core_data::{collections, dates, string};
use crate::apple::services::extras;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const FTP_TYPE_DIRECTORY: i64 = 4;
const FTP_TYPE_REGULAR_FILE: i64 = 8;
const FTP_TYPE_SYMBOLIC_LINK: i64 = 10;

struct FtpEntry {
    name: String,
    link: String,
    owner: String,
    group: String,
    resource_type: i64,
    mode: i64,
    size: i64,
    modification_seconds: f64,
}

/// Registers `CFReadStreamCreateWithFTPURL`, `CFWriteStreamCreateWithFTPURL`, and `CFFTPCreateParsedResourceListing`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFReadStreamCreateWithFTPURL", cf_read_stream_with_ftp_url as usize);
    registry.function("CFWriteStreamCreateWithFTPURL", cf_write_stream_with_ftp_url as usize);
    registry.function(
        "CFFTPCreateParsedResourceListing",
        cf_ftp_create_parsed_resource_listing as usize,
    );
}

extern "C" fn cf_read_stream_with_ftp_url(_allocator: usize, ftp_url: Id) -> Id {
    if ftp_url == 0 {
        return 0;
    }
    let stream = create_empty_read_stream(StreamKind::Ftp, 0, 0);
    if let Some(url_text) = extract_url_string(ftp_url) {
        let value = string::make(&url_text);
        store_read_property(stream, "kCFStreamPropertyFTPURL".to_string(), value);
        release_if_nonzero(value);
    }
    stream
}

extern "C" fn cf_write_stream_with_ftp_url(_allocator: usize, ftp_url: Id) -> Id {
    if ftp_url == 0 {
        return 0;
    }
    let stream = create_empty_write_stream(StreamKind::Ftp);
    if let Some(url_text) = extract_url_string(ftp_url) {
        let value = string::make(&url_text);
        store_write_property(stream, "kCFStreamPropertyFTPURL".to_string(), value);
        release_if_nonzero(value);
    }
    stream
}

/// Parses one line of a Unix (`ls -l`) or DOS FTP `LIST` response into a `CFDictionary`.
extern "C" fn cf_ftp_create_parsed_resource_listing(
    _allocator: usize,
    buffer: *const u8,
    buffer_length: isize,
    parsed: *mut Id,
) -> isize {
    if !parsed.is_null() {
        unsafe { *parsed = 0 };
    }
    if buffer.is_null() || buffer_length <= 0 {
        return 0;
    }
    let bytes = unsafe { std::slice::from_raw_parts(buffer, buffer_length as usize) };
    let Some(newline_index) = bytes.iter().position(|&byte| byte == b'\n') else {
        return 0;
    };
    let consumed = (newline_index + 1) as isize;
    let line = String::from_utf8_lossy(&bytes[..newline_index])
        .trim_end_matches('\r')
        .to_string();
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with("total ") {
        return consumed;
    }
    let entry = parse_unix_ftp_line(trimmed).or_else(|| parse_dos_ftp_line(trimmed));
    let Some(entry) = entry else {
        return -1;
    };
    if !parsed.is_null() {
        let mut pairs = vec![
            (string::hand_out("kCFFTPResourceName"), string::hand_out(&entry.name)),
            (
                string::hand_out("kCFFTPResourceType"),
                collections::number_int(entry.resource_type),
            ),
            (
                string::hand_out("kCFFTPResourceSize"),
                collections::number_int(entry.size),
            ),
            (
                string::hand_out("kCFFTPResourceMode"),
                collections::number_int(entry.mode),
            ),
            (
                string::hand_out("kCFFTPResourceModDate"),
                extras::date(entry.modification_seconds),
            ),
        ];
        if !entry.owner.is_empty() {
            pairs.push((string::hand_out("kCFFTPResourceOwner"), string::hand_out(&entry.owner)));
        }
        if !entry.group.is_empty() {
            pairs.push((string::hand_out("kCFFTPResourceGroup"), string::hand_out(&entry.group)));
        }
        if !entry.link.is_empty() {
            pairs.push((string::hand_out("kCFFTPResourceLink"), string::hand_out(&entry.link)));
        }
        let dictionary = collections::dictionary_from(&pairs);
        for &(key_object, value_object) in &pairs {
            release_if_nonzero(key_object);
            release_if_nonzero(value_object);
        }
        unsafe { *parsed = dictionary };
    }
    consumed
}

fn parse_unix_ftp_line(line: &str) -> Option<FtpEntry> {
    let first = line.as_bytes().first().copied()?;
    if !matches!(first, b'-' | b'd' | b'l' | b'b' | b'c' | b'p' | b's') {
        return None;
    }
    let mut parts = line.split_whitespace();
    let permissions = parts.next()?;
    if permissions.len() < 10 {
        return None;
    }
    let _link_count = parts.next()?;
    let owner = parts.next()?.to_string();
    let group = parts.next()?.to_string();
    let size = parts.next()?.parse::<i64>().ok()?;
    let month_text = parts.next()?;
    let day = parts.next()?.parse::<i32>().ok()?;
    let year_or_time = parts.next()?;
    let remainder = line_after_token_count(line, 8)?;
    let (name, link) = if first == b'l' {
        match remainder.split_once(" -> ") {
            Some((source_name, target)) => (source_name.to_string(), target.to_string()),
            None => (remainder.to_string(), String::new()),
        }
    } else {
        (remainder.to_string(), String::new())
    };
    let resource_type = match first {
        b'd' => FTP_TYPE_DIRECTORY,
        b'l' => FTP_TYPE_SYMBOLIC_LINK,
        _ => FTP_TYPE_REGULAR_FILE,
    };
    Some(FtpEntry {
        name,
        link,
        owner,
        group,
        resource_type,
        mode: parse_unix_mode(&permissions.as_bytes()[1..10]),
        size,
        modification_seconds: unix_date_seconds(month_text, day, year_or_time),
    })
}

fn parse_dos_ftp_line(line: &str) -> Option<FtpEntry> {
    let mut parts = line.split_whitespace();
    let date_text = parts.next()?;
    let time_text = parts.next()?;
    let size_or_directory = parts.next()?;
    let name = line_after_token_count(line, 3)?.to_string();
    if !date_text.contains('-') {
        return None;
    }
    let (resource_type, size, mode) = if size_or_directory.eq_ignore_ascii_case("<DIR>") {
        (FTP_TYPE_DIRECTORY, 0, 0o755)
    } else {
        (FTP_TYPE_REGULAR_FILE, size_or_directory.parse::<i64>().ok()?, 0o644)
    };
    Some(FtpEntry {
        name,
        link: String::new(),
        owner: String::new(),
        group: String::new(),
        resource_type,
        mode,
        size,
        modification_seconds: dos_date_seconds(date_text, time_text),
    })
}

fn line_after_token_count(line: &str, count: usize) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut position = 0;
    for _ in 0..count {
        while position < bytes.len() && bytes[position].is_ascii_whitespace() {
            position += 1;
        }
        if position >= bytes.len() {
            return None;
        }
        while position < bytes.len() && !bytes[position].is_ascii_whitespace() {
            position += 1;
        }
    }
    while position < bytes.len() && bytes[position].is_ascii_whitespace() {
        position += 1;
    }
    (position < bytes.len()).then(|| &line[position..])
}

fn parse_unix_mode(flags: &[u8]) -> i64 {
    let mut mode = 0i64;
    let bits = [0o400, 0o200, 0o100, 0o040, 0o020, 0o010, 0o004, 0o002, 0o001];
    for (index, &bit) in bits.iter().enumerate() {
        if index < flags.len() && flags[index] != b'-' {
            mode |= bit;
        }
    }
    mode
}

fn current_utc_year() -> i32 {
    let unix_seconds = (extras::now_since_2001() + 978_307_200.0).floor() as i64;
    let days = unix_seconds.div_euclid(86_400);
    dates::civil_from_days(days).0 as i32
}

fn dos_date_seconds(date_text: &str, time_text: &str) -> f64 {
    let mut pieces = date_text.split('-');
    let (Some(month_text), Some(day_text), Some(year_text)) = (pieces.next(), pieces.next(), pieces.next()) else {
        return 0.0;
    };
    let (Ok(month), Ok(day), Ok(raw_year)) = (
        month_text.parse::<i64>(),
        day_text.parse::<i64>(),
        year_text.parse::<i64>(),
    ) else {
        return 0.0;
    };
    let year = if raw_year < 100 {
        if raw_year >= 80 {
            1900 + raw_year
        } else {
            2000 + raw_year
        }
    } else {
        raw_year
    };
    let upper = time_text.to_ascii_uppercase();
    let is_pm = upper.ends_with("PM");
    let is_am = upper.ends_with("AM");
    let clock = upper.trim_end_matches("AM").trim_end_matches("PM");
    let (mut hour, minute) = match clock.split_once(':') {
        Some((hour_text, minute_text)) => (
            hour_text.parse::<i32>().unwrap_or(0),
            minute_text.parse::<i32>().unwrap_or(0),
        ),
        None => (0, 0),
    };
    if is_pm && hour < 12 {
        hour += 12;
    } else if is_am && hour == 12 {
        hour = 0;
    }
    let days = dates::days_from_civil(year, month, day);
    (days as f64) * 86_400.0 + (hour as f64) * 3600.0 + (minute as f64) * 60.0 - 978_307_200.0
}

fn unix_date_seconds(month_text: &str, day: i32, year_or_time: &str) -> f64 {
    let month = match month_text.to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return 0.0,
    };
    let (year, hour, minute) = if let Some((hour_text, minute_text)) = year_or_time.split_once(':') {
        (
            current_utc_year(),
            hour_text.parse::<i32>().unwrap_or(0),
            minute_text.parse::<i32>().unwrap_or(0),
        )
    } else {
        (year_or_time.parse::<i32>().unwrap_or_else(|_| current_utc_year()), 0, 0)
    };
    let days = dates::days_from_civil(year as i64, month, day as i64);
    let unix_seconds = (days as f64) * 86_400.0 + (hour as f64) * 3600.0 + (minute as f64) * 60.0;
    unix_seconds - 978_307_200.0
}
