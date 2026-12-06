//! CoreFoundation `CFURL` RFC 3986 component decomposition, byte ranges, and percent decoding.
//!
//! Used by `super::register` at startup and by `super::urls` (`percent_decode`) to extract
//! schemes, authorities, user/password/host/port, paths, parameters, queries, and fragments.
//!
//! Uses `super::urls::{absolute_string_of, relative_string_of}`, `super::CFRange`,
//! `crate::apple::core_data::string`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: `CFURLComponentType` constants, `register`, RFC 3986 parser helpers,
//! and the 16 component-inspection `CFURL*` C entry points.

use super::urls::{absolute_string_of, relative_string_of};
use super::CFRange;
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const COMPONENT_SCHEME: isize = 1;
const COMPONENT_NET_LOCATION: isize = 2;
const COMPONENT_PATH: isize = 3;
const COMPONENT_RESOURCE_SPECIFIER: isize = 4;
const COMPONENT_USER: isize = 5;
const COMPONENT_PASSWORD: isize = 6;
const COMPONENT_USER_INFO: isize = 7;
const COMPONENT_HOST: isize = 8;
const COMPONENT_PORT: isize = 9;
const COMPONENT_PARAMETER_STRING: isize = 10;
const COMPONENT_QUERY: isize = 11;
const COMPONENT_FRAGMENT: isize = 12;

const NO_PORT: i32 = -1;
const NOT_FOUND: isize = -1;

/// Registers the 16 component-extraction and byte-range `CFURL*` C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CFURLCanBeDecomposed", cf_url_can_be_decomposed as usize);
    registry.function("CFURLCopyFragment", cf_url_copy_fragment as usize);
    registry.function("CFURLCopyHostName", cf_url_copy_host_name as usize);
    registry.function("CFURLCopyLastPathComponent", cf_url_copy_last_path_component as usize);
    registry.function("CFURLCopyNetLocation", cf_url_copy_net_location as usize);
    registry.function("CFURLCopyParameterString", cf_url_copy_parameter_string as usize);
    registry.function("CFURLCopyPassword", cf_url_copy_password as usize);
    registry.function("CFURLCopyPath", cf_url_copy_path as usize);
    registry.function("CFURLCopyQueryString", cf_url_copy_query_string as usize);
    registry.function("CFURLCopyResourceSpecifier", cf_url_copy_resource_specifier as usize);
    registry.function("CFURLCopyScheme", cf_url_copy_scheme as usize);
    registry.function("CFURLCopyStrictPath", cf_url_copy_strict_path as usize);
    registry.function("CFURLCopyUserName", cf_url_copy_user_name as usize);
    registry.function(
        "CFURLCreateStringByReplacingPercentEscapes",
        cf_url_create_string_by_replacing_percent_escapes as usize,
    );
    registry.function(
        "CFURLGetByteRangeForComponent",
        cf_url_get_byte_range_for_component as usize,
    );
    registry.function("CFURLGetPortNumber", cf_url_get_port_number as usize);
}

pub(super) fn percent_decode(input: &str, leave_escaped: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(text) = std::str::from_utf8(&bytes[index + 1..index + 3]) {
                if let Ok(value) = u8::from_str_radix(text, 16) {
                    let keep = leave_escaped.as_bytes().contains(&value);
                    if keep {
                        output.extend_from_slice(&bytes[index..index + 3]);
                    } else {
                        output.push(value);
                    }
                    index += 3;
                    continue;
                }
            }
        }
        output.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn split_authority(authority: &str) -> (Option<&str>, Option<&str>, &str, Option<&str>) {
    let (user_info, host_port) = match authority.rsplit_once('@') {
        Some((user_info, host_port)) => (Some(user_info), host_port),
        None => (None, authority),
    };
    let (user, password) = match user_info {
        Some(info) => match info.split_once(':') {
            Some((user, password)) => (Some(user), Some(password)),
            None => (Some(info), None),
        },
        None => (None, None),
    };
    let (host, port) = if host_port.starts_with('[') {
        match host_port.find("]:") {
            Some(end) => (&host_port[..=end], Some(&host_port[end + 2..])),
            None => (host_port, None),
        }
    } else {
        match host_port.rsplit_once(':') {
            Some((host, port)) if !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()) => {
                (host, Some(port))
            }
            _ => (host_port, None),
        }
    };
    (user, password, host, port)
}

fn component_span(text: &str, component: isize) -> Option<((usize, usize), (usize, usize))> {
    let bytes = text.as_bytes();
    let (without_fragment, fragment_span) = match text.find('#') {
        Some(pos) => (&text[..pos], Some(((pos + 1, text.len()), (pos, text.len())))),
        None => (text, None),
    };
    let (without_query, query_span) = match without_fragment.find('?') {
        Some(pos) => (
            &without_fragment[..pos],
            Some(((pos + 1, without_fragment.len()), (pos, without_fragment.len()))),
        ),
        None => (without_fragment, None),
    };
    let (scheme_span, after_scheme_offset) = match without_query.find(':') {
        Some(colon) if colon > 0 && !without_query[..colon].contains('/') => {
            (Some(((0, colon), (0, colon + 1))), colon + 1)
        }
        _ => (None, 0),
    };
    let rest = &without_query[after_scheme_offset..];
    let (authority_span, path_offset) = if let Some(after_slashes) = rest.strip_prefix("//") {
        let auth_start = after_scheme_offset + 2;
        let auth_end = after_slashes
            .find('/')
            .map_or(without_query.len(), |slash| auth_start + slash);
        (
            Some(((auth_start, auth_end), (after_scheme_offset, auth_end))),
            auth_end,
        )
    } else {
        (None, after_scheme_offset)
    };
    let (path_only_end, parameter_span) = match without_query[path_offset..].find(';') {
        Some(semi) => {
            let semicolon_position = path_offset + semi;
            (
                semicolon_position,
                Some((
                    (semicolon_position + 1, without_query.len()),
                    (semicolon_position, without_query.len()),
                )),
            )
        }
        None => (without_query.len(), None),
    };
    let _ = bytes;
    match component {
        COMPONENT_SCHEME => scheme_span,
        COMPONENT_NET_LOCATION => authority_span,
        COMPONENT_PATH => {
            (path_offset < path_only_end).then_some(((path_offset, path_only_end), (path_offset, path_only_end)))
        }
        COMPONENT_RESOURCE_SPECIFIER => {
            if after_scheme_offset < text.len() && authority_span.is_none() {
                Some(((after_scheme_offset, text.len()), (after_scheme_offset, text.len())))
            } else {
                None
            }
        }
        COMPONENT_PARAMETER_STRING => parameter_span,
        COMPONENT_QUERY => query_span,
        COMPONENT_FRAGMENT => fragment_span,
        COMPONENT_USER | COMPONENT_PASSWORD | COMPONENT_USER_INFO | COMPONENT_HOST | COMPONENT_PORT => {
            let ((auth_start, auth_end), _) = authority_span?;
            let authority = &text[auth_start..auth_end];
            let (user, password, host, port) = split_authority(authority);
            match component {
                COMPONENT_USER_INFO => authority
                    .rfind('@')
                    .map(|at| ((auth_start, auth_start + at), (auth_start, auth_start + at + 1))),
                COMPONENT_USER => user.map(|slice| {
                    let start = auth_start;
                    let end = start + slice.len();
                    let sep_end = if password.is_some() || authority.contains('@') {
                        end + 1
                    } else {
                        end
                    };
                    ((start, end), (start, sep_end))
                }),
                COMPONENT_PASSWORD => password.map(|slice| {
                    let offset = slice.as_ptr() as usize - authority.as_ptr() as usize;
                    let start = auth_start + offset;
                    let end = start + slice.len();
                    ((start, end), (start - 1, end))
                }),
                COMPONENT_HOST => (!host.is_empty()).then(|| {
                    let offset = host.as_ptr() as usize - authority.as_ptr() as usize;
                    let start = auth_start + offset;
                    let end = start + host.len();
                    ((start, end), (start, end))
                }),
                COMPONENT_PORT => port.map(|slice| {
                    let offset = slice.as_ptr() as usize - authority.as_ptr() as usize;
                    let start = auth_start + offset;
                    let end = start + slice.len();
                    ((start, end), (start - 1, end))
                }),
                _ => None,
            }
        }
        _ => None,
    }
}

fn copy_decoded_component(url: Id, component: isize, leave_escaped: Id) -> Id {
    if url == 0 {
        return 0;
    }
    let text = absolute_string_of(url);
    let Some(((start, end), _)) = component_span(&text, component) else {
        return 0;
    };
    let slice = &text[start..end];
    if leave_escaped == 0 {
        string::make(slice)
    } else {
        string::make(&percent_decode(slice, &string::get(leave_escaped)))
    }
}

extern "C" fn cf_url_can_be_decomposed(url: Id) -> bool {
    if url == 0 {
        return false;
    }
    let text = absolute_string_of(url);
    !text.is_empty() && (text.contains("://") || text.starts_with('/'))
}

extern "C" fn cf_url_copy_fragment(url: Id, leave_escaped: Id) -> Id {
    copy_decoded_component(url, COMPONENT_FRAGMENT, leave_escaped)
}

extern "C" fn cf_url_copy_host_name(url: Id) -> Id {
    copy_decoded_component(url, COMPONENT_HOST, 0)
}

extern "C" fn cf_url_copy_last_path_component(url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    let last = runtime::send(url, "lastPathComponent", &[]);
    if last == 0 {
        0
    } else {
        string::make(&string::get(last))
    }
}

extern "C" fn cf_url_copy_net_location(url: Id) -> Id {
    copy_decoded_component(url, COMPONENT_NET_LOCATION, 0)
}

extern "C" fn cf_url_copy_parameter_string(url: Id, leave_escaped: Id) -> Id {
    copy_decoded_component(url, COMPONENT_PARAMETER_STRING, leave_escaped)
}

extern "C" fn cf_url_copy_password(url: Id) -> Id {
    copy_decoded_component(url, COMPONENT_PASSWORD, 0)
}

extern "C" fn cf_url_copy_path(url: Id) -> Id {
    copy_decoded_component(url, COMPONENT_PATH, 0)
}

extern "C" fn cf_url_copy_query_string(url: Id, leave_escaped: Id) -> Id {
    copy_decoded_component(url, COMPONENT_QUERY, leave_escaped)
}

extern "C" fn cf_url_copy_resource_specifier(url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    let specifier = runtime::send(url, "resourceSpecifier", &[]);
    if specifier == 0 {
        0
    } else {
        string::make(&string::get(specifier))
    }
}

extern "C" fn cf_url_copy_scheme(url: Id) -> Id {
    copy_decoded_component(url, COMPONENT_SCHEME, 0)
}

extern "C" fn cf_url_copy_strict_path(url: Id, is_absolute_out: *mut bool) -> Id {
    if url == 0 {
        return 0;
    }
    let text = absolute_string_of(url);
    let Some(((start, end), _)) = component_span(&text, COMPONENT_PATH) else {
        if !is_absolute_out.is_null() {
            unsafe { *is_absolute_out = false };
        }
        return 0;
    };
    let slice = &text[start..end];
    let is_absolute = slice.starts_with('/');
    if !is_absolute_out.is_null() {
        unsafe { *is_absolute_out = is_absolute };
    }
    string::make(slice.strip_prefix('/').unwrap_or(slice))
}

extern "C" fn cf_url_copy_user_name(url: Id) -> Id {
    copy_decoded_component(url, COMPONENT_USER, 0)
}

extern "C" fn cf_url_create_string_by_replacing_percent_escapes(
    _allocator: usize,
    original: Id,
    leave_escaped: Id,
) -> Id {
    if original == 0 {
        return 0;
    }
    let source = string::get(original);
    let leave = if leave_escaped == 0 {
        String::new()
    } else {
        string::get(leave_escaped)
    };
    string::make(&percent_decode(&source, &leave))
}

extern "C" fn cf_url_get_byte_range_for_component(
    url: Id,
    component: isize,
    including_separators: *mut CFRange,
) -> CFRange {
    let not_found = CFRange {
        location: NOT_FOUND,
        length: 0,
    };
    if url == 0 {
        return not_found;
    }
    let text = relative_string_of(url);
    match component_span(&text, component) {
        Some(((start, end), (sep_start, sep_end))) => {
            if !including_separators.is_null() {
                unsafe {
                    *including_separators = CFRange {
                        location: sep_start as isize,
                        length: (sep_end - sep_start) as isize,
                    };
                }
            }
            CFRange {
                location: start as isize,
                length: (end - start) as isize,
            }
        }
        None => {
            if !including_separators.is_null() {
                unsafe { *including_separators = not_found };
            }
            not_found
        }
    }
}

extern "C" fn cf_url_get_port_number(url: Id) -> i32 {
    if url == 0 {
        return NO_PORT;
    }
    let text = absolute_string_of(url);
    component_span(&text, COMPONENT_PORT)
        .and_then(|((start, end), _)| text[start..end].parse::<i32>().ok())
        .unwrap_or(NO_PORT)
}
