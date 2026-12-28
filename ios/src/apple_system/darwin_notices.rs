//! Darwin notifications between the processes apps run in on the phone.
//!
//! Used by `notifications` (`notify_*`) and by CoreFoundation's Darwin notification center. Each app and extension
//! has a process of its own, so a posted name goes to the others over a local socket of each process place, and
//! only Game Bridge's own processes are heard. A name's state is kept in a file while the process that set it lives.
//! On the PC, where one process runs, nothing is sent and nothing listens.
//!
//! Main parts, in order: the places, `post`, `on_post`, `listen`, the states, and the sockets.

use std::os::fd::AsRawFd;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::PathBuf;
use std::sync::{Mutex, Once, OnceLock};

#[cfg(target_os = "android")]
use std::os::android::net::SocketAddrExt;
#[cfg(not(target_os = "android"))]
use std::os::linux::net::SocketAddrExt;

use crate::apple::shared::shared_folder;

/// The process names' endings, as `IosPlaces.kt` and `AndroidManifest.xml` give them.
const PLACES: [&str; 6] = ["ios", "ios1", "ios2", "ios3", "iosext", "ioswidget"];
/// The longest name passed on.
const MOST_NAME: usize = 1024;

/// What hears a posted name, on any thread.
type Hook = fn(&[u8]);

static HOOKS: Mutex<Vec<Hook>> = Mutex::new(Vec::new());

/// This process's place, `None` where only one process runs.
fn place() -> Option<&'static str> {
    static PLACE: OnceLock<Option<&'static str>> = OnceLock::new();
    *PLACE.get_or_init(|| {
        let line = std::fs::read("/proc/self/cmdline").ok()?;
        let name = line.split(|&byte| byte == 0).next()?;
        let ending = name.rsplit(|&byte| byte == b':').next()?;
        PLACES.into_iter().find(|place| place.as_bytes() == ending)
    })
}

fn address(place: &str) -> std::io::Result<SocketAddr> {
    // SAFETY: the call reads the process's user number.
    let user = unsafe { libc::getuid() };
    SocketAddr::from_abstract_name(format!("gamebridge-darwin-{user}-{place}"))
}

/// Posts `name`: to this process and to the others.
pub fn post(name: &[u8]) {
    deliver(name);
    let Some(own) = place() else { return };
    if name.len() > MOST_NAME {
        return;
    }
    // What the app wrote for the others to read is there before they hear.
    crate::apple::core_data::foundation::save_changed_defaults();
    let Ok(socket) = UnixDatagram::unbound() else {
        return;
    };
    // Never waits: a process that is frozen or gone misses the word.
    if socket.set_nonblocking(true).is_err() {
        return;
    }
    for other in PLACES.into_iter().filter(|&other| other != own) {
        if let Ok(to) = address(other) {
            let _ = socket.send_to_addr(name, &to);
        }
    }
}

fn deliver(name: &[u8]) {
    super::notifications::heard(name);
    let hooks: Vec<Hook> = HOOKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    hooks.into_iter().for_each(|hook| hook(name));
}

/// Has `hook` hear every name posted here or by another process.
pub fn on_post(hook: Hook) {
    let mut hooks = HOOKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !hooks.contains(&hook) {
        hooks.push(hook);
    }
}

/// Starts hearing the other processes; only an app that watches a name pays for it.
pub fn listen() {
    static STARTED: Once = Once::new();
    let Some(own) = place() else { return };
    STARTED.call_once(|| {
        let socket = address(own).and_then(|own| UnixDatagram::bind_addr(&own));
        let socket = match socket.and_then(|socket| ask_who_sends(&socket).map(|()| socket)) {
            Ok(socket) => socket,
            Err(error) => {
                crate::log!("notify: other apps can't be heard: {error}");
                return;
            }
        };
        let started = std::thread::Builder::new()
            .name("darwin-notices".into())
            .spawn(move || loop {
                if let Some(name) = receive(&socket) {
                    deliver(&name);
                }
            });
        if let Err(error) = started {
            crate::log!("notify: other apps can't be heard: {error}");
        }
    });
}

// ----- States -----

fn state_file(name: &[u8]) -> PathBuf {
    let hex: String = name.iter().take(100).map(|byte| format!("{byte:02x}")).collect();
    shared_folder::root().join("darwin").join(hex)
}

/// Keeps a name's state where the other processes can read it.
pub fn keep_state(name: &[u8], state: u64) {
    if place().is_some() {
        let text = format!("{} {state}", std::process::id());
        let _ = shared_folder::write_atomically(&state_file(name), text.as_bytes(), 0o600);
    }
}

/// The state another process set, while that process lives.
pub fn kept_state(name: &[u8]) -> Option<u64> {
    place()?;
    let text = std::fs::read_to_string(state_file(name)).ok()?;
    let (process, state) = text.split_once(' ')?;
    let alive = std::path::Path::new(&format!("/proc/{}", process.parse::<u32>().ok()?)).exists();
    alive.then(|| state.parse().ok()).flatten()
}

// ----- The socket -----

fn ask_who_sends(socket: &UnixDatagram) -> std::io::Result<()> {
    let on: libc::c_int = 1;
    // SAFETY: the option reads one number of the size given.
    let done = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PASSCRED,
            (&raw const on).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if done == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// One name, when it came from a process of Game Bridge's own.
fn receive(socket: &UnixDatagram) -> Option<Vec<u8>> {
    let mut name = vec![0u8; MOST_NAME];
    let mut about = [0u64; 16];
    let mut part = libc::iovec {
        iov_base: name.as_mut_ptr().cast(),
        iov_len: name.len(),
    };
    // SAFETY: an all-zero message header is an empty one.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &raw mut part;
    message.msg_iovlen = 1;
    message.msg_control = about.as_mut_ptr().cast();
    message.msg_controllen = size_of_val(&about) as _;
    // SAFETY: the header points at buffers of the lengths it says, alive for the call.
    let length = unsafe { libc::recvmsg(socket.as_raw_fd(), &raw mut message, libc::MSG_CMSG_CLOEXEC) };
    let length = usize::try_from(length).ok()?;
    // SAFETY: the kernel filled the control buffer; the first header is checked before it is read.
    let ours = unsafe {
        let first = libc::CMSG_FIRSTHDR(&raw const message);
        !first.is_null()
            && (*first).cmsg_level == libc::SOL_SOCKET
            && (*first).cmsg_type == libc::SCM_CREDENTIALS
            && std::ptr::read_unaligned(libc::CMSG_DATA(first).cast::<libc::ucred>()).uid == libc::getuid()
    };
    name.truncate(length);
    ours.then_some(name)
}
