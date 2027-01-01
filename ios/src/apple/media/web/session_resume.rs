//! Download resume property-list codec (`NSURLSessionResumeInfoVersion` v2) and resumable error builder.
//!
//! Used by `super::{session, session_delivery, session_settings, session_transfer}` to produce
//! Apple-compatible download resume data on cancellation or failure and resume partial files via
//! `Range` and `If-Range`.
//!
//! Uses `super::stream_task::error_description`, `crate::apple::core_data::{collections, data,
//! foundation, plist, string}`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`,
//! and `gamebridge_offline::Response`.
//!
//! Main parts, in order: Apple property-list keys, `ResumeInfo`, `can_resume`, `encode_resume_data`,
//! `decode_resume_data`, and `error_with_resume_data`.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};

use gamebridge_offline::Response;

use super::stream_task::error_description;
use crate::apple::core_data::{collections, data, foundation, plist, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

const RESUME_VERSION_KEY: &str = "NSURLSessionResumeInfoVersion";
const RESUME_URL_KEY: &str = "NSURLSessionDownloadURL";
const RESUME_BYTES_KEY: &str = "NSURLSessionResumeBytesReceived";
const RESUME_TEMP_NAME_KEY: &str = "NSURLSessionResumeInfoTempFileName";
const RESUME_LOCAL_PATH_KEY: &str = "NSURLSessionResumeInfoLocalPath";
const RESUME_ETAG_KEY: &str = "NSURLSessionResumeEntityTag";
const RESUME_SERVER_DATE_KEY: &str = "NSURLSessionResumeServerDownloadDate";
const RESUME_VERSION: i64 = 2;

/// Key placed in `NSError.userInfo` for resumable download failures.
pub(super) const RESUME_DATA_ERROR_KEY: &str = "NSURLSessionDownloadTaskResumeData";

/// Everything needed to continue a partial download from a temporary file.
#[derive(Clone)]
pub(super) struct ResumeInfo {
    pub(super) url: String,
    pub(super) temp_file: PathBuf,
    pub(super) bytes_received: u64,
    pub(super) etag: Option<String>,
    pub(super) last_modified: Option<String>,
}

/// Whether `response` to `method` can be resumed later with a byte-range request.
pub(super) fn can_resume(method: &str, response: &Response) -> bool {
    if !method.eq_ignore_ascii_case("GET") || !matches!(response.status, 200 | 206) {
        return false;
    }
    let forbids_ranges = response
        .header("Accept-Ranges")
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("none"));
    if forbids_ranges {
        return false;
    }
    response.header("ETag").is_some() || response.header("Last-Modified").is_some()
}

/// Encodes `info` into Apple's binary property-list format for download resume data.
pub(super) fn encode_resume_data(info: &ResumeInfo) -> Option<Vec<u8>> {
    let file_name = info.temp_file.file_name()?.to_string_lossy().into_owned();
    let mut entries = vec![
        (RESUME_VERSION_KEY.to_string(), plist::Value::Integer(RESUME_VERSION)),
        (RESUME_URL_KEY.to_string(), plist::Value::String(info.url.clone())),
        (
            RESUME_BYTES_KEY.to_string(),
            plist::Value::Integer(info.bytes_received as i64),
        ),
        (RESUME_TEMP_NAME_KEY.to_string(), plist::Value::String(file_name)),
    ];
    if let Some(etag) = &info.etag {
        entries.push((RESUME_ETAG_KEY.to_string(), plist::Value::String(etag.clone())));
    }
    if let Some(modified) = &info.last_modified {
        entries.push((
            RESUME_SERVER_DATE_KEY.to_string(),
            plist::Value::String(modified.clone()),
        ));
    }
    let dictionary = plist::Value::Dict(entries);
    Some(plist::to_binary(&dictionary))
}

/// Decodes Apple's download resume data property list and checks the temporary file on disk.
pub(super) fn decode_resume_data(bytes: &[u8]) -> Option<ResumeInfo> {
    let parsed = plist::parse(bytes)?;
    let url = match parsed.get(RESUME_URL_KEY)? {
        plist::Value::String(text) if !text.is_empty() => text.clone(),
        _ => return None,
    };
    let recorded_bytes = match parsed.get(RESUME_BYTES_KEY) {
        Some(plist::Value::Integer(value)) if *value >= 0 => *value as u64,
        Some(plist::Value::Unsigned(value)) => *value,
        _ => 0,
    };
    let temp_file = match parsed.get(RESUME_TEMP_NAME_KEY) {
        Some(plist::Value::String(name)) if !name.is_empty() && !name.contains('/') && !name.contains('\\') => {
            Path::new(&foundation::home()).join("tmp").join(name)
        }
        _ => match parsed.get(RESUME_LOCAL_PATH_KEY) {
            Some(plist::Value::String(path)) if !path.is_empty() => PathBuf::from(path),
            _ => return None,
        },
    };
    let etag = match parsed.get(RESUME_ETAG_KEY) {
        Some(plist::Value::String(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    };
    let last_modified = match parsed.get(RESUME_SERVER_DATE_KEY) {
        Some(plist::Value::String(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    };
    let actual_bytes = match std::fs::metadata(&temp_file) {
        Ok(metadata) if metadata.is_file() => {
            let file_length = metadata.len();
            if recorded_bytes < file_length {
                if let Ok(file) = OpenOptions::new().write(true).open(&temp_file) {
                    let _ = file.set_len(recorded_bytes);
                }
                recorded_bytes
            } else {
                file_length
            }
        }
        _ if recorded_bytes == 0 => 0,
        _ => return None,
    };
    Some(ResumeInfo {
        url,
        temp_file,
        bytes_received: actual_bytes,
        etag,
        last_modified,
    })
}

/// Builds an `NSURLErrorDomain` error carrying `NSURLSessionDownloadTaskResumeData` in `userInfo`.
pub(super) fn error_with_resume_data(code: isize, resume_bytes: &[u8]) -> Id {
    let resume_data = data::make(resume_bytes);
    let pairs = [
        (
            string::hand_out("NSLocalizedDescription"),
            string::hand_out(error_description(code)),
        ),
        (string::hand_out(RESUME_DATA_ERROR_KEY), resume_data),
    ];
    let info = collections::dictionary_from(&pairs);
    counted::release(resume_data);
    let error = runtime::alloc_instance(runtime::class_named("NSError"));
    let domain = string::hand_out("NSURLErrorDomain");
    let made = runtime::send(error, "initWithDomain:code:userInfo:", &[domain, code as usize, info]);
    counted::release(info);
    made
}
