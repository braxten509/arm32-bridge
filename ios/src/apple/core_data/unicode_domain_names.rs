//! ICU UTS #46 internationalized domain name C API (`uidna_*`), backed by the `idna` crate.
//!
//! Used by `super::unicode::register` so guest calls to `uidna_openUTS46`, `uidna_close`,
//! `uidna_nameToASCII`, `uidna_nameToUnicode`, `uidna_labelToASCII`, `uidna_labelToUnicode`,
//! and their UTF-8 counterparts work identically on Linux and Android.
//!
//! Uses `idna::uts46`, `super::unicode_domain_checks` for ICU error-bit classification, and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: ICU error/option constants, `UidnaHandle` and `UidnaInfo`, `register`,
//! C entry points, and argument validation and output-buffer helpers.

use std::ffi::c_char;

use idna::uts46::{AsciiDenyList, Uts46};

use super::unicode_domain_checks::{
    apply_transitional_mapping, check_bidi_domain, check_contextj_domain, check_contexto_domain,
    check_label_and_name_errors, diagnose_label_errors, encode_domain_unchecked, is_deviation_character,
    is_label_separator, run_uts46, UIDNA_ERROR_BIDI, UIDNA_ERROR_CONTEXTJ, UIDNA_ERROR_DISALLOWED,
    UIDNA_ERROR_LABEL_HAS_DOT,
};
use crate::loader::symbols::Registry;

const ICU_STRING_NOT_TERMINATED_WARNING: i32 = -124;
const ICU_ILLEGAL_ARGUMENT_ERROR: i32 = 1;
const ICU_BUFFER_OVERFLOW_ERROR: i32 = 15;

const UIDNA_USE_STD3_RULES: u32 = 0x02;
const UIDNA_CHECK_BIDI: u32 = 0x04;
const UIDNA_CHECK_CONTEXTJ: u32 = 0x08;
const UIDNA_NONTRANSITIONAL_TO_ASCII: u32 = 0x10;
const UIDNA_NONTRANSITIONAL_TO_UNICODE: u32 = 0x20;
const UIDNA_CHECK_CONTEXTO: u32 = 0x40;

const MINIMUM_INFO_SIZE: i16 = 16;

/// Opaque handle returned by `uidna_openUTS46` and freed by `uidna_close`.
struct UidnaHandle {
    options: u32,
}

/// ICU's `UIDNAInfo` struct layout from `unicode/uidna.h`.
#[repr(C)]
struct UidnaInfo {
    size: i16,
    is_transitional_different: i8,
    reserved_byte: i8,
    errors: u32,
    reserved_first: i32,
    reserved_second: i32,
}

/// Registers all UTS #46 `uidna_*` C entry points (UTF-16 and UTF-8).
pub(super) fn register(registry: &mut Registry) {
    registry.function("uidna_openUTS46", open_uts46 as usize);
    registry.function("uidna_close", close as usize);
    registry.function("uidna_labelToASCII", label_to_ascii as usize);
    registry.function("uidna_labelToUnicode", label_to_unicode as usize);
    registry.function("uidna_nameToASCII", name_to_ascii as usize);
    registry.function("uidna_nameToUnicode", name_to_unicode as usize);
    registry.function("uidna_labelToASCII_UTF8", label_to_ascii_utf8 as usize);
    registry.function("uidna_labelToUnicodeUTF8", label_to_unicode_utf8 as usize);
    registry.function("uidna_nameToASCII_UTF8", name_to_ascii_utf8 as usize);
    registry.function("uidna_nameToUnicodeUTF8", name_to_unicode_utf8 as usize);
}

unsafe extern "C" fn open_uts46(options: u32, error_code: *mut i32) -> *mut UidnaHandle {
    if error_code.is_null() || *error_code > 0 {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(UidnaHandle { options }))
}

unsafe extern "C" fn close(handle: *mut UidnaHandle) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

unsafe extern "C" fn label_to_ascii(
    handle: *const UidnaHandle,
    label: *const u16,
    length: i32,
    destination: *mut u16,
    capacity: i32,
    info: *mut UidnaInfo,
    error_code: *mut i32,
) -> i32 {
    process_utf16(
        handle,
        label,
        length,
        destination,
        capacity,
        info,
        error_code,
        true,
        true,
    )
}

unsafe extern "C" fn label_to_unicode(
    handle: *const UidnaHandle,
    label: *const u16,
    length: i32,
    destination: *mut u16,
    capacity: i32,
    info: *mut UidnaInfo,
    error_code: *mut i32,
) -> i32 {
    process_utf16(
        handle,
        label,
        length,
        destination,
        capacity,
        info,
        error_code,
        false,
        true,
    )
}

unsafe extern "C" fn name_to_ascii(
    handle: *const UidnaHandle,
    name: *const u16,
    length: i32,
    destination: *mut u16,
    capacity: i32,
    info: *mut UidnaInfo,
    error_code: *mut i32,
) -> i32 {
    process_utf16(
        handle,
        name,
        length,
        destination,
        capacity,
        info,
        error_code,
        true,
        false,
    )
}

unsafe extern "C" fn name_to_unicode(
    handle: *const UidnaHandle,
    name: *const u16,
    length: i32,
    destination: *mut u16,
    capacity: i32,
    info: *mut UidnaInfo,
    error_code: *mut i32,
) -> i32 {
    process_utf16(
        handle,
        name,
        length,
        destination,
        capacity,
        info,
        error_code,
        false,
        false,
    )
}

unsafe extern "C" fn label_to_ascii_utf8(
    handle: *const UidnaHandle,
    label: *const c_char,
    length: i32,
    destination: *mut c_char,
    capacity: i32,
    info: *mut UidnaInfo,
    error_code: *mut i32,
) -> i32 {
    process_utf8(
        handle,
        label,
        length,
        destination,
        capacity,
        info,
        error_code,
        true,
        true,
    )
}

unsafe extern "C" fn label_to_unicode_utf8(
    handle: *const UidnaHandle,
    label: *const c_char,
    length: i32,
    destination: *mut c_char,
    capacity: i32,
    info: *mut UidnaInfo,
    error_code: *mut i32,
) -> i32 {
    process_utf8(
        handle,
        label,
        length,
        destination,
        capacity,
        info,
        error_code,
        false,
        true,
    )
}

unsafe extern "C" fn name_to_ascii_utf8(
    handle: *const UidnaHandle,
    name: *const c_char,
    length: i32,
    destination: *mut c_char,
    capacity: i32,
    info: *mut UidnaInfo,
    error_code: *mut i32,
) -> i32 {
    process_utf8(
        handle,
        name,
        length,
        destination,
        capacity,
        info,
        error_code,
        true,
        false,
    )
}

unsafe extern "C" fn name_to_unicode_utf8(
    handle: *const UidnaHandle,
    name: *const c_char,
    length: i32,
    destination: *mut c_char,
    capacity: i32,
    info: *mut UidnaInfo,
    error_code: *mut i32,
) -> i32 {
    process_utf8(
        handle,
        name,
        length,
        destination,
        capacity,
        info,
        error_code,
        false,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
unsafe fn process_utf16(
    handle: *const UidnaHandle,
    source: *const u16,
    length: i32,
    destination: *mut u16,
    capacity: i32,
    info: *mut UidnaInfo,
    error_code: *mut i32,
    to_ascii: bool,
    single_label: bool,
) -> i32 {
    if !validate_arguments(
        handle,
        source.is_null(),
        length,
        destination.is_null(),
        capacity,
        info,
        error_code,
    ) {
        return 0;
    }
    let units = read_utf16_slice(source, length);
    let input = String::from_utf16_lossy(units);
    let (output, errors, transitional_different) = convert_domain(&input, (*handle).options, to_ascii, single_label);
    write_info(info, errors, transitional_different);
    let out_units: Vec<u16> = output.encode_utf16().collect();
    write_utf16_output(&out_units, destination, capacity, error_code)
}

#[allow(clippy::too_many_arguments)]
unsafe fn process_utf8(
    handle: *const UidnaHandle,
    source: *const c_char,
    length: i32,
    destination: *mut c_char,
    capacity: i32,
    info: *mut UidnaInfo,
    error_code: *mut i32,
    to_ascii: bool,
    single_label: bool,
) -> i32 {
    if !validate_arguments(
        handle,
        source.is_null(),
        length,
        destination.is_null(),
        capacity,
        info,
        error_code,
    ) {
        return 0;
    }
    let bytes = read_utf8_slice(source, length);
    let input = String::from_utf8_lossy(bytes);
    let (output, errors, transitional_different) = convert_domain(&input, (*handle).options, to_ascii, single_label);
    write_info(info, errors, transitional_different);
    write_utf8_output(output.as_bytes(), destination, capacity, error_code)
}

unsafe fn validate_arguments(
    handle: *const UidnaHandle,
    source_is_null: bool,
    length: i32,
    destination_is_null: bool,
    capacity: i32,
    info: *mut UidnaInfo,
    error_code: *mut i32,
) -> bool {
    if error_code.is_null() || *error_code > 0 {
        return false;
    }
    let bad_source = source_is_null && length != 0;
    let bad_destination = destination_is_null && capacity > 0;
    if handle.is_null()
        || info.is_null()
        || (*info).size < MINIMUM_INFO_SIZE
        || bad_source
        || length < -1
        || capacity < 0
        || bad_destination
    {
        *error_code = ICU_ILLEGAL_ARGUMENT_ERROR;
        return false;
    }
    true
}

unsafe fn write_info(info: *mut UidnaInfo, errors: u32, transitional_different: bool) {
    // Keep the caller's `size` field intact and never write past the 16-byte `UidnaInfo` header.
    (*info).is_transitional_different = i8::from(transitional_different);
    (*info).reserved_byte = 0;
    (*info).errors = errors;
    (*info).reserved_first = 0;
    (*info).reserved_second = 0;
}

unsafe fn read_utf16_slice<'a>(source: *const u16, length: i32) -> &'a [u16] {
    if length == 0 || source.is_null() {
        return &[];
    }
    let count = if length < 0 {
        let mut index = 0usize;
        while *source.add(index) != 0 {
            index += 1;
        }
        index
    } else {
        length as usize
    };
    std::slice::from_raw_parts(source, count)
}

unsafe fn read_utf8_slice<'a>(source: *const c_char, length: i32) -> &'a [u8] {
    if length == 0 || source.is_null() {
        return &[];
    }
    let count = if length < 0 {
        libc::strlen(source)
    } else {
        length as usize
    };
    std::slice::from_raw_parts(source.cast::<u8>(), count)
}

unsafe fn write_utf16_output(units: &[u16], destination: *mut u16, capacity: i32, error_code: *mut i32) -> i32 {
    let required = units.len() as i32;
    let room = capacity as usize;
    let copy_count = units.len().min(room);
    if copy_count > 0 && !destination.is_null() {
        std::ptr::copy_nonoverlapping(units.as_ptr(), destination, copy_count);
    }
    if units.len() > room {
        *error_code = ICU_BUFFER_OVERFLOW_ERROR;
    } else if units.len() == room {
        *error_code = ICU_STRING_NOT_TERMINATED_WARNING;
    } else if !destination.is_null() {
        *destination.add(units.len()) = 0;
    }
    required
}

unsafe fn write_utf8_output(bytes: &[u8], destination: *mut c_char, capacity: i32, error_code: *mut i32) -> i32 {
    let required = bytes.len() as i32;
    let room = capacity as usize;
    let copy_count = bytes.len().min(room);
    if copy_count > 0 && !destination.is_null() {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), destination.cast::<u8>(), copy_count);
    }
    if bytes.len() > room {
        *error_code = ICU_BUFFER_OVERFLOW_ERROR;
    } else if bytes.len() == room {
        *error_code = ICU_STRING_NOT_TERMINATED_WARNING;
    } else if !destination.is_null() {
        *destination.add(bytes.len()) = 0;
    }
    required
}

fn convert_domain(input: &str, options: u32, to_ascii: bool, single_label: bool) -> (String, u32, bool) {
    let mut errors = 0u32;
    if single_label && input.chars().any(is_label_separator) {
        errors |= UIDNA_ERROR_LABEL_HAS_DOT;
    }
    let transitional = if to_ascii {
        options & UIDNA_NONTRANSITIONAL_TO_ASCII == 0
    } else {
        options & UIDNA_NONTRANSITIONAL_TO_UNICODE == 0
    };
    let deny_list = if options & UIDNA_USE_STD3_RULES != 0 {
        AsciiDenyList::STD3
    } else {
        AsciiDenyList::EMPTY
    };

    let processor = Uts46::new();
    let unicode_nontransitional = run_uts46(&processor, input, deny_list, false).0;
    let transitional_different =
        input.chars().any(is_deviation_character) || unicode_nontransitional.chars().any(is_deviation_character);

    let prepared = if transitional {
        apply_transitional_mapping(input)
    } else {
        input.to_string()
    };

    let (unicode_view, _) = run_uts46(&processor, &prepared, deny_list, false);
    let (mut result, validity_failed) = run_uts46(&processor, &prepared, deny_list, to_ascii);

    let bidi_error = check_bidi_domain(&unicode_view);
    let contextj_error = check_contextj_domain(&processor, &unicode_view, deny_list);
    let contexto_errors = check_contexto_domain(&unicode_view);

    if options & UIDNA_CHECK_BIDI != 0 && bidi_error {
        errors |= UIDNA_ERROR_BIDI;
    }
    if options & UIDNA_CHECK_CONTEXTJ != 0 && contextj_error {
        errors |= UIDNA_ERROR_CONTEXTJ;
    }
    if options & UIDNA_CHECK_CONTEXTO != 0 {
        errors |= contexto_errors;
    }

    if validity_failed {
        let structural = diagnose_label_errors(&processor, &prepared, &unicode_view, deny_list);
        errors |= structural;
        let known_only_disabled = structural == 0
            && !unicode_view.contains('\u{FFFD}')
            && ((bidi_error && options & UIDNA_CHECK_BIDI == 0)
                || (contextj_error && options & UIDNA_CHECK_CONTEXTJ == 0));
        if known_only_disabled {
            result = encode_domain_unchecked(&unicode_view, to_ascii);
        } else if structural == 0 && !bidi_error && !contextj_error {
            errors |= UIDNA_ERROR_DISALLOWED;
        }
    }

    errors |= check_label_and_name_errors(&result, to_ascii, single_label);
    (result, errors, transitional_different)
}
