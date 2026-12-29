//! One web transfer of a session: how long it may take, waiting for a network, and files on disk.
//!
//! Used by `super::session` (`start`) and `crate::loader::android_http` (progress and limits). Uses
//! `super::session_delivery` for the news, `gamebridge_offline`, and `connectivity`.
//!
//! Main parts, in order: `Policy` and `Limits`, `Failure` (Apple's numbers), `Download` (a file that
//! goes away with it), `start` and `transfer`, copying in pieces, and the live request on each system.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gamebridge_offline::{answer_global, global_mode, record_global_exchange, OfflineMode, Request, Response};

use super::conversation::{converse_asking, follow, Jar};
use super::film_fetch;
use super::redirects::task_goes_on;
use super::session_delivery::{self, TaskKind};
use crate::apple::core_data::foundation;
use crate::apple::services::connectivity;
use crate::apple_objects::runtime::Id;

const REQUEST_TIMEOUT: f64 = 60.0;
const RESOURCE_TIMEOUT: f64 = 604_800.0;
const MAX_SECONDS: f64 = i32::MAX as f64 / 1000.0;
const CHUNK_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub(super) struct Policy {
    idle: Duration,
    resource: Duration,
    waits: bool,
    jar: Jar,
}

#[derive(Clone, Copy)]
pub struct Limits {
    pub idle: Duration,
    pub resource: Duration,
}

impl Limits {
    #[cfg(target_os = "android")]
    pub(crate) fn legacy() -> Self {
        Self {
            idle: Duration::from_secs(20),
            resource: Duration::from_secs(MAX_SECONDS as u64),
        }
    }
}

fn duration(value: f64, fallback: f64) -> Duration {
    let seconds = if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    };
    Duration::from_secs_f64(seconds.clamp(0.001, MAX_SECONDS))
}

impl Policy {
    pub(super) fn new(request: f64, resource: f64, explicit: Option<f64>, waits: bool, jar: Jar) -> Self {
        Self {
            idle: duration(explicit.unwrap_or(request), REQUEST_TIMEOUT),
            resource: duration(resource, RESOURCE_TIMEOUT),
            waits,
            jar,
        }
    }
}

#[derive(Clone, Copy)]
pub enum Failure {
    Offline,
    Connect,
    Timeout,
    CreateFile,
    WriteFile,
    TooManyRedirects,
    Cancelled,
    UnknownHost,
    InsecureRedirect,
    TooLarge,
}

impl Failure {
    /// A connection that failed while the phone has no network is told as "offline", as on the iPhone.
    pub(super) fn told(self) -> Self {
        match self {
            Self::Connect | Self::UnknownHost if connectivity::current() == connectivity::Path::Unavailable => {
                Self::Offline
            }
            other => other,
        }
    }

    pub(super) fn code(self) -> isize {
        match self {
            Self::Offline => -1009,
            Self::Connect => -1004,
            Self::Timeout => -1001,
            Self::CreateFile => -3000,
            Self::WriteFile => -3003,
            Self::TooManyRedirects => -1007,
            Self::Cancelled => -999,
            Self::UnknownHost => -1003,
            Self::InsecureRedirect => -1022,
            Self::TooLarge => -1103,
        }
    }
}

pub(super) struct Download(PathBuf);

impl Download {
    /// A new empty file of its own.
    pub(super) fn new() -> Result<(Self, File), Failure> {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let folder = Path::new(&foundation::home()).join("tmp");
        std::fs::create_dir_all(&folder).map_err(|_| Failure::CreateFile)?;
        loop {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = folder.join(format!("gb-download-{}-{number}", std::process::id()));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => return Ok((Self(path), file)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(Failure::CreateFile),
            }
        }
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub(super) fn start(task: Id, kind: TaskKind, request: Request, policy: Policy) {
    if global_mode() == OfflineMode::Off {
        session_delivery::transfer_failed(task, Failure::Offline);
        return;
    }
    std::thread::spawn(move || {
        if let Err(error) = transfer(task, kind, &request, policy).map_err(Failure::told) {
            session_delivery::transfer_failed(task, error);
        }
    });
}

fn transfer(task: Id, kind: TaskKind, request: &Request, policy: Policy) -> Result<(), Failure> {
    let started = Instant::now();
    let remaining = || policy.resource.saturating_sub(started.elapsed());
    // Without waiting it is tried anyway: the phone may only be unsure about its network.
    let away = global_mode().reaches_internet() && connectivity::current() == connectivity::Path::Unavailable;
    if away && policy.waits {
        session_delivery::waiting_for_connectivity(task);
        connectivity::wait_for_change(remaining(), || session_delivery::cancelled(task));
    }
    if session_delivery::cancelled(task) {
        return Err(Failure::Cancelled);
    }
    let resource = remaining();
    if resource.is_zero() {
        return Err(Failure::Timeout);
    }
    let limits = Limits {
        idle: policy.idle,
        resource,
    };
    let goes_on = |address: &str, answer: &Response, next: Request| task_goes_on(task, address, answer, next);
    match global_mode() {
        OfflineMode::Off => Err(Failure::Offline),
        OfflineMode::Offline => {
            let ask = |asked: &Request| answer_global(asked).ok_or(Failure::Offline);
            let answer = follow(request, ask, goes_on)?;
            if kind == TaskKind::Download {
                let (download, mut file) = Download::new()?;
                let length = copy_response(task, &answer, &mut file, started, policy.resource)?;
                session_delivery::download_arrived(task, answer, download, length);
            } else {
                session_delivery::answer_arrived(task, Some(answer));
            }
            Ok(())
        }
        OfflineMode::Record | OfflineMode::Online => {
            if kind == TaskKind::Download {
                let (download, file) = Download::new()?;
                drop(file);
                let ask = |asked: &Request| live(asked, limits, Some(download.path()), task);
                let mut answer = converse_asking(request, policy.jar, ask, goes_on)?;
                let length = std::fs::metadata(download.path())
                    .map_err(|_| Failure::WriteFile)?
                    .len();
                answer.blob_path = Some(download.path().to_path_buf());
                if !session_delivery::cancelled(task) {
                    let _ = record_global_exchange(request, &answer);
                    session_delivery::download_arrived(task, answer, download, length);
                }
            } else {
                let ask = |asked: &Request| live(asked, limits, None, task);
                let answer = converse_asking(request, policy.jar, ask, goes_on)?;
                if !session_delivery::cancelled(task) {
                    let _ = record_global_exchange(request, &answer);
                    session_delivery::answer_arrived(task, Some(answer));
                }
            }
            Ok(())
        }
    }
}

fn copy_response(
    task: Id,
    answer: &Response,
    output: &mut File,
    started: Instant,
    limit: Duration,
) -> Result<u64, Failure> {
    let (reader, known) =
        gamebridge_offline::response_reader::response_reader(answer).map_err(|_| Failure::WriteFile)?;
    copy_pieces(task, reader, output, known, started, limit)
}

pub(super) fn save_protocol_download(body: &[u8]) -> Result<Download, Failure> {
    let (download, mut file) = Download::new()?;
    file.write_all(body).map_err(|_| Failure::WriteFile)?;
    Ok(download)
}

fn copy_pieces(
    task: Id,
    mut reader: impl Read,
    output: &mut File,
    known: Option<u64>,
    started: Instant,
    limit: Duration,
) -> Result<u64, Failure> {
    let mut piece = vec![0; CHUNK_BYTES];
    let mut total = 0u64;
    // A film's piece has no task to cancel it, only a size it must not pass.
    let film = film_fetch::limit();
    loop {
        if film.is_none() && session_delivery::cancelled(task) {
            return Err(Failure::Cancelled);
        }
        if started.elapsed() >= limit {
            return Err(Failure::Timeout);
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
        session_delivery::download_progress(task, count as u64, total, known);
    }
}

#[cfg(target_os = "android")]
pub(super) fn live(request: &Request, limits: Limits, path: Option<&Path>, task: Id) -> Result<Response, Failure> {
    crate::doors::media::perform_live_http(request, limits, path, task)
}

/// Receives progress from Android after a download chunk reaches disk.
#[cfg(target_os = "android")]
pub fn android_progress(task: Id, count: u64, total: u64, expected: Option<u64>) -> bool {
    if let Some(most) = film_fetch::limit() {
        return total <= most;
    }
    if session_delivery::cancelled(task) {
        return false;
    }
    session_delivery::download_progress(task, count, total, expected);
    true
}

#[cfg(not(target_os = "android"))]
pub(super) fn live(request: &Request, limits: Limits, path: Option<&Path>, task: Id) -> Result<Response, Failure> {
    use std::process::{Command, Stdio};

    let (head, _) = Download::new()?;
    let mut command = Command::new("curl");
    command.args(["--silent", "--globoff", "--http1.1", "--compressed", "--dump-header"]);
    command.arg(head.path()).args([
        "--max-time",
        &limits.resource.as_secs_f64().to_string(),
        "--connect-timeout",
        &limits.idle.as_secs_f64().to_string(),
        "--speed-time",
        &limits.idle.as_secs().max(1).to_string(),
        "--speed-limit",
        "1",
    ]);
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
    if !request.body.is_empty() {
        command.args(["--header", "Expect:", "--data-binary", "@-"]);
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
    let reader = child.stdout.take();
    let started = Instant::now();
    let result = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            if let Some(mut input) = input {
                let _ = input.write_all(&request.body);
            }
        });
        let copied = (|| {
            let mut reader = reader.ok_or(Failure::Connect)?;
            if let Some(path) = path {
                let mut output = File::create(path).map_err(|_| Failure::CreateFile)?;
                copy_pieces(task, reader, &mut output, None, started, limits.resource)?;
                Ok(Vec::new())
            } else {
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes).map_err(|_| Failure::Connect)?;
                Ok(bytes)
            }
        })();
        if copied.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|_| Failure::Connect)?;
        let _ = writer.join();
        if status.success() {
            copied
        } else if status.code() == Some(28) {
            Err(Failure::Timeout)
        } else if status.code() == Some(6) {
            Err(Failure::UnknownHost)
        } else {
            copied.and(Err(Failure::Connect))
        }
    })?;
    let head = std::fs::read_to_string(head.path()).map_err(|_| Failure::Connect)?;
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
    Ok(Response::from_parts(status, headers, result))
}
