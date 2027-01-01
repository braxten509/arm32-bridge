//! Darwin `libSystem` layer for 32-bit (armv7) iPhone programs: libc, libm, pthread, and dyld.
//!
//! Used by `super::register_all`, `super::locale`, `super::net`, and the 32-bit unit tests.
//! Reuses Android handlers from `arm32_bridge::android::system_calls` wherever Darwin and bionic
//! share an ABI, and registers Darwin-specific implementations for structures, flags, and APIs
//! that differ.
//!
//! Main parts, in order: job-focused submodules, public re-exports, reused/renamed Android
//! handler tables, `register`, and shared helpers (`bionic!`, errno/status translation, and
//! argument forwarding).

mod accounts;
mod atomics;
mod data;
mod directories;
mod files;
mod images;
mod numbers;
mod other_programs;
mod process;
mod scheduling;
mod semaphores;
mod sorting;
mod text;
mod threads;

use arm32_bridge::android::system_calls;
use arm32_bridge::engine::apple_error_numbers::darwin_errno;
use arm32_bridge::engine::runtime::{self, mem, shared, Args, GuestCpu, Handler, Ret, Uc};

use super::function;

pub use data::{
    rune_type, RUNE_ALPHA, RUNE_BLANK, RUNE_CONTROL, RUNE_DIGIT, RUNE_GRAPH, RUNE_LOCALE_SIZE, RUNE_LOWER,
    RUNE_LOWER_MAP, RUNE_PRINT, RUNE_PUNCT, RUNE_SPACE, RUNE_TYPES, RUNE_UPPER, RUNE_UPPER_MAP, RUNE_WIDTH1,
    RUNE_XDIGIT,
};
pub(crate) use files::{apple_status_flags, host_open_flags};
pub use files::{write_stat, STAT_SIZE};
pub use threads::mutex_word;

/// Android handlers whose call signature and behavior match Darwin's directly.
const REUSED: &[&str] = &[
    // memory and strings
    "malloc",
    "calloc",
    "realloc",
    "free",
    "posix_memalign",
    "aligned_alloc",
    "valloc",
    "munmap",
    "mprotect",
    "nan",
    "dlerror",
    "memcpy",
    "memmove",
    "memset",
    "__memcpy_chk",
    "__memmove_chk",
    "__memset_chk",
    "memcmp",
    "memchr",
    "bzero",
    "strlen",
    "strnlen",
    "strcmp",
    "strncmp",
    "strcasecmp",
    "strncasecmp",
    "strchr",
    "strrchr",
    "strstr",
    "strpbrk",
    "strspn",
    "strcspn",
    "strcpy",
    "__strcpy_chk",
    "strncpy",
    "strcat",
    "strncat",
    "strlcpy",
    "strdup",
    "strtok",
    "strtok_r",
    "strtol",
    "strtoul",
    "strtoll",
    "strtoull",
    "strtod",
    "strtof",
    "atoi",
    "atol",
    "atoll",
    "atof",
    "abs",
    "labs",
    "llabs",
    "tolower",
    "toupper",
    "isspace",
    "isupper",
    "isdigit",
    "isxdigit",
    "isalpha",
    "isalnum",
    "isascii",
    "qsort",
    "bsearch",
    "basename",
    // formatted text and stdio (FILE* is opaque to these programs)
    "sprintf",
    "snprintf",
    "vsprintf",
    "vsnprintf",
    "asprintf",
    "sscanf",
    "vsscanf",
    "swscanf",
    "printf",
    "vprintf",
    "wprintf",
    "fprintf",
    "vfprintf",
    "fscanf",
    "fopen",
    "fdopen",
    "fclose",
    "fread",
    "fwrite",
    "fputs",
    "fputc",
    "putc",
    "putchar",
    "puts",
    "feof",
    "ferror",
    "fileno",
    "clearerr",
    "fgets",
    "getc",
    "fgetc",
    "ungetc",
    "fseek",
    "ftell",
    "rewind",
    "fflush",
    "setvbuf",
    "setbuf",
    // files
    "read",
    "write",
    "writev",
    "chown",
    "umask",
    "utime",
    "unlink",
    "remove",
    "rename",
    "mkdir",
    "rmdir",
    "fchmod",
    "access",
    "chdir",
    "getcwd",
    "isatty",
    // time
    "time",
    "gettimeofday",
    "clock",
    "localtime",
    "localtime_r",
    "gmtime",
    "gmtime_r",
    "mktime",
    "timegm",
    "difftime",
    "strftime",
    "strptime",
    "tzset",
    "sched_yield",
    // process
    "getpid",
    "getppid",
    "getuid",
    "geteuid",
    "getgid",
    "getegid",
    "getenv",
    "setenv",
    "unsetenv",
    "putenv",
    "alarm",
    "pause",
    "_exit",
    "abort",
    "__stack_chk_fail",
    "setjmp",
    "_setjmp",
    "longjmp",
    "_longjmp",
    "sigsetjmp",
    "siglongjmp",
    "arc4random_buf",
    "gethostname",
    "getpagesize",
    "mkstemp",
    "syslog",
    "openlog",
    "closelog",
    // struct in_addr by value: one word on both
    "inet_ntoa",
    // math
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "sinh",
    "cosh",
    "tanh",
    "exp",
    "exp2",
    "log",
    "log10",
    "log2",
    "log1p",
    "expm1",
    "cbrt",
    "ceil",
    "floor",
    "sqrt",
    "rint",
    "atan2",
    "pow",
    "fmod",
    "hypot",
    "round",
    "trunc",
    "ldexp",
    "frexp",
    "modf",
    "sinf",
    "cosf",
    "tanf",
    "asinf",
    "acosf",
    "atanf",
    "exp2f",
    "expf",
    "logf",
    "log10f",
    "log2f",
    "sqrtf",
    "floorf",
    "ceilf",
    "atan2f",
    "powf",
    "fmodf",
    "roundf",
    "truncf",
    "fmaxf",
    "fminf",
    "fmax",
    "fmin",
    "ldexpf",
    "modff",
    "lrint",
    "lrintf",
    "rintf",
    // the 48-bit random number family (the same generator on both)
    "drand48",
    "erand48",
    "lrand48",
    "nrand48",
    "mrand48",
    "jrand48",
    "srand48",
    "seed48",
    "lcong48",
    "sinhf",
    "coshf",
    "tanhf",
    "cbrtf",
    // threads with the same objects
    "pthread_self",
    "pthread_equal",
    "pthread_join",
    "pthread_detach",
    "pthread_key_create",
    "pthread_key_delete",
    "pthread_getspecific",
    "pthread_setspecific",
    "pthread_atfork",
];

/// Pairs `(darwin_name, android_handler)` with identical calling conventions.
const RENAMED: &[(&str, &str)] = &[
    ("malloc_size", "malloc_usable_size"),
    ("__tolower", "tolower"),
    ("__toupper", "toupper"),
];

/// Returns a cached Android system-call handler by name.
macro_rules! bionic {
    ($name:literal) => {{
        static HANDLER: std::sync::OnceLock<arm32_bridge::engine::runtime::Handler> = std::sync::OnceLock::new();
        *HANDLER.get_or_init(|| arm32_bridge::android::system_calls::handler_for($name).expect($name))
    }};
}
pub(super) use bionic;

/// Registers every 32-bit Darwin `libSystem` function and data import.
pub fn register() {
    for &name in REUSED {
        function(
            name,
            system_calls::handler_for(name).unwrap_or_else(|| panic!("no Android handler for {name}")),
        );
    }
    for &(name, android) in RENAMED {
        function(
            name,
            system_calls::handler_for(android).unwrap_or_else(|| panic!("no Android handler for {android}")),
        );
    }
    files::register();
    directories::register();
    text::register();
    numbers::register();
    process::register();
    other_programs::register();
    accounts::register();
    images::register();
    threads::register();
    semaphores::register();
    scheduling::register();
    sorting::register();
    atomics::register();
    data::register();
}

/// Looks up a loaded guest library's export (such as the C++ runtime's `__cxa_atexit`).
pub(super) fn guest_export(name: &str) -> Option<u32> {
    shared().guest_exports.get(name).copied()
}

/// Converts a guest string address to a host C string pointer, preserving null.
pub(super) fn host_cstring(guest: u32) -> *mut libc::c_char {
    mem().host_or_null(guest) as *mut libc::c_char
}

/// Returns the host thread's last OS error number.
pub(super) fn host_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// Copies the host's errno into the guest thread's errno slot in Darwin numbering.
pub(super) fn set_errno_from_host(uc: &Uc) {
    mem().write_u32(uc.get_data().errno_slot, darwin_errno(host_errno()) as u32);
}

/// Returns `result` as a 32-bit word, recording Darwin errno when `result` is negative.
pub(super) fn checked(uc: &Uc, result: i64) -> Ret {
    if result < 0 {
        set_errno_from_host(uc);
    }
    Ret::U32(result as i32 as u32)
}

/// Returns `result` as a 64-bit word pair, recording Darwin errno when `result` is negative.
pub(super) fn checked64(uc: &Uc, result: i64) -> Ret {
    if result < 0 {
        set_errno_from_host(uc);
    }
    Ret::U64(result as u64)
}

/// Translates a pthread-style status code (`0` or errno) from Linux to Darwin numbering.
pub(super) fn error_code(result: Ret) -> Ret {
    match result {
        Ret::U32(code) if code != 0 => Ret::U32(darwin_errno(code as i32) as u32),
        other => other,
    }
}

/// Invokes a bionic handler with adjusted register arguments and the current guest stack pointer.
pub(super) fn forward(uc: &mut Uc, handler: Handler, registers: [u32; 4]) -> Ret {
    handler(uc, &mut Args::new(registers, uc.reg(runtime::SP)))
}
