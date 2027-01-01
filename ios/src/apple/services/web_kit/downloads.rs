//! `WKDownload`: saving what a web view doesn't show, where the app's delegate says.
//!
//! Used by `super::loading` when a policy says "download", and `super` for registration. Uses
//! `media::web` for the network and `core_data::data` for the bytes.
//!
//! Main parts, in order: `register`, making downloads, asking where, writing, cancelling and resuming.

use crate::apple::core_data::{data, string};
use crate::apple::screens::controls::{later, tell};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{answer_blocks, counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_release, BlockHeader};

use super::loading;
use super::{cookies, proxies, values, Kept};

/// `NSURLErrorCancelled`, `NSURLErrorCannotCreateFile` and `NSURLErrorNotConnectedToInternet`.
const CANCELLED: isize = -999;
const CANNOT_WRITE: isize = -3000;
const NOT_CONNECTED: isize = -1009;

pub(super) fn register() {
    let download = define_class("WKDownload", "NSObject", 8);
    methods(
        download,
        &[
            ("originalRequest", original_request as usize),
            ("webView", web_view as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("isUserInitiated", user_initiated as usize),
            ("originatingFrame", frame as usize),
            ("progress", progress as usize),
            ("cancel:", cancel as usize),
        ],
    );
    methods(
        runtime::class_named("WKWebView"),
        &[
            ("startDownloadUsingRequest:completionHandler:", start_download as usize),
            (
                "resumeDownloadFromResumeData:completionHandler:",
                resume_download as usize,
            ),
        ],
    );
}

/// A download of what `request` asks for, not yet started.
pub(super) fn from_request(view: Id, request: Id) -> Id {
    let download = super::autoreleased("WKDownload");
    property_set_object(download, "originalRequest", request);
    property_set(download, "webView", view as u64);
    let shown = loading::request_of(view);
    let frame = values::main_frame(view, if shown == 0 { request } else { shown });
    property_set_object(download, "originatingFrame", frame);
    let progress = runtime::send(runtime::class_named("NSProgress"), "progressWithTotalUnitCount:", &[1]);
    property_set_object(download, "progress", progress);
    download
}

/// A download of an answer that is here already.
pub(super) fn from_answer(view: Id, request: Id, response: Id, bytes: Vec<u8>) -> Id {
    let download = from_request(view, request);
    property_set_object(download, "response", response);
    let held = data::make(&bytes);
    property_set_object(download, "content", held);
    counted::release(held);
    download
}

fn part(download: Id, key: &'static str) -> Id {
    property_get(download, key).unwrap_or(0) as Id
}

fn cancelled(download: Id) -> bool {
    property_get(download, "cancelled").unwrap_or(0) != 0
}

/// Starts a download once the app had the chance to set its delegate.
pub(super) fn begin(download: Id) {
    super::soon(&[download], move || {
        if cancelled(download) {
            return;
        }
        if part(download, "content") != 0 {
            return ask_destination(download);
        }
        let view = part(download, "webView");
        let request = cookies::prepared_request(view, part(download, "originalRequest"));
        let configuration = runtime::send(view, "configuration", &[]);
        let store = runtime::send(configuration, "websiteDataStore", &[]);
        let cookie_storage = crate::apple::screens::controls::script_content::cookie_storage_of_store(store);
        let proxy = proxies::for_view(view);
        let kept = Kept::new(&[download, request, cookie_storage]);
        done_blocks::run(0, move || {
            let answer = proxies::fetch(kept.0[1], proxy, kept.0[2]);
            later(move || {
                let download = kept.0[0];
                if cancelled(download) {
                    return;
                }
                let Some((url, answer)) = answer else {
                    return failed(
                        download,
                        NOT_CONNECTED,
                        "The Internet connection appears to be offline.",
                    );
                };
                let (response, bytes) = crate::apple::media::web::build_ns_http_response(url, &answer);
                property_set_object(download, "response", response);
                counted::release(response);
                let held = data::make(&bytes);
                property_set_object(download, "content", held);
                counted::release(held);
                ask_destination(download);
            });
        });
    });
}

fn failed(download: Id, code: isize, text: &str) {
    let error = super::error("NSURLErrorDomain", code, text);
    tell(
        part(download, "delegate"),
        "download:didFailWithError:resumeData:",
        &[download, error, resume_data(download)],
    );
}

fn resume_data(download: Id) -> Id {
    let url = runtime::send(part(download, "originalRequest"), "URL", &[]);
    counted::autorelease(data::make(super::address_of(url).as_bytes()))
}

fn ask_destination(download: Id) {
    let delegate = part(download, "delegate");
    let message = "download:decideDestinationUsingResponse:suggestedFilename:completionHandler:";
    if delegate == 0 || !runtime::responds(delegate, message) {
        return failed(download, CANCELLED, "No delegate took the download");
    }
    let response = part(download, "response");
    let name = runtime::send(response, "suggestedFilename", &[]);
    let kept = Kept::new(&[download]);
    let block = answer_blocks::answer_block(Box::new(move |[destination, ..]| {
        let held = Kept::new(&[destination]);
        later(move || write(kept.0[0], held.0.first().copied().unwrap_or(0)));
    }));
    runtime::send(delegate, message, &[download, response, name, block]);
    block_release(block as *mut BlockHeader);
}

/// Writes the content where the delegate said; no place means the download is given up.
fn write(download: Id, destination: Id) {
    if cancelled(download) {
        return;
    }
    if destination == 0 {
        return failed(download, CANCELLED, "cancelled");
    }
    let path = string::get(runtime::send(destination, "path", &[]));
    let bytes = data::bytes(part(download, "content"));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes));
    match written {
        Ok(()) => {
            let progress = part(download, "progress");
            let total = bytes.len().max(1);
            runtime::send(progress, "setTotalUnitCount:", &[total]);
            runtime::send(progress, "setCompletedUnitCount:", &[total]);
            tell(part(download, "delegate"), "downloadDidFinish:", &[download]);
        }
        Err(problem) => failed(download, CANNOT_WRITE, &format!("The file can’t be written: {problem}")),
    }
}

extern "C" fn original_request(this: Id, _: Sel) -> Id {
    part(this, "originalRequest")
}

extern "C" fn web_view(this: Id, _: Sel) -> Id {
    part(this, "webView")
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    part(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

extern "C" fn user_initiated(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn frame(this: Id, _: Sel) -> Id {
    part(this, "originatingFrame")
}

extern "C" fn progress(this: Id, _: Sel) -> Id {
    part(this, "progress")
}

/// Stops the download and hands the handler what resuming needs.
extern "C" fn cancel(this: Id, _: Sel, handler: usize) {
    property_set(this, "cancelled", 1);
    let resume = resume_data(this);
    super::answer_later(handler, [resume, 0, 0], &[resume]);
}

fn started(view: Id, request: Id, handler: usize) {
    let download = from_request(view, request);
    let block = crate::apple_system::mach::block_copy(handler as *mut BlockHeader);
    let block = block as usize;
    super::soon(&[download, view], move || {
        if block != 0 {
            // SAFETY: the handler is a block taking the download, copied above.
            unsafe {
                let header = block as *const BlockHeader;
                let call: extern "C" fn(usize, Id) = std::mem::transmute((*header).invoke);
                call(block, download);
            }
            block_release(block as *mut BlockHeader);
        }
        begin(download);
    });
}

extern "C" fn start_download(this: Id, _: Sel, request: Id, handler: usize) {
    started(this, request, handler);
}

extern "C" fn resume_download(this: Id, _: Sel, resume: Id, handler: usize) {
    let address = String::from_utf8_lossy(&data::bytes(resume)).into_owned();
    let url = super::url_of(&address);
    let request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url]);
    started(this, request, handler);
}
