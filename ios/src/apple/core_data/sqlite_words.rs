//! SQLite's calls that take a changing number of values, and its few public variables.
//!
//! Used by `super::sqlite`. Uses `crate::apple_system::libc::variadic!`, the bundled SQLite and
//! `crate::loader::symbols`.
//!
//! A game puts such values on the stack, eight bytes each. The bundled library expects the
//! list Linux uses, which can say "every value is on the stack": then both read the same bytes.
//!
//! Main parts, in order: the list as Linux wants it, `register`, the text makers, and the two
//! calls whose values depend on an option number.

use std::ffi::{c_char, c_int, c_void};

use libsqlite3_sys as sqlite;

use crate::loader::symbols::Registry;

/// Linux's `va_list` on 64-bit ARM.
#[repr(C)]
struct HostArguments {
    stack: *const u64,
    general_registers_end: usize,
    vector_registers_end: usize,
    /// Zero or more: no register values are left, read the stack.
    general_offset: c_int,
    vector_offset: c_int,
}

extern "C" {
    fn sqlite3_vmprintf(format: *const c_char, values: *const HostArguments) -> *mut c_char;
    fn sqlite3_vsnprintf(
        room: c_int,
        buffer: *mut c_char,
        format: *const c_char,
        values: *const HostArguments,
    ) -> *mut c_char;
    fn sqlite3_str_vappendf(text: *mut c_void, format: *const c_char, values: *const HostArguments);
    static mut sqlite3_temp_directory: *mut c_char;
    static mut sqlite3_data_directory: *mut c_char;
}

pub(super) fn register(registry: &mut Registry) {
    macro_rules! add {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    add! {
        "sqlite3_mprintf": ios_sqlite3_mprintf,
        "sqlite3_vmprintf": ios_sqlite3_mprintf_impl,
        "sqlite3_snprintf": ios_sqlite3_snprintf,
        "sqlite3_vsnprintf": ios_sqlite3_snprintf_impl,
        "sqlite3_str_appendf": ios_sqlite3_append,
        "sqlite3_str_vappendf": ios_sqlite3_append_impl,
        "sqlite3_log": ios_sqlite3_log,
        "sqlite3_db_config": ios_sqlite3_db_config,
        "sqlite3_vtab_config": ios_sqlite3_vtab_config,
        "sqlite3_test_control": ios_sqlite3_test_control,
        "sqlite3_normalized_sql": no_normalized_text,
        "sqlite3_snapshot_get": no_snapshot,
        "sqlite3_snapshot_open": no_snapshot,
        "sqlite3_snapshot_recover": no_snapshot,
    }
    registry.data("sqlite3_version", sqlite::SQLITE_VERSION.as_ptr() as usize);
    registry.data(
        "sqlite3_temp_directory",
        std::ptr::addr_of_mut!(sqlite3_temp_directory) as usize,
    );
    registry.data(
        "sqlite3_data_directory",
        std::ptr::addr_of_mut!(sqlite3_data_directory) as usize,
    );
}

fn on_the_stack(values: *const u64) -> HostArguments {
    HostArguments {
        stack: values,
        general_registers_end: 0,
        vector_registers_end: 0,
        general_offset: 0,
        vector_offset: 0,
    }
}

crate::apple_system::libc::variadic!(ios_sqlite3_mprintf, 1, ios_sqlite3_mprintf_impl);
crate::apple_system::libc::variadic!(ios_sqlite3_snprintf, 3, ios_sqlite3_snprintf_impl);
crate::apple_system::libc::variadic!(ios_sqlite3_append, 2, ios_sqlite3_append_impl);
crate::apple_system::libc::variadic!(ios_sqlite3_log, 2, ios_sqlite3_log_impl);
crate::apple_system::libc::variadic!(ios_sqlite3_db_config, 2, ios_sqlite3_db_config_impl);
crate::apple_system::libc::variadic!(ios_sqlite3_vtab_config, 2, ios_sqlite3_vtab_config_impl);
crate::apple_system::libc::variadic!(ios_sqlite3_test_control, 1, ios_sqlite3_test_control_impl);

#[no_mangle]
unsafe extern "C" fn ios_sqlite3_mprintf_impl(format: *const c_char, values: *const u64) -> *mut c_char {
    sqlite3_vmprintf(format, &on_the_stack(values))
}

#[no_mangle]
unsafe extern "C" fn ios_sqlite3_snprintf_impl(
    room: c_int,
    buffer: *mut c_char,
    format: *const c_char,
    values: *const u64,
) -> *mut c_char {
    sqlite3_vsnprintf(room, buffer, format, &on_the_stack(values))
}

#[no_mangle]
unsafe extern "C" fn ios_sqlite3_append_impl(text: *mut c_void, format: *const c_char, values: *const u64) {
    sqlite3_str_vappendf(text, format, &on_the_stack(values));
}

#[no_mangle]
unsafe extern "C" fn ios_sqlite3_log_impl(code: c_int, format: *const c_char, values: *const u64) {
    let text = sqlite3_vmprintf(format, &on_the_stack(values));
    if !text.is_null() {
        sqlite::sqlite3_log(code, c"%s".as_ptr(), text);
        sqlite::sqlite3_free(text.cast());
    }
}

#[no_mangle]
unsafe extern "C" fn ios_sqlite3_db_config_impl(
    database: *mut sqlite::sqlite3,
    option: c_int,
    values: *const u64,
) -> c_int {
    let pointer = |i: usize| *values.add(i) as usize;
    let integer = |i: usize| *values.add(i) as c_int;
    match option {
        sqlite::SQLITE_DBCONFIG_MAINDBNAME => sqlite::sqlite3_db_config(database, option, pointer(0)),
        sqlite::SQLITE_DBCONFIG_LOOKASIDE => {
            sqlite::sqlite3_db_config(database, option, pointer(0), integer(1), integer(2))
        }
        _ => sqlite::sqlite3_db_config(database, option, integer(0), pointer(1)),
    }
}

/// Only `SQLITE_VTAB_CONSTRAINT_SUPPORT` has a value; the others leave it unread.
#[no_mangle]
unsafe extern "C" fn ios_sqlite3_vtab_config_impl(
    database: *mut sqlite::sqlite3,
    option: c_int,
    values: *const u64,
) -> c_int {
    if option == sqlite::SQLITE_VTAB_CONSTRAINT_SUPPORT {
        return sqlite::sqlite3_vtab_config(database, option, *values as c_int);
    }
    sqlite::sqlite3_vtab_config(database, option)
}

#[no_mangle]
unsafe extern "C" fn ios_sqlite3_test_control_impl(option: c_int, values: *const u64) -> c_int {
    let pointer = |i: usize| *values.add(i) as usize;
    let integer = |i: usize| *values.add(i) as c_int;
    match option {
        sqlite::SQLITE_TESTCTRL_PRNG_SAVE
        | sqlite::SQLITE_TESTCTRL_PRNG_RESTORE
        | sqlite::SQLITE_TESTCTRL_BYTEORDER
        | sqlite::SQLITE_TESTCTRL_ISINIT => sqlite::sqlite3_test_control(option),
        sqlite::SQLITE_TESTCTRL_PENDING_BYTE
        | sqlite::SQLITE_TESTCTRL_ASSERT
        | sqlite::SQLITE_TESTCTRL_ALWAYS
        | sqlite::SQLITE_TESTCTRL_ONCE_RESET_THRESHOLD
        | sqlite::SQLITE_TESTCTRL_NEVER_CORRUPT
        | sqlite::SQLITE_TESTCTRL_EXTRA_SCHEMA_CHECKS => sqlite::sqlite3_test_control(option, integer(0)),
        sqlite::SQLITE_TESTCTRL_FAULT_INSTALL
        | sqlite::SQLITE_TESTCTRL_JSON_SELFCHECK
        | sqlite::SQLITE_TESTCTRL_INTERNAL_FUNCTIONS
        | sqlite::SQLITE_TESTCTRL_PARSER_COVERAGE
        | sqlite::SQLITE_TESTCTRL_RESULT_INTREAL => sqlite::sqlite3_test_control(option, pointer(0)),
        sqlite::SQLITE_TESTCTRL_BITVEC_TEST
        | sqlite::SQLITE_TESTCTRL_PRNG_SEED
        | sqlite::SQLITE_TESTCTRL_TRACEFLAGS
        | sqlite::SQLITE_TESTCTRL_TUNE => sqlite::sqlite3_test_control(option, integer(0), pointer(1)),
        sqlite::SQLITE_TESTCTRL_FK_NO_ACTION
        | sqlite::SQLITE_TESTCTRL_OPTIMIZATIONS
        | sqlite::SQLITE_TESTCTRL_SORTER_MMAP => sqlite::sqlite3_test_control(option, pointer(0), integer(1)),
        sqlite::SQLITE_TESTCTRL_BENIGN_MALLOC_HOOKS
        | sqlite::SQLITE_TESTCTRL_GETOPT
        | sqlite::SQLITE_TESTCTRL_VDBE_COVERAGE
        | sqlite::SQLITE_TESTCTRL_SEEK_COUNT
        | sqlite::SQLITE_TESTCTRL_ATOF => sqlite::sqlite3_test_control(option, pointer(0), pointer(1)),
        sqlite::SQLITE_TESTCTRL_LOCALTIME_FAULT => {
            let mode = integer(0);
            if mode == 2 {
                sqlite::sqlite3_test_control(option, mode, pointer(1))
            } else {
                sqlite::sqlite3_test_control(option, mode)
            }
        }
        sqlite::SQLITE_TESTCTRL_IMPOSTER => {
            sqlite::sqlite3_test_control(option, pointer(0), pointer(1), integer(2), integer(3))
        }
        sqlite::SQLITE_TESTCTRL_LOGEST => {
            sqlite::sqlite3_test_control(option, f64::from_bits(*values), pointer(1), pointer(2), pointer(3))
        }
        _ => sqlite::sqlite3_test_control(option),
    }
}

/// The library here is built without it, which the call answers with nothing.
extern "C" fn no_normalized_text(_statement: usize) -> usize {
    0
}

/// Pictures of a database at one moment are an extra this build lacks.
extern "C" fn no_snapshot() -> c_int {
    sqlite::SQLITE_ERROR
}
