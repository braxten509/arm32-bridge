//! Looking up a server's addresses without waiting: `DNSServiceGetAddrInfo` and the calls around it (`dns_sd.h`).
//!
//! Used by `super::dynamic_store::register`. Uses `crate::apple_system::net::find_addresses` for the lookup itself
//! (so offline play holds here too) and `super::super::network::support` to answer on a game's queue.
//!
//! A query looks up on its own thread. Its answers wait until the game takes them: on the queue it named, or when it
//! calls `DNSServiceProcessResult` after the query's descriptor became readable. A family of addresses the name does
//! not have is answered too, as "no such record" with an empty address of that family; games wait for both.
//!
//! Main parts, in order: Apple's numbers, `Query` and its state, `register`, the C entry points, then the lookup and
//! the handing over of answers.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::super::network::support;
use crate::apple::shared::counted;
use crate::apple_system::net::{find_addresses, Hints};
use crate::loader::symbols::Registry;

const NO_ERROR: i32 = 0;
const ERROR_NO_MEMORY: i32 = -65539;
const ERROR_BAD_PARAMETER: i32 = -65540;
const ERROR_BAD_REFERENCE: i32 = -65541;
const ERROR_NO_SUCH_RECORD: i32 = -65554;
const ERROR_TIMEOUT: i32 = -65568;

const FLAG_MORE_COMING: u32 = 0x1;
const FLAG_ADD: u32 = 0x2;
const FLAG_TIMEOUT: u32 = 0x10000;

const PROTOCOL_IPV4: u32 = 0x1;
const PROTOCOL_IPV6: u32 = 0x2;

const APPLE_FAMILY_ANY: i32 = 0;
const APPLE_FAMILY_IPV4: u8 = 2;
const APPLE_FAMILY_IPV6: u8 = 30;
/// `sizeof(struct sockaddr_in)` and `sizeof(struct sockaddr_in6)`.
const IPV4_ADDRESS_LENGTH: u8 = 16;
const IPV6_ADDRESS_LENGTH: u8 = 28;

/// How long a game may keep an answer, in seconds. The host's lookup does not tell the server's own number.
const KEEP_SECONDS: u32 = 60;
/// How long until a name server that did not answer is asked again.
const ASK_AGAIN: Duration = Duration::from_secs(3);
/// When a query with `kDNSServiceFlagsTimeout` gives up.
const GIVE_UP: Duration = Duration::from_secs(30);

/// `DNSServiceGetAddrInfoReply`.
type Reply = extern "C" fn(*mut c_void, u32, u32, i32, *const c_char, *const u8, u32, *mut c_void);

/// One call of the game's function.
struct Answer {
    error: i32,
    /// An Apple socket address; empty stands for none.
    address: Vec<u8>,
    keep_seconds: u32,
}

#[derive(Default)]
struct QueryState {
    /// Answers the game has not taken yet.
    waiting: Vec<Answer>,
    /// The queue answers go to, held; 0 while the game reads them itself.
    queue: usize,
    /// The game gave the query up: its function is not called any more.
    ended: bool,
}

/// One running lookup. The game's `DNSServiceRef` is its address.
struct Query {
    /// The name with the dot at its end, as Apple hands it back.
    full_name: CString,
    reply: Reply,
    context: usize,
    state: Mutex<QueryState>,
    changed: Condvar,
    /// Readable while answers wait (`DNSServiceRefSockFD`).
    readable: i32,
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { libc::close(self.readable) };
        let queue = self.lock().queue;
        if queue != 0 {
            counted::release(queue);
        }
    }
}

impl Query {
    fn lock(&self) -> MutexGuard<'_, QueryState> {
        self.state.lock().unwrap()
    }
}

/// Registers the address query and the calls that work on any DNS-SD reference.
pub(super) fn register(registry: &mut Registry) {
    registry.function("DNSServiceGetAddrInfo", get_address_info as usize);
    registry.function("DNSServiceSetDispatchQueue", set_dispatch_queue as usize);
    registry.function("DNSServiceRefSockFD", reference_descriptor as usize);
    registry.function("DNSServiceProcessResult", process_result as usize);
    registry.function("DNSServiceRefDeallocate", end_query as usize);
}

unsafe extern "C" fn get_address_info(
    reference_out: *mut *mut c_void,
    flags: u32,
    _interface: u32,
    protocols: u32,
    host_name: *const c_char,
    reply: Option<Reply>,
    context: *mut c_void,
) -> i32 {
    let Some(reply) = reply else {
        return ERROR_BAD_PARAMETER;
    };
    if reference_out.is_null() || host_name.is_null() || protocols & !(PROTOCOL_IPV4 | PROTOCOL_IPV6) != 0 {
        return ERROR_BAD_PARAMETER;
    }
    *reference_out = std::ptr::null_mut();
    let name = CStr::from_ptr(host_name).to_owned();
    let mut full_name = name.to_bytes().to_vec();
    if full_name.is_empty() {
        return ERROR_BAD_PARAMETER;
    }
    if !full_name.ends_with(b".") {
        full_name.push(b'.');
    }
    let readable = libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK);
    if readable < 0 {
        return ERROR_NO_MEMORY;
    }
    let query = Arc::new(Query {
        full_name: CString::new(full_name).unwrap_or_default(),
        reply,
        context: context as usize,
        state: Mutex::default(),
        changed: Condvar::new(),
        readable,
    });
    let protocols = if protocols == 0 {
        PROTOCOL_IPV4 | PROTOCOL_IPV6
    } else {
        protocols
    };
    let reference = Arc::as_ptr(&query) as usize;
    // Listed and handed out first: the answer may come before this function returns.
    queries().lock().unwrap().insert(reference, query.clone());
    *reference_out = reference as *mut c_void;
    let started = std::thread::Builder::new()
        .name("name lookup".into())
        .spawn(move || look_up(&query, &name, protocols, flags & FLAG_TIMEOUT != 0));
    if started.is_err() {
        queries().lock().unwrap().remove(&reference);
        *reference_out = std::ptr::null_mut();
        return ERROR_NO_MEMORY;
    }
    NO_ERROR
}

/// Sends the query's answers to `queue` from now on; a query takes one queue only.
extern "C" fn set_dispatch_queue(reference: *mut c_void, queue: usize) -> i32 {
    let Some(query) = find(reference) else {
        return ERROR_BAD_PARAMETER;
    };
    {
        let mut state = query.lock();
        if queue == 0 || state.queue != 0 {
            return ERROR_BAD_PARAMETER;
        }
        counted::retain(queue);
        state.queue = queue;
        if state.waiting.is_empty() {
            return NO_ERROR;
        }
    }
    hand_over_on(queue, query);
    NO_ERROR
}

/// The descriptor that is readable while answers wait, or -1 without a query.
extern "C" fn reference_descriptor(reference: *mut c_void) -> i32 {
    find(reference).map_or(-1, |query| query.readable)
}

/// Waits for answers and calls the game's function with them, on this thread.
extern "C" fn process_result(reference: *mut c_void) -> i32 {
    if reference.is_null() {
        return ERROR_BAD_PARAMETER;
    }
    let Some(query) = find(reference) else {
        return ERROR_BAD_REFERENCE;
    };
    {
        let mut state = query.lock();
        if state.queue != 0 {
            return ERROR_BAD_PARAMETER;
        }
        while state.waiting.is_empty() && !state.ended {
            state = query.changed.wait(state).unwrap();
        }
    }
    hand_over(&query);
    NO_ERROR
}

/// Ends the query: its function is not called again, and its descriptor closes once nobody uses it.
extern "C" fn end_query(reference: *mut c_void) {
    let Some(query) = queries().lock().unwrap().remove(&(reference as usize)) else {
        return;
    };
    query.lock().ended = true;
    query.changed.notify_all();
}

/// Every query the game holds, by its reference.
fn queries() -> &'static Mutex<HashMap<usize, Arc<Query>>> {
    static QUERIES: OnceLock<Mutex<HashMap<usize, Arc<Query>>>> = OnceLock::new();
    QUERIES.get_or_init(Default::default)
}

fn find(reference: *mut c_void) -> Option<Arc<Query>> {
    queries().lock().unwrap().get(&(reference as usize)).cloned()
}

/// Looks the name up, asking again while no name server answers, and leaves the answers for the game.
///
/// With `gives_up`, the game also hears when the time is over, whether or not it had answers before.
fn look_up(query: &Arc<Query>, name: &CStr, protocols: u32, gives_up: bool) {
    let end = Instant::now() + GIVE_UP;
    let hints = Hints {
        flags: 0,
        family: APPLE_FAMILY_ANY,
        socktype: libc::SOCK_STREAM,
        protocol: libc::IPPROTO_TCP,
    };
    loop {
        match find_addresses(name.as_ptr(), std::ptr::null(), Some(hints)) {
            Ok(entries) => {
                let addresses = entries.into_iter().map(|entry| entry.address).collect();
                deliver(query, answers_for(addresses, protocols));
                break;
            }
            Err(libc::EAI_AGAIN) if !(gives_up && Instant::now() >= end) => {
                if ended_within(query, ASK_AGAIN) {
                    return;
                }
            }
            Err(libc::EAI_AGAIN) => break,
            Err(_) => {
                deliver(query, answers_for(Vec::new(), protocols));
                break;
            }
        }
    }
    if gives_up && !ended_within(query, end.saturating_duration_since(Instant::now())) {
        let time_over = Answer {
            error: ERROR_TIMEOUT,
            address: Vec::new(),
            keep_seconds: 0,
        };
        deliver(query, vec![time_over]);
    }
}

/// Waits for `time`, or less when the game ends the query, and says whether it did.
fn ended_within(query: &Query, time: Duration) -> bool {
    let state = query.lock();
    let waited = query.changed.wait_timeout_while(state, time, |state| !state.ended);
    waited.unwrap().0.ended
}

/// Leaves answers for the game, and calls it when it named a queue.
fn deliver(query: &Arc<Query>, answers: Vec<Answer>) {
    let queue = {
        let mut state = query.lock();
        if state.ended {
            return;
        }
        state.waiting.extend(answers);
        unsafe { libc::eventfd_write(query.readable, 1) };
        query.changed.notify_all();
        state.queue
    };
    if queue != 0 {
        hand_over_on(queue, query.clone());
    }
}

/// The answers for each family asked for: its addresses, or that there is none.
fn answers_for(addresses: Vec<Vec<u8>>, protocols: u32) -> Vec<Answer> {
    let mut answers = Vec::new();
    for (protocol, family, length) in [
        (PROTOCOL_IPV4, APPLE_FAMILY_IPV4, IPV4_ADDRESS_LENGTH),
        (PROTOCOL_IPV6, APPLE_FAMILY_IPV6, IPV6_ADDRESS_LENGTH),
    ] {
        if protocols & protocol == 0 {
            continue;
        }
        let before = answers.len();
        // Apple's socket address starts with its length and its family.
        for address in addresses.iter().filter(|address| address.get(1) == Some(&family)) {
            answers.push(Answer {
                error: NO_ERROR,
                address: address.clone(),
                keep_seconds: KEEP_SECONDS,
            });
        }
        if answers.len() == before {
            let mut address = vec![0; length as usize];
            address[..2].copy_from_slice(&[length, family]);
            answers.push(Answer {
                error: ERROR_NO_SUCH_RECORD,
                address,
                keep_seconds: KEEP_SECONDS,
            });
        }
    }
    answers
}

fn hand_over_on(queue: usize, query: Arc<Query>) {
    support::dispatch_closure(queue, move || hand_over(&query));
}

/// Calls the game's function with each waiting answer, until the game ends the query.
fn hand_over(query: &Query) {
    let answers = {
        let mut state = query.lock();
        let mut count = 0;
        unsafe { libc::eventfd_read(query.readable, &mut count) };
        std::mem::take(&mut state.waiting)
    };
    let total = answers.len();
    for (index, answer) in answers.into_iter().enumerate() {
        // The game may end the query inside its function.
        if query.lock().ended {
            return;
        }
        let more = if index + 1 < total { FLAG_MORE_COMING } else { 0 };
        let address = if answer.address.is_empty() {
            std::ptr::null()
        } else {
            answer.address.as_ptr()
        };
        (query.reply)(
            query as *const Query as *mut c_void,
            FLAG_ADD | more,
            0,
            answer.error,
            query.full_name.as_ptr(),
            address,
            answer.keep_seconds,
            query.context as *mut c_void,
        );
    }
}
