//! More of `libicucore`: every ICU call that both Apple's library and the host's public one have.
//!
//! Used by `super::unicode`, whose notes say why the host's own functions serve. Uses `super::unicode`
//! (the host's library and an iPhone's default locale) and `crate::loader::symbols`.
//!
//! Main parts, in order: the calls registered as they are, the calls with a one-byte answer (which a
//! game expects to fill the whole register), `register`, and the two that ask for the default locale.

use std::ffi::{c_char, c_void};
use std::sync::OnceLock;

use super::unicode::{HostIcu, DEFAULT_LOCALE};
use crate::loader::symbols::Registry;

type OpenOrder = unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void;

static OPEN_ORDER: OnceLock<OpenOrder> = OnceLock::new();

/// Turns a list of names into their texts.
macro_rules! names {
    ($($name:ident),* $(,)?) => { &[$( stringify!($name) ),*] };
}

const SAME: &[&str] = names!(
    u_charDigitValue,
    u_charDirection,
    u_charFromName,
    u_charMirror,
    u_countChar32,
    u_digit,
    u_enumCharNames,
    u_enumCharTypes,
    u_errorName,
    u_foldCase,
    u_forDigit,
    u_getBidiPairedBracket,
    u_getCombiningClass,
    u_getIntPropertyMaxValue,
    u_getIntPropertyMinValue,
    u_getPropertyEnum,
    u_getPropertyName,
    u_getPropertyValueEnum,
    u_getPropertyValueName,
    u_getUnicodeVersion,
    u_getVersion,
    u_memcasecmp,
    u_memchr,
    u_memchr32,
    u_memcmp,
    u_memcmpCodePointOrder,
    u_memcpy,
    u_memmove,
    u_memrchr,
    u_memrchr32,
    u_memset,
    u_strCaseCompare,
    u_strCompare,
    u_strFindFirst,
    u_strFindLast,
    u_strFoldCase,
    u_strFromUTF32,
    u_strFromUTF32WithSub,
    u_strFromUTF8,
    u_strFromUTF8Lenient,
    u_strFromUTF8WithSub,
    u_strToUTF32,
    u_strToUTF32WithSub,
    u_strToUTF8,
    u_strToUTF8WithSub,
    u_strcasecmp,
    u_strcat,
    u_strchr,
    u_strchr32,
    u_strcmp,
    u_strcmpCodePointOrder,
    u_strcpy,
    u_strcspn,
    u_strlen,
    u_strncasecmp,
    u_strncat,
    u_strncmp,
    u_strncmpCodePointOrder,
    u_strncpy,
    u_strpbrk,
    u_strrchr,
    u_strrchr32,
    u_strrstr,
    u_strspn,
    u_strstr,
    u_strtok_r,
    u_tolower,
    u_totitle,
    u_toupper,
    u_versionToString,
    ubidi_close,
    ubidi_countParagraphs,
    ubidi_countRuns,
    ubidi_getBaseDirection,
    ubidi_getClassCallback,
    ubidi_getCustomizedClass,
    ubidi_getDirection,
    ubidi_getLength,
    ubidi_getLevelAt,
    ubidi_getLevels,
    ubidi_getLogicalIndex,
    ubidi_getLogicalMap,
    ubidi_getLogicalRun,
    ubidi_getParaLevel,
    ubidi_getParagraph,
    ubidi_getParagraphByIndex,
    ubidi_getProcessedLength,
    ubidi_getReorderingMode,
    ubidi_getReorderingOptions,
    ubidi_getResultLength,
    ubidi_getText,
    ubidi_getVisualIndex,
    ubidi_getVisualMap,
    ubidi_getVisualRun,
    ubidi_invertMap,
    ubidi_open,
    ubidi_openSized,
    ubidi_orderParagraphsLTR,
    ubidi_reorderLogical,
    ubidi_reorderVisual,
    ubidi_setClassCallback,
    ubidi_setContext,
    ubidi_setInverse,
    ubidi_setLine,
    ubidi_setPara,
    ubidi_setReorderingMode,
    ubidi_setReorderingOptions,
    ubidi_writeReordered,
    ubidi_writeReverse,
    ubrk_clone,
    ubrk_countAvailable,
    ubrk_current,
    ubrk_first,
    ubrk_getAvailable,
    ubrk_getRuleStatus,
    ubrk_getRuleStatusVec,
    ubrk_last,
    ubrk_next,
    ubrk_previous,
    ucol_clone,
    ucol_close,
    ucol_countAvailable,
    ucol_getAttribute,
    ucol_getAvailable,
    ucol_getDisplayName,
    ucol_getEquivalentReorderCodes,
    ucol_getFunctionalEquivalent,
    ucol_getKeywordValues,
    ucol_getKeywordValuesForLocale,
    ucol_getKeywords,
    ucol_getMaxVariable,
    ucol_getReorderCodes,
    ucol_getSortKey,
    ucol_getStrength,
    ucol_mergeSortkeys,
    ucol_openRules,
    ucol_setAttribute,
    ucol_setMaxVariable,
    ucol_setReorderCodes,
    ucol_setStrength,
    ucol_strcoll,
    ucol_strcollUTF8,
    uenum_close,
    uenum_count,
    uenum_next,
    uenum_openCharStringsEnumeration,
    uenum_openUCharStringsEnumeration,
    uenum_reset,
    uenum_unext,
    uldn_close,
    uldn_getContext,
    uldn_getDialectHandling,
    uldn_getLocale,
    uldn_keyDisplayName,
    uldn_keyValueDisplayName,
    uldn_languageDisplayName,
    uldn_localeDisplayName,
    uldn_open,
    uldn_openForContext,
    uldn_regionDisplayName,
    uldn_scriptCodeDisplayName,
    uldn_scriptDisplayName,
    uldn_variantDisplayName,
    uloc_acceptLanguage,
    uloc_addLikelySubtags,
    uloc_canonicalize,
    uloc_countAvailable,
    uloc_forLanguageTag,
    uloc_getAvailable,
    uloc_getBaseName,
    uloc_getCharacterOrientation,
    uloc_getCountry,
    uloc_getDisplayCountry,
    uloc_getDisplayKeyword,
    uloc_getDisplayKeywordValue,
    uloc_getDisplayLanguage,
    uloc_getDisplayName,
    uloc_getDisplayScript,
    uloc_getDisplayVariant,
    uloc_getISO3Country,
    uloc_getISO3Language,
    uloc_getISOCountries,
    uloc_getISOLanguages,
    uloc_getKeywordValue,
    uloc_getLanguage,
    uloc_getLineOrientation,
    uloc_getName,
    uloc_getScript,
    uloc_getVariant,
    uloc_minimizeSubtags,
    uloc_openKeywords,
    uloc_setKeywordValue,
    uloc_toLanguageTag,
    uloc_toLegacyKey,
    uloc_toLegacyType,
    uloc_toUnicodeLocaleKey,
    uloc_toUnicodeLocaleType,
    ulocdata_getCLDRVersion,
    unorm2_append,
    unorm2_close,
    unorm2_composePair,
    unorm2_getCombiningClass,
    unorm2_getDecomposition,
    unorm2_getNFDInstance,
    unorm2_getNFKCCasefoldInstance,
    unorm2_getNFKCInstance,
    unorm2_getNFKDInstance,
    unorm2_getRawDecomposition,
    unorm2_normalizeSecondAndAppend,
    unorm2_quickCheck,
    uscript_getCode,
    uscript_getName,
    uscript_getSampleString,
    uscript_getScript,
    uscript_getScriptExtensions,
    uscript_getShortName,
    uscript_getUsage,
    utext_char32At,
    utext_clone,
    utext_current32,
    utext_extract,
    utext_getNativeIndex,
    utext_nativeLength,
    utext_next32,
    utext_next32From,
    utext_previous32,
    utext_previous32From,
    utext_setNativeIndex,
    utrans_clone,
    utrans_close,
    utrans_openIDs,
    utrans_openInverse,
    utrans_openU,
    utrans_setFilter,
    utrans_toRules,
    utrans_trans,
    utrans_transIncremental,
    utrans_transIncrementalUChars,
    utrans_transUChars,
);

/// Makes, for each name, a function in front of the host's that widens its answer.
macro_rules! widened {
    ($($name:ident),* $(,)?) => {
        $(
            #[allow(non_snake_case)]
            mod $name {
                pub static HOST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

                pub unsafe extern "C" fn call(first: usize, second: usize, third: usize, fourth: usize) -> i32 {
                    let host = HOST.load(std::sync::atomic::Ordering::Relaxed);
                    let host: unsafe extern "C" fn(usize, usize, usize, usize) -> i8 = std::mem::transmute(host);
                    i32::from(host(first, second, third, fourth))
                }
            }
        )*
        fn register_widened(registry: &mut Registry, host: &HostIcu) {
            $(
                if let Some(address) = host.address(stringify!($name)) {
                    $name::HOST.store(address, std::sync::atomic::Ordering::Relaxed);
                    registry.function(stringify!($name), $name::call as usize);
                }
            )*
        }
    };
}

widened!(
    ubidi_isInverse,
    ubidi_isOrderParagraphsLTR,
    ubrk_isBoundary,
    uloc_isRightToLeft,
    unorm2_isNormalized,
    unorm2_isInert,
    unorm2_hasBoundaryAfter,
    uscript_breaksBetweenLetters,
    uscript_hasScript,
    uscript_isCased,
    uscript_isRightToLeft,
    u_charType,
    u_isIDIgnorable,
    u_isIDPart,
    u_isIDStart,
    u_isISOControl,
    u_isJavaIDPart,
    u_isJavaIDStart,
    u_isJavaSpaceChar,
    u_isMirrored,
    u_isUAlphabetic,
    u_isULowercase,
    u_isUUppercase,
    u_isUWhiteSpace,
    u_isWhitespace,
    u_isalnum,
    u_isalpha,
    u_isbase,
    u_isblank,
    u_iscntrl,
    u_isdefined,
    u_isdigit,
    u_isgraph,
    u_islower,
    u_isprint,
    u_ispunct,
    u_isspace,
    u_istitle,
    u_isupper,
    u_isxdigit,
    u_strHasMoreChar32Than,
    utext_equals,
    utext_moveIndex32,
);

pub(super) fn register(registry: &mut Registry, host: &HostIcu) {
    for name in SAME {
        if let Some(address) = host.address(name) {
            registry.function(name, address);
        }
    }
    register_widened(registry, host);
    if let Some(address) = host.address("ucol_open") {
        // Its type, as ICU's headers give it.
        OPEN_ORDER.get_or_init(|| unsafe { std::mem::transmute::<usize, OpenOrder>(address) });
        registry.function("ucol_open", open_order as usize);
    }
    registry.function("uloc_getDefault", default_locale as usize);
}

/// `ucol_open`: with no locale, the iPhone's default one rather than the host's.
unsafe extern "C" fn open_order(locale: *const c_char, status: *mut i32) -> *mut c_void {
    let locale = if locale.is_null() {
        DEFAULT_LOCALE.as_ptr()
    } else {
        locale
    };
    match OPEN_ORDER.get() {
        Some(open) => open(locale, status),
        None => std::ptr::null_mut(),
    }
}

extern "C" fn default_locale() -> *const c_char {
    DEFAULT_LOCALE.as_ptr()
}
