//! Android API 28 `posix_spawn`, `posix_spawnattr_*`, and `posix_spawn_file_actions_*` handlers.
//!
//! Used by `super::handler` to dispatch all 24 `<spawn.h>` functions. Uses `super::files_directories`
//! (`host_open_flags`) and `crate::engine::runtime`.
//!
//! On 32-bit ARM bionic, both `posix_spawnattr_t` and `posix_spawn_file_actions_t` are 4-byte
//! opaque pointers. Each handle maps into Rust-side attribute/action tables, translated into host
//! `posix_spawn` / `posix_spawnp` structures when spawning a child process.
//!
//! Main parts, in order: types and handle registries, host `<spawn.h>` FFI declarations, `handler`
//! dispatch, and host spawn execution helpers.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_short, c_void, CString};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use super::files_directories::host_open_flags;
use crate::engine::runtime::{mem, without_gil, ArgSource, Handler, Ret};
use crate::handler;

const MAX_ARGV_ENTRIES: usize = 4096;

#[derive(Default, Clone)]
struct SpawnAttributes {
    flags: u16,
    process_group: i32,
    schedule_policy: i32,
    schedule_priority: i32,
    default_signals: u64,
    masked_signals: u64,
}

#[derive(Clone)]
enum SpawnFileAction {
    Close(i32),
    Duplicate {
        fd: i32,
        new_fd: i32,
    },
    Open {
        fd: i32,
        path: CString,
        flags: i32,
        mode: u32,
    },
}

#[repr(C)]
struct HostSpawnAttrBuffer([u64; 48]);

#[repr(C)]
struct HostSpawnFileActionsBuffer([u64; 16]);

static NEXT_SPAWN_HANDLE: AtomicU32 = AtomicU32::new(1);
static SPAWN_ATTRIBUTES: Mutex<Option<HashMap<u32, SpawnAttributes>>> = Mutex::new(None);
static SPAWN_FILE_ACTIONS: Mutex<Option<HashMap<u32, Vec<SpawnFileAction>>>> = Mutex::new(None);

extern "C" {
    fn posix_spawn(
        pid: *mut libc::pid_t,
        path: *const c_char,
        file_actions: *const c_void,
        attributes: *const c_void,
        argv: *const *mut c_char,
        envp: *const *mut c_char,
    ) -> c_int;
    fn posix_spawnp(
        pid: *mut libc::pid_t,
        file: *const c_char,
        file_actions: *const c_void,
        attributes: *const c_void,
        argv: *const *mut c_char,
        envp: *const *mut c_char,
    ) -> c_int;
    fn posix_spawnattr_init(attributes: *mut c_void) -> c_int;
    fn posix_spawnattr_destroy(attributes: *mut c_void) -> c_int;
    fn posix_spawnattr_setflags(attributes: *mut c_void, flags: c_short) -> c_int;
    fn posix_spawnattr_setpgroup(attributes: *mut c_void, pgroup: libc::pid_t) -> c_int;
    fn posix_spawnattr_setschedpolicy(attributes: *mut c_void, policy: c_int) -> c_int;
    fn posix_spawnattr_setschedparam(attributes: *mut c_void, param: *const libc::sched_param) -> c_int;
    fn posix_spawnattr_setsigdefault(attributes: *mut c_void, signals: *const libc::sigset_t) -> c_int;
    fn posix_spawnattr_setsigmask(attributes: *mut c_void, signals: *const libc::sigset_t) -> c_int;
    fn posix_spawn_file_actions_init(actions: *mut c_void) -> c_int;
    fn posix_spawn_file_actions_destroy(actions: *mut c_void) -> c_int;
    fn posix_spawn_file_actions_addclose(actions: *mut c_void, fd: c_int) -> c_int;
    fn posix_spawn_file_actions_adddup2(actions: *mut c_void, fd: c_int, new_fd: c_int) -> c_int;
    fn posix_spawn_file_actions_addopen(
        actions: *mut c_void,
        fd: c_int,
        path: *const c_char,
        flags: c_int,
        mode: libc::mode_t,
    ) -> c_int;
}

/// Dispatches all 24 `<spawn.h>` functions (`posix_spawn*`, `posix_spawnattr_*`, `posix_spawn_file_actions_*`).
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "posix_spawn" | "posix_spawnp" => handler!(|uc, args| {
            let (pid_out, path, actions_slot, attributes_slot, argv_address, envp_address) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let search_path = uc.get_data().current_call == "posix_spawnp";
            Ret::U32(run_posix_spawn(
                pid_out,
                path,
                actions_slot,
                attributes_slot,
                argv_address,
                envp_address,
                search_path,
            ) as u32)
        }),
        "posix_spawnattr_init" => handler!(|uc, args| {
            let slot = args.u32();
            if slot == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            let handle = NEXT_SPAWN_HANDLE.fetch_add(1, Ordering::Relaxed);
            SPAWN_ATTRIBUTES
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(handle, SpawnAttributes::default());
            mem().write_u32(slot, handle);
            Ret::U32(0)
        }),
        "posix_spawnattr_destroy" => handler!(|uc, args| {
            let slot = args.u32();
            if slot == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            let handle = mem().read_u32(slot);
            if let Some(map) = SPAWN_ATTRIBUTES
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .as_mut()
            {
                map.remove(&handle);
            }
            mem().write_u32(slot, 0);
            Ret::U32(0)
        }),
        "posix_spawnattr_getflags" => handler!(|uc, args| {
            let (slot, out) = (args.u32(), args.u32());
            read_attributes(slot, out, |attributes| mem().write_u16(out, attributes.flags))
        }),
        "posix_spawnattr_setflags" => handler!(|uc, args| {
            let (slot, flags) = (args.u32(), args.u32() as u16);
            write_attributes(slot, |attributes| attributes.flags = flags)
        }),
        "posix_spawnattr_getpgroup" => handler!(|uc, args| {
            let (slot, out) = (args.u32(), args.u32());
            read_attributes(slot, out, |attributes| {
                mem().write_u32(out, attributes.process_group as u32)
            })
        }),
        "posix_spawnattr_setpgroup" => handler!(|uc, args| {
            let (slot, group) = (args.u32(), args.i32());
            write_attributes(slot, |attributes| attributes.process_group = group)
        }),
        "posix_spawnattr_getschedpolicy" => handler!(|uc, args| {
            let (slot, out) = (args.u32(), args.u32());
            read_attributes(slot, out, |attributes| {
                mem().write_u32(out, attributes.schedule_policy as u32)
            })
        }),
        "posix_spawnattr_setschedpolicy" => handler!(|uc, args| {
            let (slot, policy) = (args.u32(), args.i32());
            write_attributes(slot, |attributes| attributes.schedule_policy = policy)
        }),
        "posix_spawnattr_getschedparam" => handler!(|uc, args| {
            let (slot, out) = (args.u32(), args.u32());
            read_attributes(slot, out, |attributes| {
                mem().write_u32(out, attributes.schedule_priority as u32)
            })
        }),
        "posix_spawnattr_setschedparam" => handler!(|uc, args| {
            let (slot, parameter) = (args.u32(), args.u32());
            if parameter == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            let priority = mem().read_u32(parameter) as i32;
            write_attributes(slot, |attributes| attributes.schedule_priority = priority)
        }),
        "posix_spawnattr_getsigdefault" => handler!(|uc, args| {
            let (slot, out) = (args.u32(), args.u32());
            read_attributes(slot, out, |attributes| {
                mem().write_u32(out, attributes.default_signals as u32)
            })
        }),
        "posix_spawnattr_getsigdefault64" => handler!(|uc, args| {
            let (slot, out) = (args.u32(), args.u32());
            read_attributes(slot, out, |attributes| mem().write_u64(out, attributes.default_signals))
        }),
        "posix_spawnattr_setsigdefault" => handler!(|uc, args| {
            let (slot, set_address) = (args.u32(), args.u32());
            if set_address == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            let mask = u64::from(mem().read_u32(set_address));
            write_attributes(slot, |attributes| attributes.default_signals = mask)
        }),
        "posix_spawnattr_setsigdefault64" => handler!(|uc, args| {
            let (slot, set_address) = (args.u32(), args.u32());
            if set_address == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            let mask = mem().read_u64(set_address);
            write_attributes(slot, |attributes| attributes.default_signals = mask)
        }),
        "posix_spawnattr_getsigmask" => handler!(|uc, args| {
            let (slot, out) = (args.u32(), args.u32());
            read_attributes(slot, out, |attributes| {
                mem().write_u32(out, attributes.masked_signals as u32)
            })
        }),
        "posix_spawnattr_getsigmask64" => handler!(|uc, args| {
            let (slot, out) = (args.u32(), args.u32());
            read_attributes(slot, out, |attributes| mem().write_u64(out, attributes.masked_signals))
        }),
        "posix_spawnattr_setsigmask" => handler!(|uc, args| {
            let (slot, set_address) = (args.u32(), args.u32());
            if set_address == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            let mask = u64::from(mem().read_u32(set_address));
            write_attributes(slot, |attributes| attributes.masked_signals = mask)
        }),
        "posix_spawnattr_setsigmask64" => handler!(|uc, args| {
            let (slot, set_address) = (args.u32(), args.u32());
            if set_address == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            let mask = mem().read_u64(set_address);
            write_attributes(slot, |attributes| attributes.masked_signals = mask)
        }),
        "posix_spawn_file_actions_init" => handler!(|uc, args| {
            let slot = args.u32();
            if slot == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            let handle = NEXT_SPAWN_HANDLE.fetch_add(1, Ordering::Relaxed);
            SPAWN_FILE_ACTIONS
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(handle, Vec::new());
            mem().write_u32(slot, handle);
            Ret::U32(0)
        }),
        "posix_spawn_file_actions_destroy" => handler!(|uc, args| {
            let slot = args.u32();
            if slot == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            let handle = mem().read_u32(slot);
            if let Some(map) = SPAWN_FILE_ACTIONS
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .as_mut()
            {
                map.remove(&handle);
            }
            mem().write_u32(slot, 0);
            Ret::U32(0)
        }),
        "posix_spawn_file_actions_addclose" => handler!(|uc, args| {
            let (slot, fd) = (args.u32(), args.i32());
            if fd < 0 {
                return Ret::U32(libc::EBADF as u32);
            }
            push_file_action(slot, SpawnFileAction::Close(fd))
        }),
        "posix_spawn_file_actions_adddup2" => handler!(|uc, args| {
            let (slot, fd, new_fd) = (args.u32(), args.i32(), args.i32());
            if fd < 0 || new_fd < 0 {
                return Ret::U32(libc::EBADF as u32);
            }
            push_file_action(slot, SpawnFileAction::Duplicate { fd, new_fd })
        }),
        "posix_spawn_file_actions_addopen" => handler!(|uc, args| {
            let (slot, fd, path, flags, mode) = (args.u32(), args.i32(), args.u32(), args.u32(), args.u32());
            if fd < 0 {
                return Ret::U32(libc::EBADF as u32);
            }
            if path == 0 {
                return Ret::U32(libc::EINVAL as u32);
            }
            let Ok(path_text) = CString::new(mem().null_terminated(path).to_bytes()) else {
                return Ret::U32(libc::EINVAL as u32);
            };
            push_file_action(
                slot,
                SpawnFileAction::Open {
                    fd,
                    path: path_text,
                    flags: host_open_flags(flags),
                    mode,
                },
            )
        }),
        _ => None,
    }
}

fn read_attributes(slot: u32, out: u32, read: impl FnOnce(&SpawnAttributes)) -> Ret {
    if slot == 0 || out == 0 {
        return Ret::U32(libc::EINVAL as u32);
    }
    let handle = mem().read_u32(slot);
    let guard = SPAWN_ATTRIBUTES.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(attributes) = guard.as_ref().and_then(|map| map.get(&handle)) else {
        return Ret::U32(libc::EINVAL as u32);
    };
    read(attributes);
    Ret::U32(0)
}

fn write_attributes(slot: u32, update: impl FnOnce(&mut SpawnAttributes)) -> Ret {
    if slot == 0 {
        return Ret::U32(libc::EINVAL as u32);
    }
    let handle = mem().read_u32(slot);
    let mut guard = SPAWN_ATTRIBUTES.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(attributes) = guard.as_mut().and_then(|map| map.get_mut(&handle)) else {
        return Ret::U32(libc::EINVAL as u32);
    };
    update(attributes);
    Ret::U32(0)
}

fn push_file_action(slot: u32, action: SpawnFileAction) -> Ret {
    if slot == 0 {
        return Ret::U32(libc::EINVAL as u32);
    }
    let handle = mem().read_u32(slot);
    let mut guard = SPAWN_FILE_ACTIONS.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(actions) = guard.as_mut().and_then(|map| map.get_mut(&handle)) else {
        return Ret::U32(libc::EINVAL as u32);
    };
    actions.push(action);
    Ret::U32(0)
}

fn read_guest_string_array(address: u32) -> Vec<CString> {
    if address == 0 {
        return Vec::new();
    }
    let memory = mem();
    let mut items = Vec::new();
    for index in 0..MAX_ARGV_ENTRIES {
        let entry = memory.read_u32(address + index as u32 * 4);
        if entry == 0 {
            break;
        }
        let bytes = memory.null_terminated(entry).to_bytes().to_vec();
        if let Ok(text) = CString::new(bytes) {
            items.push(text);
        }
    }
    items
}

fn build_host_sigset(mask: u64) -> libc::sigset_t {
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    unsafe { libc::sigemptyset(&mut set) };
    for signal in 1..=64i32 {
        if (mask & (1u64 << (signal - 1))) != 0 {
            unsafe { libc::sigaddset(&mut set, signal) };
        }
    }
    set
}

fn run_posix_spawn(
    pid_out: u32,
    path_address: u32,
    actions_slot: u32,
    attributes_slot: u32,
    argv_address: u32,
    envp_address: u32,
    search_path: bool,
) -> i32 {
    if path_address == 0 {
        return libc::EINVAL;
    }
    let Ok(program) = CString::new(mem().null_terminated(path_address).to_bytes()) else {
        return libc::EINVAL;
    };
    let argv_strings = read_guest_string_array(argv_address);
    let envp_strings = if envp_address != 0 {
        Some(read_guest_string_array(envp_address))
    } else {
        None
    };
    let attributes = if attributes_slot != 0 {
        let handle = mem().read_u32(attributes_slot);
        SPAWN_ATTRIBUTES
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .as_ref()
            .and_then(|map| map.get(&handle).cloned())
    } else {
        None
    };
    let actions = if actions_slot != 0 {
        let handle = mem().read_u32(actions_slot);
        SPAWN_FILE_ACTIONS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .as_ref()
            .and_then(|map| map.get(&handle).cloned())
    } else {
        None
    };

    let (status, pid) = without_gil(move || {
        let mut child_pid: libc::pid_t = 0;
        let mut argv_pointers: Vec<*mut c_char> =
            argv_strings.iter().map(|item| item.as_ptr() as *mut c_char).collect();
        argv_pointers.push(std::ptr::null_mut());
        let envp_pointers: Option<Vec<*mut c_char>> = envp_strings.as_ref().map(|entries| {
            let mut list: Vec<*mut c_char> = entries.iter().map(|item| item.as_ptr() as *mut c_char).collect();
            list.push(std::ptr::null_mut());
            list
        });

        let mut host_attributes = HostSpawnAttrBuffer([0; 48]);
        let mut host_actions = HostSpawnFileActionsBuffer([0; 16]);
        let mut attributes_initialized = false;
        let mut actions_initialized = false;
        let mut setup_error = 0i32;

        if let Some(saved) = attributes {
            let raw = std::ptr::from_mut(&mut host_attributes).cast::<c_void>();
            setup_error = unsafe { posix_spawnattr_init(raw) };
            if setup_error == 0 {
                attributes_initialized = true;
                let parameter = libc::sched_param {
                    sched_priority: saved.schedule_priority,
                };
                let default_set = build_host_sigset(saved.default_signals);
                let masked_set = build_host_sigset(saved.masked_signals);
                let checks = [
                    unsafe { posix_spawnattr_setflags(raw, saved.flags as c_short) },
                    unsafe { posix_spawnattr_setpgroup(raw, saved.process_group) },
                    unsafe { posix_spawnattr_setschedpolicy(raw, saved.schedule_policy) },
                    unsafe { posix_spawnattr_setschedparam(raw, &parameter) },
                    unsafe { posix_spawnattr_setsigdefault(raw, &default_set) },
                    unsafe { posix_spawnattr_setsigmask(raw, &masked_set) },
                ];
                if let Some(&first_error) = checks.iter().find(|&&code| code != 0) {
                    setup_error = first_error;
                }
            }
        }

        if setup_error == 0 {
            if let Some(list) = actions {
                let raw = std::ptr::from_mut(&mut host_actions).cast::<c_void>();
                setup_error = unsafe { posix_spawn_file_actions_init(raw) };
                if setup_error == 0 {
                    actions_initialized = true;
                    for action in &list {
                        let code = match action {
                            SpawnFileAction::Close(fd) => unsafe { posix_spawn_file_actions_addclose(raw, *fd) },
                            SpawnFileAction::Duplicate { fd, new_fd } => unsafe {
                                posix_spawn_file_actions_adddup2(raw, *fd, *new_fd)
                            },
                            SpawnFileAction::Open { fd, path, flags, mode } => unsafe {
                                posix_spawn_file_actions_addopen(raw, *fd, path.as_ptr(), *flags, *mode as libc::mode_t)
                            },
                        };
                        if code != 0 {
                            setup_error = code;
                            break;
                        }
                    }
                }
            }
        }

        let result = if setup_error != 0 {
            setup_error
        } else {
            let attributes_pointer = if attributes_initialized {
                std::ptr::from_ref(&host_attributes).cast::<c_void>()
            } else {
                std::ptr::null()
            };
            let actions_pointer = if actions_initialized {
                std::ptr::from_ref(&host_actions).cast::<c_void>()
            } else {
                std::ptr::null()
            };
            let environment_pointer = envp_pointers
                .as_ref()
                .map_or(std::ptr::null(), |entries| entries.as_ptr());
            unsafe {
                if search_path {
                    posix_spawnp(
                        &mut child_pid,
                        program.as_ptr(),
                        actions_pointer,
                        attributes_pointer,
                        argv_pointers.as_ptr(),
                        environment_pointer,
                    )
                } else {
                    posix_spawn(
                        &mut child_pid,
                        program.as_ptr(),
                        actions_pointer,
                        attributes_pointer,
                        argv_pointers.as_ptr(),
                        environment_pointer,
                    )
                }
            }
        };
        if attributes_initialized {
            unsafe { posix_spawnattr_destroy(std::ptr::from_mut(&mut host_attributes).cast::<c_void>()) };
        }
        if actions_initialized {
            unsafe { posix_spawn_file_actions_destroy(std::ptr::from_mut(&mut host_actions).cast::<c_void>()) };
        }
        (result, child_pid)
    });
    if status == 0 && pid_out != 0 {
        mem().write_u32(pid_out, pid as u32);
    }
    status
}
