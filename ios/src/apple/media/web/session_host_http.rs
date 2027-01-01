//! Host Linux live HTTP runner built on `curl` for PC testing of `NSURLSession` and `NSURLConnection`.
//!
//! Compiled only on non-Android targets (`#[cfg(not(target_os = "android"))]`) and called by
//! `super::session_transfer`. Uses `libc::poll` on `curl`'s stdout pipe so reads obey active idle
//! and resource deadlines, wake promptly on cancel or upload failure, and always kill and reap `curl`.
//!
//! Uses `super::{connection, film_fetch, session_control, session_pieces, session_stream,
//! session_transfer, stream_task}`, `libc`, and `gamebridge_offline`.
//!
//! Main parts, in order: `PolledPipe`, header parser, `live_curl`, and helper functions for download,
//! streamed (`Allow`/`BecomeDownload`/`BecomeStream`), and spooled response reading.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gamebridge_offline::{global_mode, OfflineMode, Request, Response};

use super::connection;
use super::film_fetch;
use super::session_control::{ActiveTransfer, StreamSink, TaskGate};
use super::session_pieces::{expected_total_from_range, parse_content_range, Download};
use super::session_stream::{self, HeaderAction};
use super::session_transfer::{Failure, Limits, LiveOptions, CHUNK_BYTES};
use super::stream_task;

const SPOOL_THRESHOLD_BYTES: usize = 1024 * 1024;
const POLL_SLICE_MS: i32 = 50;

/// Non-blocking `poll`-guarded wrapper over `curl`'s stdout pipe obeying active deadlines and cancel.
struct PolledPipe<'a> {
    stdout: ChildStdout,
    gate: Option<&'a TaskGate>,
    started_mark: Duration,
    wall_started: Instant,
    idle: Duration,
    resource: Duration,
    abort: &'a AtomicBool,
}

impl<'a> PolledPipe<'a> {
    fn new(
        stdout: ChildStdout,
        gate: Option<&'a TaskGate>,
        started_mark: Duration,
        limits: Limits,
        abort: &'a AtomicBool,
    ) -> Self {
        Self {
            stdout,
            gate,
            started_mark,
            wall_started: Instant::now(),
            idle: limits.idle,
            resource: limits.resource,
            abort,
        }
    }

    fn active_remaining(&self, mark: Duration, wall: Instant, limit: Duration) -> Duration {
        match self.gate {
            Some(gate) => gate.active_remaining_since(mark, limit),
            None => limit.saturating_sub(wall.elapsed()),
        }
    }

    fn read_once(&mut self, buffer: &mut [u8]) -> Result<usize, Failure> {
        let idle_mark = self.gate.map_or(Duration::ZERO, TaskGate::active_now);
        let idle_wall = Instant::now();
        loop {
            if self.abort.load(Ordering::Acquire) {
                return Err(Failure::Connect);
            }
            if let Some(gate) = self.gate {
                if !gate.wait_if_suspended() {
                    return Err(Failure::Cancelled);
                }
            }
            let resource_left = self.active_remaining(self.started_mark, self.wall_started, self.resource);
            let idle_left = self.active_remaining(idle_mark, idle_wall, self.idle);
            let left = resource_left.min(idle_left);
            if left.is_zero() {
                return Err(Failure::Timeout);
            }
            let wait_ms = left.as_millis().min(POLL_SLICE_MS as u128).max(1) as i32;
            let mut descriptor = libc::pollfd {
                fd: self.stdout.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut descriptor, 1, wait_ms) };
            if ready == 0 {
                continue;
            }
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(Failure::Connect);
            }
            match self.stdout.read(buffer) {
                Ok(count) => return Ok(count),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(Failure::Connect),
            }
        }
    }

    fn read_up_to(&mut self, target_size: usize) -> Result<(Vec<u8>, bool), Failure> {
        let mut chunk = Vec::with_capacity(target_size.min(CHUNK_BYTES));
        let mut scratch = vec![0u8; CHUNK_BYTES.min(target_size.max(1))];
        while chunk.len() < target_size {
            let wanted = (target_size - chunk.len()).min(scratch.len());
            let count = self.read_once(&mut scratch[..wanted])?;
            if count == 0 {
                return Ok((chunk, true));
            }
            chunk.extend_from_slice(&scratch[..count]);
        }
        Ok((chunk, false))
    }

    fn read_to_end(&mut self, output: &mut Vec<u8>) -> Result<(), Failure> {
        let mut scratch = vec![0u8; CHUNK_BYTES];
        loop {
            let count = self.read_once(&mut scratch)?;
            if count == 0 {
                return Ok(());
            }
            output.extend_from_slice(&scratch[..count]);
        }
    }
}

fn parse_curl_head(head_path: &Path) -> Result<(u16, Vec<(String, String)>), Failure> {
    let head = std::fs::read_to_string(head_path).map_err(|_| Failure::Connect)?;
    let head = head
        .rsplit("\r\n\r\n")
        .find(|part| part.starts_with("HTTP/"))
        .ok_or(Failure::Connect)?;
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or(Failure::Connect)?;
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| !name.eq_ignore_ascii_case("Content-Encoding"))
        .map(|(name, value)| (name.to_string(), value.trim().to_string()))
        .collect();
    Ok((status, headers))
}

fn is_redirect_head(status: u16, headers: &[(String, String)]) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
        && headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("Location") && !value.is_empty())
}

/// Runs one live HTTP/HTTPS request on Linux using `curl` with polled pipes and resume support.
pub(super) fn live_curl(
    request: &Request,
    limits: Limits,
    options: LiveOptions<'_>,
    transfer: Option<&Arc<ActiveTransfer>>,
) -> Result<Response, Failure> {
    let (head, _) = Download::new()?;
    let mut command = Command::new("curl");
    command.args(["--silent", "--globoff", "--http1.1", "--compressed", "--dump-header"]);
    command
        .arg(head.path())
        .args(["--connect-timeout", &limits.idle.as_secs_f64().to_string()]);
    if request.method == "HEAD" {
        command.args(["--head", "--output", "/dev/null"]);
    } else {
        command.args(["--request", &request.method]);
    }
    for (name, value) in &request.headers {
        if !name.eq_ignore_ascii_case("Host") && !name.eq_ignore_ascii_case("Content-Length") {
            command.args(["--header", &format!("{name}: {value}")]);
        }
    }
    let has_upload = options.stream_upload || !request.body.is_empty();
    if has_upload {
        command.args(["--header", "Expect:", "--data-binary", "@-"]);
        if options.stream_upload {
            if options.upload_length >= 0 {
                command.args(["--header", &format!("Content-Length: {}", options.upload_length)]);
            } else {
                command.args(["--header", "Transfer-Encoding: chunked"]);
            }
        }
    }
    command.arg("--").arg(format!(
        "{}://{}:{}{}",
        request.scheme, request.host, request.port, request.uri
    ));
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| Failure::Connect)?;
    let input = child.stdin.take();
    let stdout = child.stdout.take().ok_or(Failure::Connect)?;
    let gate = transfer.and_then(|active| active.gate.clone());
    let started_mark = transfer.map_or_else(
        || gate.as_deref().map_or(Duration::ZERO, TaskGate::active_now),
        |active| active.started_mark,
    );
    let abort = AtomicBool::new(false);
    let (body, spooled_path) = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let result = write_upload(input, request, options, transfer);
            if result.is_err() {
                abort.store(true, Ordering::Release);
            }
            result
        });
        let mut pipe = PolledPipe::new(stdout, gate.as_deref(), started_mark, limits, &abort);
        let copied = read_response(&mut pipe, head.path(), options, transfer);
        if copied.is_err() || abort.load(Ordering::Acquire) {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|_| Failure::Connect)?;
        let write_result = writer.join().unwrap_or(Err(Failure::Connect));
        if let Err(failure) = write_result {
            if copied.is_ok()
                || matches!(
                    failure,
                    Failure::BodyStreamExhausted | Failure::Cancelled | Failure::Timeout
                )
            {
                return Err(failure);
            }
        }
        let output = copied?;
        if status.success() {
            Ok(output)
        } else if status.code() == Some(28) {
            Err(Failure::Timeout)
        } else if status.code() == Some(6) {
            Err(Failure::UnknownHost)
        } else {
            Err(Failure::Connect)
        }
    })?;
    let (status, headers) = parse_curl_head(head.path())?;
    let mut response = Response::from_parts(status, headers, body);
    response.blob_path = spooled_path;
    Ok(response)
}

fn write_upload(
    input: Option<std::process::ChildStdin>,
    request: &Request,
    options: LiveOptions<'_>,
    transfer: Option<&Arc<ActiveTransfer>>,
) -> Result<(), Failure> {
    let Some(mut input) = input else {
        return Ok(());
    };
    if options.stream_upload {
        if let Some(active) = transfer {
            let mut chunk = vec![0u8; CHUNK_BYTES];
            loop {
                let read = {
                    let mut guard = active.upload.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    match guard.as_mut() {
                        Some(source) => source.read_chunk(&mut chunk)?,
                        None => 0,
                    }
                };
                if read == 0 {
                    break;
                }
                input.write_all(&chunk[..read]).map_err(|_| Failure::Connect)?;
            }
        }
    } else if !request.body.is_empty() {
        input.write_all(&request.body).map_err(|_| Failure::Connect)?;
    }
    Ok(())
}

fn read_response(
    pipe: &mut PolledPipe<'_>,
    head_path: &Path,
    options: LiveOptions<'_>,
    transfer: Option<&Arc<ActiveTransfer>>,
) -> Result<(Vec<u8>, Option<PathBuf>), Failure> {
    if let Some(path) = options.destination {
        return read_download(pipe, head_path, path, options, transfer);
    }
    if options.stream_response {
        return read_streamed(pipe, head_path, transfer);
    }
    read_spooled(pipe)
}

fn read_download(
    pipe: &mut PolledPipe<'_>,
    head_path: &Path,
    path: &Path,
    options: LiveOptions<'_>,
    transfer: Option<&Arc<ActiveTransfer>>,
) -> Result<(Vec<u8>, Option<PathBuf>), Failure> {
    let (first, eof) = pipe.read_up_to(CHUNK_BYTES)?;
    let parsed_head = parse_curl_head(head_path).ok();
    if let (Some(active), Some(parsed)) = (transfer, parsed_head.clone()) {
        *active
            .last_headers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(parsed);
    }
    if parsed_head
        .as_ref()
        .is_some_and(|(code, headers)| is_redirect_head(*code, headers))
    {
        let mut bytes = first;
        if !eof {
            pipe.read_to_end(&mut bytes)?;
        }
        return Ok((bytes, None));
    }
    if options.resume_offset > 0 && parsed_head.as_ref().is_some_and(|(code, _)| *code == 416) {
        return Err(Failure::RestartFromZero);
    }
    let header_response = parsed_head
        .as_ref()
        .map(|(status, headers)| Response::from_parts(*status, headers.clone(), Vec::new()));
    let actual_length = std::fs::metadata(path).ok().map(|meta| meta.len());
    let range = header_response
        .as_ref()
        .filter(|answer| answer.status == 206)
        .and_then(parse_content_range);
    let is_partial = options.resume_offset > 0
        && header_response.as_ref().is_some_and(|answer| answer.status == 206)
        && actual_length == Some(options.resume_offset)
        && range.is_some_and(|(start, _)| start == options.resume_offset);
    if options.resume_offset > 0
        && header_response.as_ref().is_some_and(|answer| answer.status == 206)
        && !is_partial
        && range.is_none_or(|(start, _)| start != 0)
    {
        return Err(Failure::RestartFromZero);
    }
    let expected = header_response.as_ref().and_then(|answer| {
        if is_partial {
            let total = expected_total_from_range(answer, options.resume_offset);
            (total >= 0).then_some(total as u64)
        } else {
            answer
                .header("Content-Length")
                .and_then(|value| value.trim().parse().ok())
        }
    });
    let (mut output, offset) = if is_partial {
        session_stream::download_resumed(
            options.task,
            options.resume_offset,
            expected.map_or(-1, |value| value as i64),
        );
        let file = OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(|_| Failure::CreateFile)?;
        (file, options.resume_offset)
    } else {
        let file = File::create(path).map_err(|_| Failure::CreateFile)?;
        (file, 0)
    };
    let mut total = offset;
    let film = film_fetch::limit();
    if !first.is_empty() {
        total += first.len() as u64;
        if film.is_some_and(|most| total > most) {
            return Err(Failure::TooLarge);
        }
        output.write_all(&first).map_err(|_| Failure::WriteFile)?;
        if options.task != 0 {
            session_stream::download_progress(options.task, first.len() as u64, total, expected);
        }
    }
    if !eof {
        let mut scratch = vec![0u8; CHUNK_BYTES];
        loop {
            let count = pipe.read_once(&mut scratch)?;
            if count == 0 {
                break;
            }
            total += count as u64;
            if film.is_some_and(|most| total > most) {
                return Err(Failure::TooLarge);
            }
            output.write_all(&scratch[..count]).map_err(|_| Failure::WriteFile)?;
            if options.task != 0 {
                session_stream::download_progress(options.task, count as u64, total, expected);
            }
        }
    }
    Ok((Vec::new(), None))
}

fn read_streamed(
    pipe: &mut PolledPipe<'_>,
    head_path: &Path,
    transfer: Option<&Arc<ActiveTransfer>>,
) -> Result<(Vec<u8>, Option<PathBuf>), Failure> {
    let (first, eof) = pipe.read_up_to(CHUNK_BYTES)?;
    let parsed_head = parse_curl_head(head_path).ok();
    let is_redirect = parsed_head
        .as_ref()
        .is_some_and(|(code, headers)| is_redirect_head(*code, headers));
    if !is_redirect {
        if let (Some(active), Some((status, headers))) = (transfer, parsed_head) {
            let header_answer = Response::from_parts(status, headers, Vec::new());
            let expected = if eof {
                Some(first.len() as u64)
            } else {
                header_answer
                    .header("Content-Length")
                    .and_then(|value| value.trim().parse().ok())
            };
            let deliver_data = deliver_headers(active, &header_answer, expected)?;
            *active
                .streamed_response
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
            let mut spool = if global_mode() == OfflineMode::Record {
                Download::new().ok()
            } else {
                None
            };
            if !first.is_empty() {
                if let Some((_, file)) = spool.as_mut() {
                    let _ = file.write_all(&first);
                }
                deliver_chunk(active, first, deliver_data)?;
            }
            if !eof {
                loop {
                    let (piece, done) = pipe.read_up_to(CHUNK_BYTES)?;
                    if !piece.is_empty() {
                        if let Some((_, file)) = spool.as_mut() {
                            let _ = file.write_all(&piece);
                        }
                        deliver_chunk(active, piece, deliver_data)?;
                    }
                    if done {
                        break;
                    }
                }
            }
            return Ok((Vec::new(), spool.map(|(download, _)| download.keep())));
        }
    }
    let mut bytes = first;
    if !eof {
        pipe.read_to_end(&mut bytes)?;
    }
    Ok((bytes, None))
}

fn deliver_headers(active: &ActiveTransfer, answer: &Response, expected: Option<u64>) -> Result<bool, Failure> {
    let sink_kind = {
        let sink = active.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match *sink {
            StreamSink::SessionData { task, url_object, .. } => Some((true, task, url_object)),
            StreamSink::Connection {
                connection, url_object, ..
            } => Some((false, connection, url_object)),
            _ => None,
        }
    };
    let Some((is_session, target, url_object)) = sink_kind else {
        return Err(Failure::Cancelled);
    };
    if is_session {
        match session_stream::stream_headers_arrived(
            target,
            url_object,
            answer,
            expected,
            active.started_mark,
            active.resource_limit,
        )? {
            HeaderAction::AllowData { deliver_chunks } => {
                let mut sink = active.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if let StreamSink::SessionData {
                    deliver_chunks: flag, ..
                } = &mut *sink
                {
                    *flag = deliver_chunks;
                }
                Ok(deliver_chunks)
            }
            HeaderAction::BecomeDownload { new_task } => {
                let (download, file) = Download::new()?;
                *active.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = StreamSink::SessionDownload {
                    task: new_task,
                    download,
                    file,
                    written: 0,
                    expected,
                };
                Ok(true)
            }
            HeaderAction::BecomeStream { new_task } => {
                *active.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
                    StreamSink::SessionStream { task: new_task };
                Ok(true)
            }
        }
    } else {
        let deliver_chunks =
            connection::stream_headers_arrived(target, url_object, answer, expected).ok_or(Failure::Cancelled)?;
        let mut sink = active.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let StreamSink::Connection {
            deliver_chunks: flag, ..
        } = &mut *sink
        {
            *flag = deliver_chunks;
        }
        Ok(deliver_chunks)
    }
}

fn deliver_chunk(active: &ActiveTransfer, chunk: Vec<u8>, deliver_data: bool) -> Result<(), Failure> {
    let mut sink = active.sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match &mut *sink {
        StreamSink::SessionData { task, .. } => {
            let task = *task;
            drop(sink);
            if deliver_data {
                session_stream::stream_chunk_arrived(task, chunk, active.started_mark, active.resource_limit)
            } else {
                session_stream::stream_bytes_counted(task, chunk.len())
            }
        }
        StreamSink::SessionDownload {
            task,
            file,
            written,
            expected,
            ..
        } => {
            file.write_all(&chunk).map_err(|_| Failure::WriteFile)?;
            *written = written.saturating_add(chunk.len() as u64);
            let task = *task;
            let total = *written;
            let expected = *expected;
            drop(sink);
            session_stream::download_progress(task, chunk.len() as u64, total, expected);
            Ok(())
        }
        StreamSink::SessionStream { task } => {
            let task = *task;
            drop(sink);
            if stream_task::push_converted_bytes(task, chunk) {
                Ok(())
            } else {
                Err(Failure::Cancelled)
            }
        }
        StreamSink::Connection { connection, .. } => {
            let connection = *connection;
            drop(sink);
            if !deliver_data {
                return if connection::is_cancelled(connection) {
                    Err(Failure::Cancelled)
                } else {
                    Ok(())
                };
            }
            if connection::stream_chunk_arrived(connection, chunk) {
                Ok(())
            } else {
                Err(Failure::Cancelled)
            }
        }
        StreamSink::None => Ok(()),
    }
}

fn read_spooled(pipe: &mut PolledPipe<'_>) -> Result<(Vec<u8>, Option<PathBuf>), Failure> {
    let mut bytes = Vec::new();
    let mut spool: Option<(Download, File)> = None;
    loop {
        let (piece, done) = pipe.read_up_to(CHUNK_BYTES)?;
        if !piece.is_empty() {
            if let Some((_, file)) = spool.as_mut() {
                file.write_all(&piece).map_err(|_| Failure::WriteFile)?;
            } else if bytes.len() + piece.len() > SPOOL_THRESHOLD_BYTES {
                let (download, mut file) = Download::new()?;
                file.write_all(&bytes).map_err(|_| Failure::WriteFile)?;
                file.write_all(&piece).map_err(|_| Failure::WriteFile)?;
                bytes.clear();
                bytes.shrink_to_fit();
                spool = Some((download, file));
            } else {
                bytes.extend_from_slice(&piece);
            }
        }
        if done {
            break;
        }
    }
    Ok((bytes, spool.map(|(download, _)| download.keep())))
}
