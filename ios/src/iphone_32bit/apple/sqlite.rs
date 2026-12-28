//! SQLite C bindings for 32-bit iPhone games using the bundled `libsqlite3-sys`.
//!
//! Used by `apple::register`. Databases and statements cross as handles; row strings, error
//! messages, and `sqlite3_column_text` results are copied into guest memory with SQLite's
//! lifetime rules, and every SQLite call releases the guest lock so callbacks can re-enter.
//!
//! Uses `libsqlite3_sys`, `arm32_bridge::engine::runtime`, `super::{forget_handle,
//! handle_to_guest, handle_to_host}`, and `super::super::{alloc, cstring, free, function}`.
//!
//! Main parts, in order: destructor sentinel constants, shared text/destructor tables and
//! `RowCallback`, public `register`, and private callback and handle helpers.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, call_guest, mem, stop_with_fault, ArgSource, Ret, Uc};
use arm32_bridge::handler;
use libsqlite3_sys as sql;

use super::{forget_handle, handle_to_guest, handle_to_host};

const SQLITE_STATIC: u32 = 0;
const SQLITE_TRANSIENT: u32 = u32::MAX;

/// Guest copies of `sqlite3_column_text` results, keyed by statement handle and column index.
static TEXTS: Mutex<Option<HashMap<u32, HashMap<i32, u32>>>> = Mutex::new(None);

/// Pending guest `sqlite3_bind_text` destructors keyed by host text address (FIFO per address).
static DESTRUCTORS: Mutex<Option<HashMap<usize, VecDeque<u32>>>> = Mutex::new(None);

/// State passed through `sqlite3_exec`'s context pointer to call the guest row callback.
struct RowCallback {
    uc: *mut Uc,
    function: u32,
    argument: u32,
    error: Option<String>,
}

/// Registers every 32-bit `sqlite3_*` C function stand-in.
pub fn register() {
    super::super::function(
        "sqlite3_config",
        handler!(|_uc, args| {
            let option = args.i32();
            let result = unlocked(|| unsafe {
                match option {
                    sql::SQLITE_CONFIG_SINGLETHREAD
                    | sql::SQLITE_CONFIG_MULTITHREAD
                    | sql::SQLITE_CONFIG_SERIALIZED
                    | sql::SQLITE_CONFIG_PCACHE => sql::sqlite3_config(option),
                    sql::SQLITE_CONFIG_MEMSTATUS
                    | sql::SQLITE_CONFIG_URI
                    | sql::SQLITE_CONFIG_COVERING_INDEX_SCAN
                    | sql::SQLITE_CONFIG_WIN32_HEAPSIZE
                    | sql::SQLITE_CONFIG_PMASZ
                    | sql::SQLITE_CONFIG_STMTJRNL_SPILL
                    | sql::SQLITE_CONFIG_SMALL_MALLOC
                    | sql::SQLITE_CONFIG_SORTERREF_SIZE => sql::sqlite3_config(option, args.i32()),
                    sql::SQLITE_CONFIG_LOOKASIDE => sql::sqlite3_config(option, args.i32(), args.i32()),
                    sql::SQLITE_CONFIG_PAGECACHE | sql::SQLITE_CONFIG_HEAP => {
                        let buffer = mem().host_or_null(args.u32()).cast::<libc::c_void>();
                        sql::sqlite3_config(option, buffer, args.i32(), args.i32())
                    }
                    sql::SQLITE_CONFIG_MMAP_SIZE => sql::sqlite3_config(option, args.i64(), args.i64()),
                    sql::SQLITE_CONFIG_MEMDB_MAXSIZE => sql::sqlite3_config(option, args.i64()),
                    sql::SQLITE_CONFIG_PCACHE_HDRSZ => {
                        let out = mem().host_or_null(args.u32()).cast::<libc::c_int>();
                        sql::sqlite3_config(option, out)
                    }
                    _ => {
                        crate::log!("32-bit sqlite3_config option {option}: not known, refused");
                        sql::SQLITE_ERROR
                    }
                }
            });
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    // sqlite3_open(filename, sqlite3 **): a handle even on failure (for sqlite3_errmsg).
    super::super::function(
        "sqlite3_open",
        handler!(|_uc, args| {
            let (filename, out) = (args.u32(), args.u32());
            let mut database_handle = std::ptr::null_mut();
            let result = unlocked(|| unsafe { sql::sqlite3_open(host_text(filename), &mut database_handle) });
            mem().write_u32(out, handle_to_guest(database_handle as usize));
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    super::super::function(
        "sqlite3_close",
        handler!(|_uc, args| {
            let database_handle = args.u32();
            let host = database(database_handle);
            let result = unlocked(|| unsafe { sql::sqlite3_close(host) });
            if result == sql::SQLITE_OK {
                forget_handle(database_handle);
            }
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    // sqlite3_exec(db, sql, callback, argument, char **error).
    super::super::function(
        "sqlite3_exec",
        handler!(|uc, args| {
            let (database_handle, text, function, argument, error_out) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let mut callback = RowCallback {
                uc: uc as *mut Uc,
                function,
                argument,
                error: None,
            };
            let mut error = std::ptr::null_mut();
            let host = database(database_handle);
            let context = &mut callback as *mut RowCallback as *mut libc::c_void;
            let result = unlocked(|| unsafe {
                sql::sqlite3_exec(
                    host,
                    host_text(text),
                    if function != 0 { Some(row) } else { None },
                    context,
                    &mut error,
                )
            });
            if error_out != 0 {
                mem().write_u32(error_out, guest_copy(error));
            }
            unsafe { sql::sqlite3_free(error.cast()) };
            if let Some(error) = callback.error {
                stop_with_fault(uc, format!("sqlite3_exec's callback: {error}"));
                return Ret::Void;
            }
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    // Only guest memory reaches the game, so sqlite3_free releases guest heap memory.
    super::super::function(
        "sqlite3_free",
        handler!(|_uc, args| {
            let block = args.u32();
            if block != 0 {
                super::super::free(block);
            }
            Ret::Void
        })
        .unwrap(),
    );
    // sqlite3_prepare_v2(db, sql, length, sqlite3_stmt **, const char **tail).
    super::super::function(
        "sqlite3_prepare_v2",
        handler!(|_uc, args| {
            let (database_handle, text, length, out, tail_out) =
                (args.u32(), args.u32(), args.i32(), args.u32(), args.u32());
            let (mut prepared, mut tail) = (std::ptr::null_mut(), std::ptr::null());
            let host = database(database_handle);
            let result = unlocked(|| unsafe {
                sql::sqlite3_prepare_v2(host, host_text(text), length, &mut prepared, &mut tail)
            });
            if out != 0 {
                mem().write_u32(out, handle_to_guest(prepared as usize));
            }
            if tail_out != 0 {
                mem().write_u32(tail_out, if tail.is_null() { 0 } else { mem().guest(tail.cast()) });
            }
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    super::super::function(
        "sqlite3_step",
        handler!(|_uc, args| {
            let statement_handle = args.u32();
            forget_texts(statement_handle);
            let host = statement(statement_handle);
            Ret::U32(unlocked(|| unsafe { sql::sqlite3_step(host) }) as u32)
        })
        .unwrap(),
    );
    super::super::function(
        "sqlite3_reset",
        handler!(|_uc, args| {
            let statement_handle = args.u32();
            forget_texts(statement_handle);
            let host = statement(statement_handle);
            Ret::U32(unlocked(|| unsafe { sql::sqlite3_reset(host) }) as u32)
        })
        .unwrap(),
    );
    super::super::function(
        "sqlite3_finalize",
        handler!(|_uc, args| {
            let statement_handle = args.u32();
            forget_texts(statement_handle);
            let host = statement(statement_handle);
            let result = unlocked(|| unsafe { sql::sqlite3_finalize(host) });
            forget_handle(statement_handle);
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    super::super::function(
        "sqlite3_bind_int",
        handler!(|_uc, args| {
            let (statement_handle, index, value) = (args.u32(), args.i32(), args.i32());
            let host = statement(statement_handle);
            Ret::U32(unlocked(|| unsafe { sql::sqlite3_bind_int(host, index, value) }) as u32)
        })
        .unwrap(),
    );
    super::super::function(
        "sqlite3_bind_double",
        handler!(|_uc, args| {
            let (statement_handle, index, value) = (args.u32(), args.i32(), args.f64());
            let host = statement(statement_handle);
            Ret::U32(unlocked(|| unsafe { sql::sqlite3_bind_double(host, index, value) }) as u32)
        })
        .unwrap(),
    );
    // sqlite3_bind_text(stmt, index, text, length, destructor): SQLITE_STATIC
    // and SQLITE_TRANSIENT as they are; a game destructor is called whenever
    // SQLite calls the one it is given (when done with the text, or when the
    // bind fails; never for a NULL text).
    super::super::function(
        "sqlite3_bind_text",
        handler!(|_uc, args| {
            let (statement_handle, index, text, length, destructor) =
                (args.u32(), args.i32(), args.u32(), args.i32(), args.u32());
            let host_destructor = match destructor {
                SQLITE_STATIC => sql::SQLITE_STATIC(),
                SQLITE_TRANSIENT => sql::SQLITE_TRANSIENT(),
                game => {
                    if text != 0 {
                        let host = host_text(text) as usize;
                        with_destructors(|table| table.entry(host).or_default().push_back(game));
                    }
                    Some(run_game_destructor as unsafe extern "C" fn(*mut libc::c_void))
                }
            };
            let host = statement(statement_handle);
            let result =
                unlocked(|| unsafe { sql::sqlite3_bind_text(host, index, host_text(text), length, host_destructor) });
            Ret::U32(result as u32)
        })
        .unwrap(),
    );
    super::super::function(
        "sqlite3_column_int",
        handler!(|_uc, args| {
            let (statement_handle, column) = (args.u32(), args.i32());
            let host = statement(statement_handle);
            Ret::U32(unlocked(|| unsafe { sql::sqlite3_column_int(host, column) }) as u32)
        })
        .unwrap(),
    );
    super::super::function(
        "sqlite3_column_double",
        handler!(|_uc, args| {
            let (statement_handle, column) = (args.u32(), args.i32());
            let host = statement(statement_handle);
            Ret::F64(unlocked(|| unsafe { sql::sqlite3_column_double(host, column) }))
        })
        .unwrap(),
    );
    super::super::function(
        "sqlite3_column_text",
        handler!(|_uc, args| {
            let (statement_handle, column) = (args.u32(), args.i32());
            if let Some(text) = with_texts(|texts| {
                texts
                    .get(&statement_handle)
                    .and_then(|columns| columns.get(&column))
                    .copied()
            }) {
                return Ret::U32(text);
            }
            let host = statement(statement_handle);
            let (text, length) = unlocked(|| unsafe {
                let text = sql::sqlite3_column_text(host, column);
                (text, sql::sqlite3_column_bytes(host, column).max(0) as usize)
            });
            if text.is_null() {
                return Ret::U32(0);
            }
            let copy = super::super::alloc(length as u32 + 1);
            mem().write_bytes(copy, unsafe { std::slice::from_raw_parts(text, length) });
            mem().write_u8(copy + length as u32, 0);
            with_texts(|texts| texts.entry(statement_handle).or_default().insert(column, copy));
            Ret::U32(copy)
        })
        .unwrap(),
    );
}

fn with_texts<R>(work: impl FnOnce(&mut HashMap<u32, HashMap<i32, u32>>) -> R) -> R {
    work(
        TEXTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new),
    )
}

/// Frees cached guest column strings when a statement advances, resets, or finalizes.
fn forget_texts(statement_handle: u32) {
    for (_, text) in with_texts(|texts| texts.remove(&statement_handle)).unwrap_or_default() {
        super::super::free(text);
    }
}

/// Runs a SQLite call with the guest lock released so callbacks can safely re-acquire it.
fn unlocked<R>(call: impl FnOnce() -> R) -> R {
    runtime::without_gil(|| {
        #[cfg(feature = "own_tests")]
        crate::apple::shared::test_gate::about_to_block();
        call()
    })
}

fn database(guest: u32) -> *mut sql::sqlite3 {
    handle_to_host(guest) as *mut sql::sqlite3
}

fn statement(guest: u32) -> *mut sql::sqlite3_stmt {
    handle_to_host(guest) as *mut sql::sqlite3_stmt
}

fn host_text(guest: u32) -> *const libc::c_char {
    mem().host_or_null(guest) as *const libc::c_char
}

/// Allocates a guest heap copy of host C string `text` (returns 0 for null).
fn guest_copy(text: *const libc::c_char) -> u32 {
    if text.is_null() {
        return 0;
    }
    super::super::cstring(&unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy())
}

/// Marshals one `sqlite3_exec` row into guest memory and invokes the guest callback.
unsafe extern "C" fn row(
    context: *mut libc::c_void,
    count: libc::c_int,
    values: *mut *mut libc::c_char,
    names: *mut *mut libc::c_char,
) -> libc::c_int {
    let callback = &mut *(context as *mut RowCallback);
    let _gil = runtime::hold_gil();
    let count = count.max(0) as u32;
    let lists = super::super::alloc(count.max(1) * 8);
    let mut copies = Vec::new();
    for (list, host) in [(lists, values), (lists + count * 4, names)] {
        for i in 0..count {
            let copy = guest_copy(*host.add(i as usize));
            mem().write_u32(list + i * 4, copy);
            copies.push(copy);
        }
    }
    let result = call_guest(
        &mut *callback.uc,
        callback.function,
        &[callback.argument, count, lists, lists + count * 4],
    );
    for copy in copies.into_iter().filter(|&copy| copy != 0) {
        super::super::free(copy);
    }
    super::super::free(lists);
    match result {
        Ok(answer) => answer as u32 as i32,
        Err(error) => {
            callback.error = Some(error);
            1
        }
    }
}

fn with_destructors<R>(work: impl FnOnce(&mut HashMap<usize, VecDeque<u32>>) -> R) -> R {
    work(
        DESTRUCTORS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new),
    )
}

/// Invokes a guest `sqlite3_bind_text` destructor once SQLite finishes with the text buffer.
unsafe extern "C" fn run_game_destructor(text: *mut libc::c_void) {
    let taken = with_destructors(|table| {
        let waiting = table.get_mut(&(text as usize))?;
        let destructor = waiting.pop_front();
        if waiting.is_empty() {
            table.remove(&(text as usize));
        }
        destructor
    });
    let Some(destructor) = taken else { return };
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    if let Err(error) = call_guest(uc, destructor, &[mem().guest(text as *const u8)]) {
        stop_with_fault(uc, format!("sqlite3_bind_text's destructor: {error}"));
    }
}
