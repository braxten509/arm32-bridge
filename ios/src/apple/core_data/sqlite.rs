//! SQLite C library bindings exported to iPhone applications.
//!
//! Used by `crate::apple::register` during framework startup so guest calls to `sqlite3_*` resolve to
//! the bundled `libsqlite3_sys` library. Uses `crate::apple_system::libc::variadic!` and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: the `register_same!` export macro, `register`, and the Apple-ABI
//! variadic trampoline for `sqlite3_config`.

use libsqlite3_sys as sqlite;

use crate::loader::symbols::Registry;

/// Registers bundled SQLite C symbols directly by address.
macro_rules! register_same {
    ($registry:ident, $($name:ident),* $(,)?) => {
        extern "C" {
            $( fn $name(); )*
        }
        $( $registry.function(stringify!($name), $name as usize); )*
    };
}

/// Registers SQLite C functions and the variadic `sqlite3_config` bridge in `registry`.
pub fn register(registry: &mut Registry) {
    registry.function("sqlite3_config", ios_sqlite3_config as usize);
    register_same!(
        registry,
        sqlite3_initialize,
        sqlite3_shutdown,
        sqlite3_threadsafe,
        sqlite3_libversion,
        sqlite3_libversion_number,
        sqlite3_open,
        sqlite3_open_v2,
        sqlite3_open16,
        sqlite3_close,
        sqlite3_close_v2,
        sqlite3_exec,
        sqlite3_prepare,
        sqlite3_prepare_v2,
        sqlite3_prepare_v3,
        sqlite3_prepare16_v2,
        sqlite3_step,
        sqlite3_reset,
        sqlite3_finalize,
        sqlite3_clear_bindings,
        sqlite3_bind_blob,
        sqlite3_bind_double,
        sqlite3_bind_int,
        sqlite3_bind_int64,
        sqlite3_bind_null,
        sqlite3_bind_text,
        sqlite3_bind_text16,
        sqlite3_bind_zeroblob,
        sqlite3_bind_parameter_count,
        sqlite3_bind_parameter_index,
        sqlite3_bind_parameter_name,
        sqlite3_column_count,
        sqlite3_column_name,
        sqlite3_column_type,
        sqlite3_column_blob,
        sqlite3_column_bytes,
        sqlite3_column_bytes16,
        sqlite3_column_double,
        sqlite3_column_int,
        sqlite3_column_int64,
        sqlite3_column_text,
        sqlite3_column_text16,
        sqlite3_column_decltype,
        sqlite3_data_count,
        sqlite3_last_insert_rowid,
        sqlite3_changes,
        sqlite3_total_changes,
        sqlite3_errmsg,
        sqlite3_errmsg16,
        sqlite3_errcode,
        sqlite3_extended_errcode,
        sqlite3_errstr,
        sqlite3_busy_timeout,
        sqlite3_busy_handler,
        sqlite3_next_stmt,
        sqlite3_wal_checkpoint_v2,
        sqlite3_free,
        sqlite3_malloc,
        sqlite3_realloc,
        sqlite3_get_table,
        sqlite3_free_table,
        sqlite3_get_autocommit,
        sqlite3_db_handle,
        sqlite3_sql,
        sqlite3_interrupt,
        sqlite3_complete,
        sqlite3_table_column_metadata,
        sqlite3_create_function,
        sqlite3_create_function_v2,
        sqlite3_value_int,
        sqlite3_value_int64,
        sqlite3_value_double,
        sqlite3_value_text,
        sqlite3_value_blob,
        sqlite3_value_bytes,
        sqlite3_value_type,
        sqlite3_result_int,
        sqlite3_result_int64,
        sqlite3_result_double,
        sqlite3_result_text,
        sqlite3_result_null,
        sqlite3_result_blob,
        sqlite3_result_error,
        sqlite3_user_data,
        sqlite3_enable_shared_cache,
        sqlite3_release_memory,
        sqlite3_memory_used,
        sqlite3_sleep
    );
}

crate::apple_system::libc::variadic!(ios_sqlite3_config, 1, ios_sqlite3_config_impl);

/// Reads the variadic arguments for `sqlite3_config` (8 bytes each on Apple's stack) and forwards them.
#[no_mangle]
unsafe extern "C" fn ios_sqlite3_config_impl(option: i32, arguments: *const u64) -> i32 {
    let pointer = |i: usize| *arguments.add(i) as usize;
    let integer = |i: usize| *arguments.add(i) as u32 as i32;
    let wide = |i: usize| *arguments.add(i) as i64;
    match option {
        sqlite::SQLITE_CONFIG_SINGLETHREAD
        | sqlite::SQLITE_CONFIG_MULTITHREAD
        | sqlite::SQLITE_CONFIG_SERIALIZED
        | sqlite::SQLITE_CONFIG_PCACHE => sqlite::sqlite3_config(option),
        sqlite::SQLITE_CONFIG_MALLOC
        | sqlite::SQLITE_CONFIG_GETMALLOC
        | sqlite::SQLITE_CONFIG_MUTEX
        | sqlite::SQLITE_CONFIG_GETMUTEX
        | sqlite::SQLITE_CONFIG_PCACHE2
        | sqlite::SQLITE_CONFIG_GETPCACHE2
        | sqlite::SQLITE_CONFIG_PCACHE_HDRSZ => sqlite::sqlite3_config(option, pointer(0)),
        sqlite::SQLITE_CONFIG_MEMSTATUS
        | sqlite::SQLITE_CONFIG_URI
        | sqlite::SQLITE_CONFIG_COVERING_INDEX_SCAN
        | sqlite::SQLITE_CONFIG_WIN32_HEAPSIZE
        | sqlite::SQLITE_CONFIG_PMASZ
        | sqlite::SQLITE_CONFIG_STMTJRNL_SPILL
        | sqlite::SQLITE_CONFIG_SMALL_MALLOC
        | sqlite::SQLITE_CONFIG_SORTERREF_SIZE => sqlite::sqlite3_config(option, integer(0)),
        sqlite::SQLITE_CONFIG_LOOKASIDE => sqlite::sqlite3_config(option, integer(0), integer(1)),
        sqlite::SQLITE_CONFIG_PAGECACHE | sqlite::SQLITE_CONFIG_HEAP => {
            sqlite::sqlite3_config(option, pointer(0), integer(1), integer(2))
        }
        sqlite::SQLITE_CONFIG_LOG | sqlite::SQLITE_CONFIG_SQLLOG => {
            sqlite::sqlite3_config(option, pointer(0), pointer(1))
        }
        sqlite::SQLITE_CONFIG_MMAP_SIZE => sqlite::sqlite3_config(option, wide(0), wide(1)),
        sqlite::SQLITE_CONFIG_MEMDB_MAXSIZE => sqlite::sqlite3_config(option, wide(0)),
        _ => {
            crate::log!("sqlite3_config option {option}: not known, refused");
            sqlite::SQLITE_ERROR
        }
    }
}
