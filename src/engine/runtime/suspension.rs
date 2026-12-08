//! Mach suspension for guest threads, used by the iPhone compatibility layer.
//! Uses the runner's guest-entry gate and Unicorn interruption to stop execution.
//! Keeps suspend counts and snapshots separate from signal-handler register storage.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use unicorn_engine::RegisterARM;

use super::guest_lock::{stop_unicorn_run, without_gil_for_suspension};
use super::parallel::{Runner, IN_GUEST, PARKED};
use super::{live_native, Uc};
use crate::android::system_calls::threads;

static ENABLED: AtomicBool = AtomicBool::new(false);
const THUMB: u32 = 1 << 5;
const USER_MODE: u32 = 0x10;
const CONDITION_FLAGS: u32 = 0xF000_0000;
const RETRY: Duration = Duration::from_millis(1);

#[derive(Default)]
pub(super) struct Suspension {
    count: AtomicU32,
    snapshots: Mutex<Snapshots>,
    changed: Condvar,
}

#[derive(Default)]
struct Snapshots {
    saved: Option<[u32; 17]>,
    stopped: Option<[u32; 17]>,
}

impl Suspension {
    pub(super) fn requested(&self) -> bool {
        self.count.load(Ordering::SeqCst) != 0
    }

    pub(super) fn save(&self, registers: [u32; 17]) {
        self.restore(Some(registers));
    }

    pub(super) fn saved(&self) -> Option<[u32; 17]> {
        self.snapshots.lock().unwrap().saved
    }

    pub(super) fn restore(&self, registers: Option<[u32; 17]>) {
        self.snapshots.lock().unwrap().saved = registers;
    }
}

/// Enables register publication at engine boundaries for Mach guests.
pub fn enable_thread_suspension() {
    ENABLED.store(true, Ordering::Relaxed);
}

pub(super) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Returns ports for live guest identities with attached engines.
pub fn thread_ports() -> Vec<u32> {
    threads::all_live_identities()
        .into_iter()
        .filter(|identity| identity.runner.lock().unwrap().is_some())
        .map(|identity| identity.handle)
        .collect()
}

/// Adds a suspend count and waits until the target has left guest execution.
pub fn suspend_thread(port: u32) -> bool {
    let Some(identity) = threads::identity(port) else {
        return false;
    };
    let Some(runner) = identity.runner.lock().unwrap().clone() else {
        return false;
    };
    let suspension = &runner.suspension;
    {
        let _snapshots = suspension.snapshots.lock().unwrap();
        let Some(count) = suspension.count.load(Ordering::SeqCst).checked_add(1) else {
            return false;
        };
        suspension.count.store(count, Ordering::SeqCst);
    }
    if threads::existing_current_handle() == Some(port) {
        return true; // The host-call return gate stops the caller.
    }
    without_gil_for_suspension(|| {
        let mut snapshots = suspension.snapshots.lock().unwrap();
        loop {
            if identity.exiting.load(Ordering::SeqCst) {
                return false;
            }
            if !suspension.requested() {
                return true;
            }
            let helper = identity.helper_runner.lock().unwrap().clone();
            let active = helper.as_ref().unwrap_or(&runner);
            if runner.state.load(Ordering::SeqCst) != IN_GUEST && active.state.load(Ordering::SeqCst) != IN_GUEST {
                if snapshots.stopped.is_none() {
                    snapshots.stopped = if helper.is_some() {
                        active.suspension.saved().or(snapshots.saved)
                    } else {
                        snapshots.saved
                    };
                }
                return true;
            }
            for executing in std::iter::once(&runner).chain(helper.as_ref()) {
                if executing.state.load(Ordering::SeqCst) == IN_GUEST {
                    executing.attention.store(1, Ordering::SeqCst);
                    stop_unicorn_run(executing.host_thread);
                }
            }
            snapshots = suspension.changed.wait_timeout(snapshots, RETRY).unwrap().0;
        }
    })
}

/// Removes one suspend count and releases the target when the last count is gone.
pub fn resume_thread(port: u32) -> bool {
    let Some(identity) = threads::identity(port) else {
        return false;
    };
    let Some(runner) = identity.runner.lock().unwrap().clone() else {
        return false;
    };
    let suspension = &runner.suspension;
    let mut snapshots = suspension.snapshots.lock().unwrap();
    let Some(count) = suspension.count.load(Ordering::SeqCst).checked_sub(1) else {
        return false;
    };
    suspension.count.store(count, Ordering::SeqCst);
    if count == 0 {
        snapshots.stopped = None;
        suspension.changed.notify_all();
    }
    true
}

/// Returns the caller's guest ARM state at the entry to the current host call.
pub fn calling_registers(uc: &Uc) -> Option<[u32; 17]> {
    uc.get_data().runner.suspension.saved()
}

/// Returns the guest ARM state saved when a target stopped.
pub fn suspended_registers(port: u32) -> Option<[u32; 17]> {
    let identity = threads::identity(port)?;
    let runner = identity.runner.lock().unwrap().clone()?;
    let stopped = runner.suspension.snapshots.lock().unwrap().stopped;
    stopped
}

/// Finds the runner holding the suspend count for the current guest identity.
pub(super) fn owner(uc: &Uc) -> Arc<Runner> {
    let thread = uc.get_data();
    thread
        .identity
        .runner
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_else(|| Arc::clone(&thread.runner))
}

pub(super) fn wait(uc: &Uc, owner: &Runner) {
    let runner = &uc.get_data().runner;
    let suspension = &owner.suspension;
    let saved = runner.suspension.saved();
    let borrower = uc.get_data().identity.borrower.load(Ordering::SeqCst);
    let executing = borrower == 0 || borrower == runner.helper;
    {
        let mut snapshots = suspension.snapshots.lock().unwrap();
        if executing && suspension.requested() && snapshots.stopped.is_none() {
            snapshots.stopped = saved.or(snapshots.saved);
        }
        runner.state.store(PARKED, Ordering::SeqCst);
        suspension.changed.notify_all();
    }
    without_gil_for_suspension(|| {
        let mut snapshots = suspension.snapshots.lock().unwrap();
        while suspension.requested() {
            snapshots = suspension.changed.wait(snapshots).unwrap();
        }
    });
}

pub(super) fn registers(uc: &Uc, registers: &[u32; 16], resume: u32) -> [u32; 17] {
    let mut result = [0; 17];
    result[..15].copy_from_slice(&registers[..15]);
    result[15] = resume & !1;
    let status = match live_native(uc) {
        Some(native) => USER_MODE | (native.nzcv as u32 & CONDITION_FLAGS) | native.cpsr_other,
        None => uc.reg_read(RegisterARM::CPSR).unwrap() as u32,
    };
    result[16] = (status & !THUMB) | ((resume & 1) * THUMB);
    result
}
