//! Apple's error numbers and the Linux ones they stand for.
//!
//! Used by `crate::iphone_32bit` (system calls of 32-bit games) and by `gamebridge-ios`
//! (`apple_system`), also in builds without the 32-bit translator. Uses nothing else.
//!
//! Main parts, in order: `darwin_errno` and `linux_errno_from_darwin`.

/// Darwin's errno number for a Linux one.
///
/// Numbers 1-34 match except 11 (Linux EAGAIN, Darwin EDEADLK); the rest differ (`sys/errno.h`).
pub fn darwin_errno(linux: i32) -> i32 {
    match linux {
        11 => 35,   // EAGAIN / EWOULDBLOCK
        35 => 11,   // EDEADLK
        36 => 63,   // ENAMETOOLONG
        37 => 77,   // ENOLCK
        38 => 78,   // ENOSYS
        39 => 66,   // ENOTEMPTY
        40 => 62,   // ELOOP
        42 => 91,   // ENOMSG
        43 => 90,   // EIDRM
        61 => 96,   // ENODATA
        62 => 101,  // ETIME
        71 => 100,  // EPROTO
        74 => 94,   // EBADMSG
        75 => 84,   // EOVERFLOW
        84 => 92,   // EILSEQ
        88 => 38,   // ENOTSOCK
        89 => 39,   // EDESTADDRREQ
        90 => 40,   // EMSGSIZE
        91 => 41,   // EPROTOTYPE
        92 => 42,   // ENOPROTOOPT
        93 => 43,   // EPROTONOSUPPORT
        94 => 44,   // ESOCKTNOSUPPORT
        95 => 45,   // ENOTSUP / EOPNOTSUPP
        96 => 46,   // EPFNOSUPPORT
        97 => 47,   // EAFNOSUPPORT
        98 => 48,   // EADDRINUSE
        99 => 49,   // EADDRNOTAVAIL
        100 => 50,  // ENETDOWN
        101 => 51,  // ENETUNREACH
        102 => 52,  // ENETRESET
        103 => 53,  // ECONNABORTED
        104 => 54,  // ECONNRESET
        105 => 55,  // ENOBUFS
        106 => 56,  // EISCONN
        107 => 57,  // ENOTCONN
        108 => 58,  // ESHUTDOWN
        109 => 59,  // ETOOMANYREFS
        110 => 60,  // ETIMEDOUT
        111 => 61,  // ECONNREFUSED
        112 => 64,  // EHOSTDOWN
        113 => 65,  // EHOSTUNREACH
        114 => 37,  // EALREADY
        115 => 36,  // EINPROGRESS
        116 => 70,  // ESTALE
        122 => 69,  // EDQUOT
        125 => 89,  // ECANCELED
        130 => 105, // EOWNERDEAD
        131 => 104, // ENOTRECOVERABLE
        other => other,
    }
}

/// The Linux errno number matching a Darwin errno number, if one exists.
pub fn linux_errno_from_darwin(darwin: i32) -> Option<i32> {
    (0..256).find(|&linux| darwin_errno(linux) == darwin)
}
