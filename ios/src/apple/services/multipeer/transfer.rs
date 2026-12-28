//! Files of a session: `sendResourceAtURL:…` on one side, the file in `tmp` and its news on the other.
//!
//! Used by `super::session`. A file travels as its name, then its bytes in pieces, then the end. What
//! arrives is handled on the delegates' queue.
//!
//! Main parts, in order: sending, receiving, and the progress object.

use std::fs::File;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, MutexGuard};

use super::net::{self, Connection};
use super::session::{connection_to, failure};
use super::{identifier, on_delegate_queue, tell};
use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Small enough that messages of the game get through between the pieces.
const PIECE: usize = 32 * 1024;
/// The length of the number each piece starts with.
const NUMBER: usize = 36;
/// Files that may be arriving at one time, from one player and in all, and the largest taken.
const MOST_FROM_ONE: usize = 4;
const MOST_ARRIVING: usize = 16;
const LARGEST_FILE: u64 = 2 * 1024 * 1024 * 1024;
/// `MCErrorUnknown` and `MCErrorNotConnected`.
const UNKNOWN: isize = 0;
const NOT_CONNECTED: isize = 1;

pub(super) extern "C" fn send_resource(this: Id, _: Sel, url: Id, name: Id, peer: Id, block: usize) -> Id {
    let done = DoneBlock::new(block, &[]);
    let path = if url == 0 {
        String::new()
    } else {
        string::get(runtime::send(url, "path", &[]))
    };
    let name = if name == 0 { String::new() } else { string::get(name) };
    let file = File::open(&path).and_then(|file| Ok((file.metadata()?.len(), file)));
    let connection = connection_to(this, peer);
    let (Some(connection), Ok((size, file))) = (connection, file) else {
        let why = "Peer is not connected or there is no file";
        finish(done, Some((NOT_CONNECTED, why)));
        return 0;
    };
    let progress = progress(size);
    // One hold for the sending thread; the caller's is the autoreleased one.
    counted::retain(progress);
    // A dispatch queue's thread: the game may watch the progress, so its code can run here.
    done_blocks::run(0, move || {
        let sent = send_file(&connection, file, &name, size, progress);
        counted::release(progress);
        let error = (!sent).then_some((UNKNOWN, "The file could not be sent"));
        finish(done, error);
    });
    progress
}

fn send_file(connection: &Connection, mut file: File, name: &str, size: u64, progress: Id) -> bool {
    let number = identifier();
    let mut sent = connection.send_fields(net::RESOURCE, &[&number, name, &size.to_string()]);
    let mut piece = vec![0; PIECE];
    let mut total = 0;
    while sent {
        let read = match file.read(&mut piece) {
            Ok(0) => break,
            Ok(read) => read,
            Err(_) => return false,
        };
        let mut body = number.clone().into_bytes();
        body.extend_from_slice(&piece[..read]);
        sent = connection.send(net::CHUNK, &body);
        total += read;
        runtime::send(progress, "setCompletedUnitCount:", &[total]);
    }
    // The end is told even of a file that changed on the way, so that the other side drops it.
    let ended = sent && connection.send_fields(net::DONE, &[&number]);
    ended && total as u64 == size
}

/// Calls the sender's handler on the delegates' queue, with an error or without.
fn finish(done: Option<DoneBlock>, error: Option<(isize, &'static str)>) {
    let Some(done) = done else {
        return;
    };
    on_delegate_queue(move || {
        let error = error.map_or(0, |(code, why)| failure(code, why));
        done.give(&[error]);
    });
}

struct Arriving {
    connection: u64,
    number: String,
    session: Id,
    peer: Id,
    name: String,
    path: String,
    file: File,
    progress: Id,
    /// The size the sender said.
    size: u64,
    received: u64,
}

static ARRIVING: Mutex<Vec<Arriving>> = Mutex::new(Vec::new());

fn arriving() -> MutexGuard<'static, Vec<Arriving>> {
    ARRIVING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A file name of another phone must not reach outside our folder.
fn plain(name: &str) -> String {
    name.chars()
        .map(|letter| {
            if letter == '/' || letter.is_control() {
                '_'
            } else {
                letter
            }
        })
        .take(60)
        .collect()
}

pub(super) fn began(connection: &Arc<Connection>, session: Id, peer: Id, words: &[String]) {
    let [number, name, size] = words else {
        return;
    };
    let size: u64 = size.parse().unwrap_or(u64::MAX);
    let (from_this, in_all) = {
        let arriving = arriving();
        let from_this = arriving
            .iter()
            .filter(|file| file.connection == connection.number)
            .count();
        (from_this, arriving.len())
    };
    let path = format!("{}/tmp/nearby-{}-{}", bundle::home(), identifier(), plain(name));
    let file = (size <= LARGEST_FILE && from_this < MOST_FROM_ONE && in_all < MOST_ARRIVING)
        .then(|| File::create(&path).ok())
        .flatten();
    let Some(file) = file else {
        crate::log!("nearby players: a file of another player cannot be taken or written");
        return refused(session, peer, name);
    };
    let progress = progress(size);
    counted::retain(progress);
    let shown = string::make(name);
    tell(
        session,
        "session:didStartReceivingResourceWithName:fromPeer:withProgress:",
        &[session, shown, peer, progress],
    );
    counted::release(shown);
    arriving().push(Arriving {
        connection: connection.number,
        number: number.clone(),
        session,
        peer,
        name: name.clone(),
        path,
        file,
        progress,
        size,
        received: 0,
    });
}

/// Tells that a file is not taken at all.
fn refused(session: Id, peer: Id, name: &str) {
    let name = string::make(name);
    let error = failure(UNKNOWN, "The file could not be received");
    tell(
        session,
        "session:didFinishReceivingResourceWithName:fromPeer:atURL:withError:",
        &[session, name, peer, 0, error],
    );
    counted::release(name);
}

pub(super) fn chunk(connection: &Arc<Connection>, body: &[u8]) {
    let Some((number, bytes)) = body.split_at_checked(NUMBER) else {
        return;
    };
    let is_this = |file: &Arriving| file.connection == connection.number && file.number.as_bytes() == number;
    let told = arriving().iter_mut().find(|file| is_this(file)).map(|file| {
        // Never past the size that was said.
        let fits = file.received.saturating_add(bytes.len() as u64) <= file.size;
        let kept = fits && file.file.write_all(bytes).is_ok();
        if kept {
            file.received += bytes.len() as u64;
        }
        (file.progress, file.received, kept)
    });
    match told {
        Some((progress, received, true)) => {
            runtime::send(progress, "setCompletedUnitCount:", &[received as usize]);
        }
        Some((_, _, false)) => {
            for file in take(is_this) {
                finished(file, failure(UNKNOWN, "The file could not be received"));
            }
        }
        None => {}
    }
}

fn take(chosen: impl Fn(&Arriving) -> bool) -> Vec<Arriving> {
    let mut list = arriving();
    let (taken, kept) = std::mem::take(&mut *list).into_iter().partition(|file| chosen(file));
    *list = kept;
    taken
}

pub(super) fn done(connection: &Arc<Connection>, words: &[String]) {
    let number = words.first().map_or("", String::as_str);
    for file in take(|file| file.connection == connection.number && file.number == number) {
        let whole = file.received == file.size && file.file.sync_all().is_ok();
        let error = if whole {
            0
        } else {
            failure(UNKNOWN, "The file did not arrive whole")
        };
        finished(file, error);
    }
}

/// The connection ended: what was still on its way never comes.
pub(super) fn lost(connection: &Arc<Connection>) {
    for file in take(|file| file.connection == connection.number) {
        finished(file, failure(NOT_CONNECTED, "The other player left"));
    }
}

fn finished(file: Arriving, error: Id) {
    let name = string::make(&file.name);
    let path = string::make(&file.path);
    drop(file.file);
    // A file that failed is gone before the delegate hears of it, and no address of it is given.
    let url = if error == 0 {
        runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[path])
    } else {
        let _ = std::fs::remove_file(&file.path);
        0
    };
    tell(
        file.session,
        "session:didFinishReceivingResourceWithName:fromPeer:atURL:withError:",
        &[file.session, name, file.peer, url, error],
    );
    // As on an iPhone the file is gone when the delegate returns, unless it moved it. Already gone is
    // as good.
    let _ = std::fs::remove_file(&file.path);
    counted::release(name);
    counted::release(path);
    counted::release(file.progress);
}

// ----- The progress object -----

fn progress(size: u64) -> Id {
    let class = runtime::class_named("NSProgress");
    runtime::send(class, "progressWithTotalUnitCount:", &[size as usize])
}
