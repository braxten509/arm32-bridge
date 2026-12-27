//! HTTP(S) media fetcher and byte-range progressive file cache routed through `media::web`.
//!
//! Every fetch names the most bytes it takes, and a part of a file must be the part asked for.
//!
//! Used by `super::{hls_player, mod}` to fetch HLS playlists, segments, AES-128 keys, subtitles,
//! and progressive MP4/MOV/MP3/M4A byte ranges strictly through `crate::apple::media::web::fetch_film`
//! (never opening sockets directly and always obeying the project's online/offline mode).
//!
//! Uses `crate::apple::core_data::foundation`, `crate::apple::media::web`, and `std::fs`.
//!
//! Main parts, in order: URL resolution helpers, `HttpFetch` / `HttpError` types, `fetch_get`
//! and `fetch_head`, and `ProgressiveHttpCache` for byte-range progressive HTTP media playback.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use crate::apple::core_data::foundation;
use crate::apple::media::web;

/// Chunk size fetched per byte-range request for progressive HTTP media playback.
pub(super) const PROGRESSIVE_CHUNK_BYTES: u64 = 256 * 1024;
const MAX_MEDIA_BYTES: u64 = 512 * 1024 * 1024;
/// The most asked for in one range request of a progressive file.
const MOST_PART_BYTES: u64 = 4 * 1024 * 1024;
/// The most bytes of a playlist or subtitle file.
pub(super) const MOST_TEXT_BYTES: u64 = 16 << 20;
/// The most bytes of a key (which is 16 long).
pub(super) const MOST_KEY_BYTES: u64 = 4096;
/// The most bytes of a segment or start-up box, or of the file a part of one is cut from.
pub(super) const MOST_SEGMENT_BYTES: u64 = 128 << 20;
/// `NSURLErrorCannotParseResponse`.
const BAD_ANSWER: isize = -1017;

static NEXT_TEMP_FILE: AtomicUsize = AtomicUsize::new(1);

/// Result of one HTTP fetch via `media::web::fetch_film`.
pub(super) struct HttpFetch {
    pub(super) url: String,
    pub(super) server_host: String,
    pub(super) status: u16,
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: Vec<u8>,
    /// How many bytes of body arrived, wherever they went.
    pub(super) received: u64,
    pub(super) transfer_seconds: f64,
    /// The whole file's length, when the answer was a part of it.
    pub(super) range_total: Option<u64>,
}

/// Network or HTTP failure carrying Apple's `NSURLErrorDomain` status code and metadata.
#[derive(Clone, Debug)]
pub(super) struct HttpError {
    pub(super) domain: &'static str,
    pub(super) code: isize,
    pub(super) message: String,
    pub(super) uri: String,
    pub(super) server_host: String,
    pub(super) headers: Vec<(String, String)>,
}

impl HttpError {
    /// Creates an `NSURLErrorDomain` failure of `url`.
    pub(super) fn url_error(code: isize, message: impl Into<String>, url: &str) -> Self {
        Self {
            domain: "NSURLErrorDomain",
            code,
            message: message.into(),
            uri: url.to_string(),
            server_host: host_of_url(url),
            headers: Vec::new(),
        }
    }

    /// The status the server answered with, when that is what went wrong.
    pub(super) fn http_status(&self) -> Option<isize> {
        (self.domain == "NSURLErrorDomain" && (-599..=-400).contains(&self.code)).then_some(-self.code)
    }

    /// Creates an `AVFoundationErrorDomain` failure (e.g. protected FairPlay content).
    pub(super) fn av_error(code: isize, message: impl Into<String>, uri: &str) -> Self {
        Self {
            domain: "AVFoundationErrorDomain",
            code,
            message: message.into(),
            uri: uri.to_string(),
            server_host: host_of_url(uri),
            headers: Vec::new(),
        }
    }
}

/// Extracts the host portion from an `http://` or `https://` URL string.
pub(super) fn host_of_url(url: &str) -> String {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    let authority = rest.split('/').next().unwrap_or("");
    let without_auth = authority.rsplit('@').next().unwrap_or(authority);
    if let Some(bracketed) = without_auth.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or("").to_string()
    } else {
        without_auth.split(':').next().unwrap_or("").to_string()
    }
}

/// Resolves a relative URI against `base_url` according to RFC 3986 rules.
pub(in crate::apple::media) fn resolve_url(base_url: &str, relative: &str) -> String {
    let trimmed = relative.trim();
    if trimmed.is_empty() {
        return base_url.to_string();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return trimmed.to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("//") {
        let scheme = base_url.split("://").next().unwrap_or("https");
        return format!("{scheme}://{rest}");
    }
    let Some(scheme_end) = base_url.find("://") else {
        return trimmed.to_string();
    };
    let after_scheme = &base_url[scheme_end + 3..];
    let origin_len = after_scheme.find('/').unwrap_or(after_scheme.len());
    let origin = &base_url[..scheme_end + 3 + origin_len];
    if trimmed.starts_with('/') {
        return format!("{origin}{trimmed}");
    }
    let base_no_query = base_url.split(['?', '#']).next().unwrap_or(base_url);
    let directory = match base_no_query.rfind('/') {
        Some(index) if index >= scheme_end + 3 + origin_len => &base_no_query[..=index],
        _ => return format!("{origin}/{trimmed}"),
    };
    normalize_dot_segments(&format!("{directory}{trimmed}"))
}

fn normalize_dot_segments(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_string();
    };
    let after_scheme = &url[scheme_end + 3..];
    let Some(path_offset) = after_scheme.find('/') else {
        return url.to_string();
    };
    let prefix = &url[..scheme_end + 3 + path_offset];
    let path_and_query = &after_scheme[path_offset..];
    let (path, suffix) = match path_and_query.find(['?', '#']) {
        Some(pos) => (&path_and_query[..pos], &path_and_query[pos..]),
        None => (path_and_query, ""),
    };
    let mut stack: Vec<&str> = Vec::new();
    let trailing_slash = path.ends_with('/');
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            part => stack.push(part),
        }
    }
    let joined = if stack.is_empty() {
        "/".to_string()
    } else if trailing_slash {
        format!("/{}/", stack.join("/"))
    } else {
        format!("/{}", stack.join("/"))
    };
    format!("{prefix}{joined}{suffix}")
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

/// `bytes <first>-<last>/<total or *>`.
fn parse_content_range(header: &str) -> Option<(u64, u64, Option<u64>)> {
    let (range, total) = header.strip_prefix("bytes")?.trim().split_once('/')?;
    let (first, last) = range.split_once('-')?;
    let first = first.trim().parse::<u64>().ok()?;
    let last = last.trim().parse::<u64>().ok()?;
    let total = match total.trim() {
        "*" => None,
        total => Some(total.parse::<u64>().ok()?),
    };
    (first <= last && total.is_none_or(|total| last < total)).then_some((first, last, total))
}

/// Executes an HTTP GET (with optional inclusive `byte_range = (start, end)`) via `media::web`,
/// taking at most `most` bytes.
pub(super) fn fetch_get(url: &str, byte_range: Option<(u64, u64)>, most: u64) -> Result<HttpFetch, HttpError> {
    let mut body = Vec::new();
    let mut fetched = fetch_into("GET", url, byte_range, most, &mut body)?;
    fetched.body = body;
    Ok(fetched)
}

/// Executes an HTTP HEAD request via `media::web`.
pub(super) fn fetch_head(url: &str) -> Result<HttpFetch, HttpError> {
    fetch_into("HEAD", url, None, 0, &mut std::io::sink())
}

/// Counts what passes on to the real destination.
struct Counted<'a> {
    into: &'a mut dyn Write,
    bytes: u64,
}

impl Write for Counted<'_> {
    fn write(&mut self, piece: &[u8]) -> std::io::Result<usize> {
        let taken = self.into.write(piece)?;
        self.bytes += taken as u64;
        Ok(taken)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.into.flush()
    }
}

fn fetch_into(
    method: &str,
    url: &str,
    byte_range: Option<(u64, u64)>,
    most: u64,
    into: &mut dyn Write,
) -> Result<HttpFetch, HttpError> {
    let mut headers = Vec::new();
    if let Some((start, end)) = byte_range {
        headers.push(("Range".to_string(), format!("bytes={start}-{end}")));
        // A packed answer would count its range in packed bytes.
        headers.push(("Accept-Encoding".to_string(), "identity".to_string()));
    }
    let started = Instant::now();
    let mut counted = Counted { into, bytes: 0 };
    let response = web::fetch_film(method, url, &headers, most, &mut counted).map_err(|code| {
        let message = if code == -1009 {
            "The Internet connection appears to be offline.".to_string()
        } else {
            format!("Network request failed with error {code}")
        };
        HttpError::url_error(code, message, url)
    })?;
    let received = counted.bytes;
    let elapsed = started.elapsed().as_secs_f64().max(1e-6);
    if response.status >= 400 {
        let mut error = HttpError::url_error(
            -(response.status as isize),
            format!("HTTP {} while loading {url}", response.status),
            url,
        );
        error.headers = response.headers;
        return Err(error);
    }
    let mut range_total = None;
    if response.status == 206 {
        let answered = header_value(&response.headers, "Content-Range").and_then(parse_content_range);
        let fits = byte_range
            .zip(answered)
            .is_some_and(|((start, end), (first, last, total))| {
                // It may only stop early where the file ends.
                let wanted_last = total.map_or(last.min(end), |total| end.min(total - 1));
                first == start && last == wanted_last && received == last - first + 1
            });
        if !fits {
            return Err(HttpError::url_error(
                BAD_ANSWER,
                "The server sent another part than the one asked for",
                url,
            ));
        }
        // A part that stops early with no total told is the end of the file.
        range_total = answered
            .zip(byte_range)
            .and_then(|((_, last, total), (_, end))| total.or_else(|| (last < end).then_some(last + 1)));
    }
    let final_url = response.url.unwrap_or_else(|| url.to_string());
    Ok(HttpFetch {
        server_host: host_of_url(&final_url),
        url: final_url,
        status: response.status,
        headers: response.headers,
        body: Vec::new(),
        received,
        transfer_seconds: elapsed,
        range_total,
    })
}

/// Creates a unique temporary file path inside the sandbox's `tmp/.gamebridge-stream` folder.
pub(super) fn create_temp_media_path(extension: &str) -> Result<PathBuf, String> {
    let directory = PathBuf::from(foundation::home()).join("tmp/.gamebridge-stream");
    std::fs::create_dir_all(&directory).map_err(|error| format!("create stream temp dir: {error}"))?;
    let number = NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
    Ok(directory.join(format!("stream-{}-{number}.{extension}", std::process::id())))
}

struct ProgressiveState {
    file: File,
    intervals: Vec<(u64, u64)>,
    total_bytes: Option<u64>,
    supports_ranges: bool,
    complete: bool,
    bytes_transferred: u64,
    transfer_seconds: f64,
    requests: usize,
}

/// Local sparse-file cache backing progressive HTTP(S) range playback of MP4/MOV/MP3/M4A files.
pub(super) struct ProgressiveHttpCache {
    url: String,
    path: PathBuf,
    state: Mutex<ProgressiveState>,
}

impl Drop for ProgressiveHttpCache {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl ProgressiveHttpCache {
    /// Probes `url` with a byte-range request (or falls back to full download) and primes headers.
    pub(super) fn open(url: &str, extension: &str) -> Result<(Self, f64, u64, String), HttpError> {
        let path = create_temp_media_path(extension).map_err(|reason| HttpError::av_error(-11800, reason, url))?;
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .map_err(|error| HttpError::av_error(-11800, error.to_string(), url))?;

        // A server that ignores the range sends the whole file, which goes straight to the cache.
        let first = fetch_into(
            "GET",
            url,
            Some((0, PROGRESSIVE_CHUNK_BYTES - 1)),
            MAX_MEDIA_BYTES,
            &mut file,
        )?;
        let host = first.server_host.clone();
        let bytes_got = first.received;
        let transfer_time = first.transfer_seconds;
        let (total_bytes, supports_ranges, complete) = if first.status == 206 {
            let total = first.range_total;
            if let Some(size) = total {
                if size > MAX_MEDIA_BYTES {
                    return Err(HttpError::url_error(-1103, "The file is too large to play", url));
                }
                let _ = file.set_len(size);
            }
            (total, true, total.is_some_and(|size| bytes_got >= size))
        } else {
            (Some(bytes_got), false, true)
        };
        let _ = file.flush();

        let intervals = if bytes_got > 0 {
            vec![(0, bytes_got)]
        } else {
            Vec::new()
        };
        let cache = Self {
            url: first.url,
            path,
            state: Mutex::new(ProgressiveState {
                file,
                intervals,
                total_bytes,
                supports_ranges,
                complete,
                bytes_transferred: bytes_got,
                transfer_seconds: transfer_time,
                requests: 1,
            }),
        };
        // For MP4/MOV whose `moov` box sits at the end of the file, fetch the trailing boxes on demand.
        if supports_ranges && !complete {
            let _ = cache.ensure_mp4_header_available();
        }
        Ok((cache, transfer_time, bytes_got, host))
    }

    /// Returns the local cache file path.
    pub(super) fn local_path(&self) -> String {
        self.path.to_string_lossy().to_string()
    }

    /// Returns the resolved remote URL.
    pub(super) fn url(&self) -> &str {
        &self.url
    }

    /// Returns `(downloaded_bytes, total_bytes, complete, requests, bytes_transferred, transfer_seconds)`.
    pub(super) fn stats(&self) -> (u64, Option<u64>, bool, usize, u64, f64) {
        let state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let downloaded: u64 = state
            .intervals
            .iter()
            .map(|(start, end)| end.saturating_sub(*start))
            .sum();
        (
            downloaded,
            state.total_bytes,
            state.complete,
            state.requests,
            state.bytes_transferred,
            state.transfer_seconds,
        )
    }

    /// Ensures the byte range `[start, end)` is in the local sparse cache file, all of it.
    pub(super) fn ensure_range(&self, start: u64, end: u64) -> Result<(u64, f64), HttpError> {
        let (mut bytes, mut seconds) = (0, 0.0);
        loop {
            let (missing_start, missing_end) = {
                let state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if state.complete || !state.supports_ranges {
                    return Ok((bytes, seconds));
                }
                let capped_end = state.total_bytes.map_or(end, |total| end.min(total));
                let missing_start = first_missing(&state.intervals, start);
                if missing_start >= capped_end {
                    return Ok((bytes, seconds));
                }
                let wanted_end = capped_end
                    .max(missing_start.saturating_add(PROGRESSIVE_CHUNK_BYTES))
                    .min(missing_start.saturating_add(MOST_PART_BYTES));
                (
                    missing_start,
                    state.total_bytes.map_or(wanted_end, |total| wanted_end.min(total)),
                )
            };
            if missing_end > MAX_MEDIA_BYTES {
                return Err(HttpError::url_error(-1103, "The file is too large to play", &self.url));
            }
            let fetched = fetch_get(
                &self.url,
                Some((missing_start, missing_end - 1)),
                missing_end - missing_start,
            )?;
            if fetched.status != 206 || fetched.body.is_empty() {
                return Err(HttpError::url_error(
                    BAD_ANSWER,
                    "The server stopped sending parts of the file",
                    &self.url,
                ));
            }
            let got = fetched.body.len() as u64;
            let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            state
                .file
                .seek(SeekFrom::Start(missing_start))
                .and_then(|_| state.file.write_all(&fetched.body))
                .and_then(|_| state.file.flush())
                .map_err(|error| HttpError::av_error(-11800, error.to_string(), &self.url))?;
            merge_interval(&mut state.intervals, missing_start, missing_start + got);
            state.total_bytes = state.total_bytes.or(fetched.range_total);
            if state
                .total_bytes
                .is_some_and(|total| range_covered(&state.intervals, 0, total))
            {
                state.complete = true;
            }
            state.bytes_transferred += got;
            state.transfer_seconds += fetched.transfer_seconds;
            state.requests += 1;
            bytes += got;
            seconds += fetched.transfer_seconds;
        }
    }

    /// Walks top-level ISO BMFF box headers using targeted byte ranges so `moov` at EOF is fetched early.
    fn ensure_mp4_header_available(&self) -> Result<(), HttpError> {
        let total = match self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .total_bytes
        {
            Some(length) if length >= 16 => length,
            _ => return Ok(()),
        };
        let mut offset = 0u64;
        for _ in 0..32 {
            if offset + 16 > total {
                break;
            }
            let _ = self.ensure_range(offset, (offset + 16).min(total))?;
            let mut header = [0u8; 16];
            {
                let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if state.file.seek(SeekFrom::Start(offset)).is_err() || state.file.read_exact(&mut header).is_err() {
                    break;
                }
            }
            let kind = &header[4..8];
            if offset == 0 && !matches!(kind, b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free") {
                return Ok(());
            }
            let mut size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as u64;
            let skip = if size == 1 {
                size = u64::from_be_bytes([
                    header[8], header[9], header[10], header[11], header[12], header[13], header[14], header[15],
                ]);
                16u64
            } else if size == 0 {
                total - offset
            } else {
                8u64
            };
            if size < skip || size > total - offset {
                break;
            }
            if kind == b"moov" {
                let moov_end = (offset + size).min(total);
                let _ = self.ensure_range(offset, moov_end)?;
                return Ok(());
            }
            offset += size;
        }
        Ok(())
    }
}

fn range_covered(intervals: &[(u64, u64)], start: u64, end: u64) -> bool {
    intervals.iter().any(|&(low, high)| low <= start && high >= end)
}

/// The first byte from `start` on that has not arrived.
fn first_missing(intervals: &[(u64, u64)], start: u64) -> u64 {
    intervals
        .iter()
        .find(|&&(low, high)| low <= start && high > start)
        .map_or(start, |&(_, high)| high)
}

fn merge_interval(intervals: &mut Vec<(u64, u64)>, start: u64, end: u64) {
    if end <= start {
        return;
    }
    intervals.push((start, end));
    intervals.sort_unstable_by_key(|&(low, _)| low);
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(intervals.len());
    for (low, high) in intervals.drain(..) {
        if let Some(last) = merged.last_mut() {
            if low <= last.1 {
                last.1 = last.1.max(high);
                continue;
            }
        }
        merged.push((low, high));
    }
    *intervals = merged;
}
