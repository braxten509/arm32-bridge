//! Piece-by-piece readers, temporary download/spool files, and offline transfer helpers.
//!
//! Used by `super::{connection, film_fetch, session_control, session_host_http, session_stream,
//! session_transfer}` and `super::web_tests`. Keeps temporary download/spool files in `<home>/tmp`
//! with automatic deletion on drop, supports resumable partial files, and streams offline responses.
//!
//! Uses `super::{conversation, film_fetch, session_control, session_delivery, session_resume,
//! session_stream, session_transfer, stream_task}`, `gamebridge_offline`,
//! `crate::apple::core_data::foundation`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Download` and `temp_folder`, startup leftover cleanup, `Content-Range`
//! parser, `transfer_offline_download`, `stream_offline_data`, `read_up_to`, and `copy_pieces`.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gamebridge_offline::{Request, Response};

use super::conversation::address_of;
use super::film_fetch;
use super::session_control::TaskGate;
use super::session_delivery;
use super::session_resume::{can_resume, encode_resume_data, ResumeInfo};
use super::session_stream::{self, HeaderAction};
use super::session_transfer::{Failure, CHUNK_BYTES};
use super::stream_task;
use crate::apple::core_data::foundation;
use crate::apple_objects::runtime::Id;

const DOWNLOAD_PREFIX: &str = "gb-download-";
const SPOOL_PREFIX: &str = "gb-spool-";

pub(super) struct Download {
    path: PathBuf,
    keep: bool,
}

impl Download {
    /// A new empty file of its own inside `<home>/tmp`.
    pub(super) fn new() -> Result<(Self, File), Failure> {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let folder = temp_folder()?;
        loop {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = folder.join(format!("{DOWNLOAD_PREFIX}{}-{number}", std::process::id()));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => return Ok((Self { path, keep: false }, file)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(Failure::CreateFile),
            }
        }
    }

    /// Adopts an existing temp or partial download file so it deletes itself on drop unless kept.
    pub(super) fn existing(path: PathBuf) -> Self {
        Self { path, keep: false }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// Disarms deletion on drop and returns the file path so resume data can reference it.
    pub(super) fn keep(mut self) -> PathBuf {
        self.keep = true;
        self.path.clone()
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub(super) fn temp_folder() -> Result<PathBuf, Failure> {
    let folder = Path::new(&foundation::home()).join("tmp");
    std::fs::create_dir_all(&folder).map_err(|_| Failure::CreateFile)?;
    Ok(folder)
}

/// Removes stale download and spool temp files left by earlier runs in the game's `tmp` folder.
///
/// Only files matching our own `gb-download-<pid>-...` and `gb-spool-<pid>-...` prefixes from a
/// different process ID are touched; every other file in `tmp` is left alone.
pub fn cleanup_stale_temp_files() {
    let folder = Path::new(&foundation::home()).join("tmp");
    let Ok(entries) = std::fs::read_dir(&folder) else {
        return;
    };
    let current_pid = std::process::id().to_string();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(text) = name.to_str() else { continue };
        let rest = text
            .strip_prefix(DOWNLOAD_PREFIX)
            .or_else(|| text.strip_prefix(SPOOL_PREFIX));
        let Some(rest) = rest else { continue };
        let Some((pid_part, _)) = rest.split_once('-') else {
            continue;
        };
        if !pid_part.is_empty() && pid_part.bytes().all(|byte| byte.is_ascii_digit()) && pid_part != current_pid {
            let path = entry.path();
            if path.is_file() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// Parses `Content-Range: bytes <start>-<end>/<total|*>`, returning `(start, optional_total)`.
pub(super) fn parse_content_range(answer: &Response) -> Option<(u64, Option<u64>)> {
    let raw = answer.header("Content-Range")?.trim();
    let rest = raw
        .strip_prefix("bytes ")
        .or_else(|| raw.strip_prefix("BYTES "))
        .or_else(|| {
            raw.get(..6)
                .filter(|prefix| prefix.eq_ignore_ascii_case("bytes "))
                .map(|_| &raw[6..])
        })?
        .trim();
    let (range_part, total_part) = match rest.split_once('/') {
        Some((range, total)) => (range.trim(), total.trim()),
        None => (rest, "*"),
    };
    let (start_part, _) = range_part.split_once('-')?;
    let start = start_part.trim().parse::<u64>().ok()?;
    let total = if total_part == "*" {
        None
    } else {
        total_part.parse::<u64>().ok()
    };
    Some((start, total))
}

pub(super) fn expected_total_from_range(answer: &Response, offset: u64) -> i64 {
    if let Some((_, Some(total))) = parse_content_range(answer) {
        return total as i64;
    }
    answer
        .header("Content-Length")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map_or(-1, |remaining| offset.saturating_add(remaining) as i64)
}

pub(super) fn transfer_offline_download(
    task: Id,
    request: &Request,
    answer: Response,
    resume_info: Option<ResumeInfo>,
    gate: &TaskGate,
    started_mark: Duration,
    limit: Duration,
) -> Result<(), (Failure, Option<Vec<u8>>)> {
    let resumable = resume_info.as_ref().filter(|info| info.bytes_received > 0);
    let (download, mut file, initial_offset) = if let Some(info) = resumable {
        if answer.status == 416 {
            return Err((Failure::RestartFromZero, None));
        }
        let actual_length = std::fs::metadata(&info.temp_file).ok().map(|meta| meta.len());
        let range = (answer.status == 206).then(|| parse_content_range(&answer)).flatten();
        if answer.status == 206
            && actual_length == Some(info.bytes_received)
            && range.is_some_and(|(start, _)| start == info.bytes_received)
        {
            let file = OpenOptions::new()
                .append(true)
                .open(&info.temp_file)
                .map_err(|_| (Failure::CreateFile, None))?;
            let expected = expected_total_from_range(&answer, info.bytes_received);
            session_stream::download_resumed(task, info.bytes_received, expected);
            (Download::existing(info.temp_file.clone()), file, info.bytes_received)
        } else if answer.status == 206 && range.is_none_or(|(start, _)| start != 0) {
            return Err((Failure::RestartFromZero, None));
        } else {
            let file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&info.temp_file)
                .map_err(|_| (Failure::CreateFile, None))?;
            (Download::existing(info.temp_file.clone()), file, 0)
        }
    } else {
        let (download, file) = Download::new().map_err(|error| (error, None))?;
        (download, file, 0)
    };
    let (reader, known) =
        gamebridge_offline::response_reader::response_reader(&answer).map_err(|_| (Failure::WriteFile, None))?;
    let total_known = known.map(|remaining| remaining.saturating_add(initial_offset));
    match copy_pieces(
        task,
        reader,
        &mut file,
        initial_offset,
        total_known,
        Some((gate, started_mark)),
        limit,
    ) {
        Ok(length) => {
            session_stream::download_arrived(task, answer, download, length);
            Ok(())
        }
        Err(failure) => {
            drop(file);
            let resume_bytes = if (gate.wants_resume_data() || failure != Failure::Cancelled)
                && can_resume(&request.method, &answer)
            {
                let written = std::fs::metadata(download.path()).ok().map_or(0, |meta| meta.len());
                if written > 0 {
                    let info = ResumeInfo {
                        url: answer.url.clone().unwrap_or_else(|| address_of(request)),
                        temp_file: download.keep(),
                        bytes_received: written,
                        etag: answer.header("ETag").map(str::to_string),
                        last_modified: answer.header("Last-Modified").map(str::to_string),
                    };
                    encode_resume_data(&info)
                } else {
                    None
                }
            } else {
                None
            };
            Err((failure, resume_bytes))
        }
    }
}

/// Streams an offline response body to a data task (handling `BecomeDownload` and `BecomeStream`).
pub(super) fn stream_offline_data(
    task: Id,
    url_object: Id,
    answer: &Response,
    gate: &TaskGate,
    started_mark: Duration,
    limit: Duration,
) -> Result<(), Failure> {
    let (mut reader, known) =
        gamebridge_offline::response_reader::response_reader(answer).map_err(|_| Failure::Connect)?;
    let (first_piece, hit_eof) = read_up_to(&mut reader, CHUNK_BYTES, Some((gate, started_mark)), limit)?;
    let expected = if hit_eof { Some(first_piece.len() as u64) } else { known };
    let action = session_stream::stream_headers_arrived(task, url_object, answer, expected, started_mark, limit)?;
    match action {
        HeaderAction::AllowData { deliver_chunks } => {
            if !first_piece.is_empty() {
                if deliver_chunks {
                    session_stream::stream_chunk_arrived(task, first_piece, started_mark, limit)?;
                } else {
                    session_stream::stream_bytes_counted(task, first_piece.len())?;
                }
            }
            if !hit_eof {
                loop {
                    let (piece, done) = read_up_to(&mut reader, CHUNK_BYTES, Some((gate, started_mark)), limit)?;
                    if !piece.is_empty() {
                        if deliver_chunks {
                            session_stream::stream_chunk_arrived(task, piece, started_mark, limit)?;
                        } else {
                            session_stream::stream_bytes_counted(task, piece.len())?;
                        }
                    }
                    if done {
                        break;
                    }
                }
            }
            session_stream::stream_finished(task);
            Ok(())
        }
        HeaderAction::BecomeDownload { new_task } => {
            let (download, mut file) = Download::new()?;
            let mut total = 0u64;
            if !first_piece.is_empty() {
                file.write_all(&first_piece).map_err(|_| Failure::WriteFile)?;
                total += first_piece.len() as u64;
                session_stream::download_progress(new_task, first_piece.len() as u64, total, expected);
            }
            if !hit_eof {
                total = copy_pieces(
                    new_task,
                    reader,
                    &mut file,
                    total,
                    expected,
                    Some((gate, started_mark)),
                    limit,
                )?;
            }
            drop(file);
            session_stream::download_arrived(new_task, answer.clone(), download, total);
            Ok(())
        }
        HeaderAction::BecomeStream { new_task } => {
            if !first_piece.is_empty() && !stream_task::push_converted_bytes(new_task, first_piece) {
                return Err(Failure::Cancelled);
            }
            if !hit_eof {
                loop {
                    let (piece, done) = read_up_to(&mut reader, CHUNK_BYTES, Some((gate, started_mark)), limit)?;
                    if !piece.is_empty() && !stream_task::push_converted_bytes(new_task, piece) {
                        return Err(Failure::Cancelled);
                    }
                    if done {
                        break;
                    }
                }
            }
            stream_task::finish_converted_body(new_task, Ok(()));
            Ok(())
        }
    }
}

/// Reads up to `target_size` bytes from `reader`, returning `(bytes, reached_eof)`.
pub(super) fn read_up_to(
    reader: &mut dyn Read,
    target_size: usize,
    gate_clock: Option<(&TaskGate, Duration)>,
    limit: Duration,
) -> Result<(Vec<u8>, bool), Failure> {
    let wall_started = Instant::now();
    let mut chunk = Vec::with_capacity(target_size.min(CHUNK_BYTES));
    let mut scratch = vec![0u8; CHUNK_BYTES.min(target_size.max(1))];
    while chunk.len() < target_size {
        if let Some((gate, started_mark)) = gate_clock {
            if !gate.wait_if_suspended() {
                return Err(Failure::Cancelled);
            }
            if gate.active_elapsed_since(started_mark) >= limit {
                return Err(Failure::Timeout);
            }
        } else if wall_started.elapsed() >= limit {
            return Err(Failure::Timeout);
        }
        let wanted = (target_size - chunk.len()).min(scratch.len());
        match reader.read(&mut scratch[..wanted]) {
            Ok(0) => return Ok((chunk, true)),
            Ok(count) => chunk.extend_from_slice(&scratch[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(Failure::Connect),
        }
    }
    Ok((chunk, false))
}

pub(super) fn save_protocol_download(body: &[u8]) -> Result<Download, Failure> {
    let (download, mut file) = Download::new()?;
    file.write_all(body).map_err(|_| Failure::WriteFile)?;
    Ok(download)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn copy_pieces(
    task: Id,
    mut reader: impl Read,
    output: &mut File,
    initial_offset: u64,
    known: Option<u64>,
    gate_clock: Option<(&TaskGate, Duration)>,
    limit: Duration,
) -> Result<u64, Failure> {
    let wall_started = Instant::now();
    let mut piece = vec![0; CHUNK_BYTES];
    let mut total = initial_offset;
    let film = film_fetch::limit();
    loop {
        if let Some((gate, started_mark)) = gate_clock {
            if !gate.wait_if_suspended() {
                return Err(Failure::Cancelled);
            }
            if gate.active_elapsed_since(started_mark) >= limit {
                return Err(Failure::Timeout);
            }
        } else {
            if film.is_none() && task != 0 && session_delivery::cancelled(task) {
                return Err(Failure::Cancelled);
            }
            if wall_started.elapsed() >= limit {
                return Err(Failure::Timeout);
            }
        }
        let count = reader.read(&mut piece).map_err(|_| Failure::Connect)?;
        if count == 0 {
            return Ok(total);
        }
        total += count as u64;
        if film.is_some_and(|most| total > most) {
            return Err(Failure::TooLarge);
        }
        output.write_all(&piece[..count]).map_err(|_| Failure::WriteFile)?;
        if task != 0 {
            session_stream::download_progress(task, count as u64, total, known);
        }
    }
}
