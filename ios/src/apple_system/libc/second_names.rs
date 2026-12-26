//! Functions that are another one under a second name.
//!
//! Apple's compiler adds a type number to memory calls (`malloc_type_*`), older games ask for `stat64`,
//! and many calls exist once more for a locale; what is added comes last, so the plain one can answer.
//!
//! Used by `super::register_other_names`, when every other C function is there. Uses
//! `crate::loader::symbols`.
//!
//! Main parts, in order: the table (new name, the one that answers) and `register`.

use crate::loader::symbols::Registry;

const SAME: &[(&str, &str)] = &[
    ("malloc_type_malloc", "malloc"),
    ("malloc_type_calloc", "calloc"),
    ("malloc_type_realloc", "realloc"),
    ("malloc_type_free", "free"),
    ("malloc_type_valloc", "valloc"),
    ("malloc_type_aligned_alloc", "aligned_alloc"),
    ("malloc_type_posix_memalign", "posix_memalign"),
    ("malloc_type_zone_malloc", "malloc_zone_malloc"),
    ("malloc_type_zone_calloc", "malloc_zone_calloc"),
    ("malloc_type_zone_realloc", "malloc_zone_realloc"),
    ("malloc_type_zone_free", "malloc_zone_free"),
    ("malloc_type_zone_valloc", "malloc_zone_valloc"),
    ("malloc_type_zone_memalign", "malloc_zone_memalign"),
    ("malloc_default_purgeable_zone", "malloc_default_zone"),
    ("stat64", "stat"),
    ("lstat64", "lstat"),
    ("fstat64", "fstat"),
    ("statfs64", "statfs"),
    ("fstatfs64", "fstatfs"),
    ("feof_unlocked", "feof"),
    ("ferror_unlocked", "ferror"),
    ("clearerr_unlocked", "clearerr"),
    ("fileno_unlocked", "fileno"),
    ("strtoimax_l", "strtoll"),
    ("strtoq_l", "strtoll"),
    ("strtoumax_l", "strtoull"),
    ("strtouq_l", "strtoull"),
    ("wcstoimax_l", "wcstoll"),
    ("wcstoumax_l", "wcstoull"),
    ("strcasestr_l", "strcasestr"),
    ("isprint_l", "isprint"),
    ("isxdigit_l", "isxdigit"),
    ("digittoint_l", "digittoint"),
    ("mblen_l", "mblen"),
    ("__tolower_l", "tolower"),
    ("__toupper_l", "toupper"),
    ("__maskrune_l", "__maskrune"),
    ("__wcwidth", "wcwidth"),
    ("__wcwidth_l", "wcwidth"),
    ("regcomp_l", "regcomp"),
    ("isnan", "__isnand"),
    ("isinf", "__isinfd"),
    ("__isnanl", "__isnand"),
    ("__isinfl", "__isinfd"),
    ("__isfinitel", "__isfinited"),
    ("__isnormall", "__isnormald"),
    ("__signbitl", "__signbitd"),
    ("__fpclassifyl", "__fpclassifyd"),
    ("__inline_isnand", "__isnand"),
    ("__inline_isnanf", "__isnanf"),
    ("__inline_isinfd", "__isinfd"),
    ("__inline_isinff", "__isinff"),
    ("__inline_isfinited", "__isfinited"),
    ("__inline_isfinitef", "__isfinitef"),
    ("__log2", "log2"),
    ("dispatch_assert_queue", "dispatch_assert_queue$V2"),
    ("dispatch_assert_queue_not", "dispatch_assert_queue_not$V2"),
    (
        "dispatch_queue_create_with_target",
        "dispatch_queue_create_with_target$V2",
    ),
    ("os_unfair_lock_lock_with_flags", "os_unfair_lock_lock"),
    ("_os_nospin_lock_lock", "os_unfair_lock_lock"),
    ("_os_nospin_lock_trylock", "os_unfair_lock_trylock"),
    ("_os_nospin_lock_unlock", "os_unfair_lock_unlock"),
    (
        "os_unfair_recursive_lock_lock",
        "os_unfair_recursive_lock_lock_with_options",
    ),
    (
        "os_unfair_recursive_lock_lock_with_flags",
        "os_unfair_recursive_lock_lock_with_options",
    ),
];

pub(super) fn register(registry: &mut Registry) {
    for (name, same) in SAME {
        if registry.get(name).is_none() {
            if let Some((function, _)) = registry.get(same) {
                registry.function(name, function);
            }
        }
    }
}
