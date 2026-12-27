//! A database file: opening it, running commands and reading rows.
//!
//! Used by `super::{state, tables, database}`. Uses the bundled `libsqlite3_sys` and `super::state::Cell`.
//!
//! Main parts, in order: `Trouble` (what went wrong), `Database` with `open`, `run`, `rows`, and `Statement`.

use std::ffi::{CStr, CString};
use std::ptr;

use libsqlite3_sys as sqlite;

use super::state::Cell;

/// How long to wait for somebody else who is using the file, in thousandths of a second.
const PATIENCE: i32 = 5000;

/// What the database said when it couldn't do something.
#[derive(Debug, Clone)]
pub(super) struct Trouble {
    pub(super) code: i32,
    pub(super) text: String,
}

pub(super) struct Database {
    handle: *mut sqlite::sqlite3,
}

// SAFETY: SQLite is built for use from several threads, and each `Database` is behind a lock.
unsafe impl Send for Database {}

impl Drop for Database {
    fn drop(&mut self) {
        // SAFETY: the handle came from `sqlite3_open_v2` and is closed once.
        unsafe { sqlite::sqlite3_close(self.handle) };
    }
}

impl Database {
    /// Opens the file, making it when it isn't there (unless it is only to be read).
    pub(super) fn open(path: &str, read_only: bool) -> Result<Database, Trouble> {
        if !read_only {
            let flags = sqlite::SQLITE_OPEN_READWRITE | sqlite::SQLITE_OPEN_CREATE;
            return Self::open_as(path.to_string(), flags);
        }
        // Its latest changes may still lie in a file beside it, which is only read this way.
        let plain = Self::open_as(path.to_string(), sqlite::SQLITE_OPEN_READONLY);
        if let Ok(database) = plain {
            if database.rows("SELECT name FROM sqlite_master LIMIT 1").is_ok() {
                return Ok(database);
            }
        }
        // A file in a folder nobody can write to has to be opened as one that never changes.
        let escaped = path.replace('%', "%25").replace('?', "%3f").replace('#', "%23");
        Self::open_as(
            format!("file:{escaped}?immutable=1"),
            sqlite::SQLITE_OPEN_READONLY | sqlite::SQLITE_OPEN_URI,
        )
    }

    fn open_as(name: String, flags: i32) -> Result<Database, Trouble> {
        let mut handle = ptr::null_mut();
        let name = CString::new(name).unwrap_or_default();
        // SAFETY: the name ends in a zero byte and the handle is written to our own variable.
        let code = unsafe { sqlite::sqlite3_open_v2(name.as_ptr(), &mut handle, flags, ptr::null()) };
        let database = Database { handle };
        if code != sqlite::SQLITE_OK {
            return Err(database.trouble(code));
        }
        // SAFETY: the handle is open.
        unsafe { sqlite::sqlite3_busy_timeout(handle, PATIENCE) };
        Ok(database)
    }

    fn trouble(&self, code: i32) -> Trouble {
        let text = if self.handle.is_null() {
            String::new()
        } else {
            // SAFETY: the text belongs to the handle, which is still open; it is copied at once.
            unsafe { CStr::from_ptr(sqlite::sqlite3_errmsg(self.handle)) }
                .to_string_lossy()
                .into_owned()
        };
        Trouble { code, text }
    }

    pub(super) fn prepare(&self, command: &str) -> Result<Statement<'_>, Trouble> {
        let mut statement = ptr::null_mut();
        let text = CString::new(command).unwrap_or_default();
        // SAFETY: the text ends in a zero byte and lives until the call is over.
        let code =
            unsafe { sqlite::sqlite3_prepare_v2(self.handle, text.as_ptr(), -1, &mut statement, ptr::null_mut()) };
        if code != sqlite::SQLITE_OK {
            let mut trouble = self.trouble(code);
            trouble.text = format!("{} ({command})", trouble.text);
            return Err(trouble);
        }
        Ok(Statement {
            database: self,
            statement,
        })
    }

    /// Runs one command.
    pub(super) fn run(&self, command: &str, values: &[Cell]) -> Result<(), Trouble> {
        self.prepare(command)?.run(values)
    }

    /// Everything a question answers.
    pub(super) fn rows(&self, question: &str) -> Result<Vec<Vec<Cell>>, Trouble> {
        let statement = self.prepare(question)?;
        let mut rows = Vec::new();
        while statement.step()? {
            rows.push(statement.row());
        }
        Ok(rows)
    }

    /// The columns of a table; none if there is no such table.
    pub(super) fn columns(&self, table: &str) -> Result<Vec<String>, Trouble> {
        let quoted = quote_identifier(table);
        let rows = self.rows(&format!("PRAGMA table_info({quoted})"))?;
        Ok(rows
            .into_iter()
            .filter_map(|row| match row.into_iter().nth(1) {
                Some(Cell::Text(name)) => Some(name.to_string()),
                _ => None,
            })
            .collect())
    }

    /// Whether this SQLite connection is currently running in WAL journal mode.
    pub(super) fn is_wal_mode(&self) -> bool {
        let Ok(rows) = self.rows("PRAGMA journal_mode") else {
            return false;
        };
        matches!(
            rows.first().and_then(|row| row.first()),
            Some(Cell::Text(mode)) if mode.eq_ignore_ascii_case("wal")
        )
    }

    /// Creates a consistent, self-contained SQLite backup at `target_path` via `sqlite3_backup`.
    pub(super) fn backup_to(&self, target_path: &str) -> Result<(), Trouble> {
        let flags = sqlite::SQLITE_OPEN_READWRITE | sqlite::SQLITE_OPEN_CREATE;
        let destination = Self::open_as(target_path.to_string(), flags)?;
        let main_name = CString::new("main").expect("valid C string");
        // SAFETY: both database handles are open and `main_name` is NUL-terminated.
        let backup = unsafe {
            sqlite::sqlite3_backup_init(destination.handle, main_name.as_ptr(), self.handle, main_name.as_ptr())
        };
        if backup.is_null() {
            return Err(destination.trouble(unsafe { sqlite::sqlite3_errcode(destination.handle) }));
        }
        let mut step_code = sqlite::SQLITE_OK;
        for _ in 0..1000 {
            // SAFETY: `backup` is valid until `sqlite3_backup_finish`.
            step_code = unsafe { sqlite::sqlite3_backup_step(backup, -1) };
            if step_code == sqlite::SQLITE_BUSY || step_code == sqlite::SQLITE_LOCKED {
                // SAFETY: `sqlite3_sleep` waits briefly while another connection releases its lock.
                unsafe { sqlite::sqlite3_sleep(5) };
                continue;
            }
            break;
        }
        // SAFETY: `backup` is finished exactly once regardless of `step_code`.
        let finish_code = unsafe { sqlite::sqlite3_backup_finish(backup) };
        if step_code != sqlite::SQLITE_DONE {
            return Err(destination.trouble(if finish_code != sqlite::SQLITE_OK {
                finish_code
            } else {
                step_code
            }));
        }
        if finish_code != sqlite::SQLITE_OK {
            return Err(destination.trouble(finish_code));
        }
        // Keep the backup in rollback-journal header format so stale WAL sidecars can never attach to it.
        destination.run("PRAGMA journal_mode = DELETE", &[])?;
        Ok(())
    }
}

/// Quotes an SQLite identifier safely by doubling embedded double quotes.
pub(super) fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// A command that is ready to run, as often as needed.
pub(super) struct Statement<'a> {
    database: &'a Database,
    statement: *mut sqlite::sqlite3_stmt,
}

impl Drop for Statement<'_> {
    fn drop(&mut self) {
        // SAFETY: the statement came from `sqlite3_prepare_v2` and is ended once.
        unsafe { sqlite::sqlite3_finalize(self.statement) };
    }
}

impl Statement<'_> {
    pub(super) fn run(&self, values: &[Cell]) -> Result<(), Trouble> {
        for (place, value) in values.iter().enumerate() {
            self.bind(place as i32 + 1, value)?;
        }
        while self.step()? {}
        // SAFETY: the statement is alive.
        unsafe { sqlite::sqlite3_reset(self.statement) };
        Ok(())
    }

    fn bind(&self, place: i32, value: &Cell) -> Result<(), Trouble> {
        let statement = self.statement;
        // SAFETY: the statement is alive, and `SQLITE_TRANSIENT` makes SQLite copy text and bytes at once.
        let code = unsafe {
            match value {
                Cell::Whole(number) => sqlite::sqlite3_bind_int64(statement, place, *number),
                Cell::Real(number) => sqlite::sqlite3_bind_double(statement, place, *number),
                Cell::Text(text) => sqlite::sqlite3_bind_text(
                    statement,
                    place,
                    text.as_ptr().cast(),
                    text.len() as i32,
                    sqlite::SQLITE_TRANSIENT(),
                ),
                Cell::Bytes(bytes) if bytes.is_empty() => sqlite::sqlite3_bind_zeroblob(statement, place, 0),
                Cell::Bytes(bytes) => sqlite::sqlite3_bind_blob(
                    statement,
                    place,
                    bytes.as_ptr().cast(),
                    bytes.len() as i32,
                    sqlite::SQLITE_TRANSIENT(),
                ),
                _ => sqlite::sqlite3_bind_null(statement, place),
            }
        };
        match code {
            sqlite::SQLITE_OK => Ok(()),
            code => Err(self.database.trouble(code)),
        }
    }

    /// Goes on to the next row; false when there is none.
    fn step(&self) -> Result<bool, Trouble> {
        // SAFETY: the statement is alive.
        match unsafe { sqlite::sqlite3_step(self.statement) } {
            sqlite::SQLITE_ROW => Ok(true),
            sqlite::SQLITE_DONE => Ok(false),
            code => Err(self.database.trouble(code)),
        }
    }

    fn row(&self) -> Vec<Cell> {
        // SAFETY: called right after a step that gave a row; text and bytes are copied before the next one.
        unsafe {
            (0..sqlite::sqlite3_column_count(self.statement))
                .map(|column| match sqlite::sqlite3_column_type(self.statement, column) {
                    sqlite::SQLITE_INTEGER => Cell::Whole(sqlite::sqlite3_column_int64(self.statement, column)),
                    sqlite::SQLITE_FLOAT => Cell::Real(sqlite::sqlite3_column_double(self.statement, column)),
                    sqlite::SQLITE_TEXT => {
                        let bytes = self.bytes(sqlite::sqlite3_column_text(self.statement, column), column);
                        Cell::Text(String::from_utf8_lossy(bytes).into())
                    }
                    sqlite::SQLITE_BLOB => Cell::Bytes(
                        self.bytes(sqlite::sqlite3_column_blob(self.statement, column).cast(), column)
                            .into(),
                    ),
                    _ => Cell::Nothing,
                })
                .collect()
        }
    }

    unsafe fn bytes(&self, start: *const u8, column: i32) -> &[u8] {
        let length = sqlite::sqlite3_column_bytes(self.statement, column) as usize;
        if start.is_null() || length == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(start, length)
        }
    }
}
