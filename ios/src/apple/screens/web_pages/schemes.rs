//! Reversible mapping between an app's own URL schemes and private HTTPS addresses.
//!
//! Used by `super` at the boundary with Android's web viewer, by `super::requests` for Origin and
//! CORS headers, and by `super::cookies` for own-scheme cookies. Uses only the Rust standard library.
//!
//! Main parts, in order: host constants, `to_virtual` and `from_virtual`, origin and cookie header
//! translation, CSS URL rewriting, and lossless host/scheme label encoding.

/// Reserved RFC 2606 suffix that never resolves on the public internet.
pub const VIRTUAL_SUFFIX: &str = ".gamebridge.invalid";
/// Scheme prefix for hex-encoded schemes containing punctuation (`+`, `-`, `.`).
const ENCODED_SCHEME_PREFIX: &str = "z0-";
/// Placeholder host label when an own-scheme URL has an empty host (`app:///path`) or no authority (`app:path`).
const EMPTY_HOST_LABEL: &str = "none";
/// Maximum number of characters allowed in a single DNS label.
const MAX_LABEL_LENGTH: usize = 63;
/// Chunk length for hex-encoded host labels (even, under 63).
const HEX_LABEL_CHUNK: usize = 60;
/// Maximum HTTP port number.
const MAX_PORT: u32 = 65535;
/// Schemes handled natively by browsers and never mapped to virtual HTTPS.
const BUILTIN_SCHEMES: [&str; 9] = ["http", "https", "file", "ftp", "about", "data", "blob", "ws", "wss"];

/// Translates `address` to its stable private HTTPS address when its scheme is in `own_schemes`.
///
/// Preserves ports, mixed-case hosts, empty hosts (`app:///x`), opaque paths (`app:x`), queries,
/// and fragments. Leaves built-in schemes and already-virtual addresses untouched.
pub fn to_virtual(address: &str, own_schemes: &[String]) -> String {
    let Some((raw_scheme, after_colon)) = address.split_once(':') else {
        return address.to_string();
    };
    let scheme = raw_scheme.to_ascii_lowercase();
    if BUILTIN_SCHEMES.contains(&scheme.as_str())
        || !own_schemes.iter().any(|known| known.eq_ignore_ascii_case(&scheme))
    {
        return address.to_string();
    }
    let scheme_label = encode_scheme(&scheme);
    let Some(after_slashes) = after_colon.strip_prefix("//") else {
        let rest = after_colon.strip_prefix('/').unwrap_or(after_colon);
        let leading = if after_colon.starts_with('/') { "o1" } else { "o0" };
        return format!("https://{EMPTY_HOST_LABEL}.{leading}.{scheme_label}{VIRTUAL_SUFFIX}/{rest}");
    };
    let authority_end = after_slashes.find(['/', '?', '#']).unwrap_or(after_slashes.len());
    let authority = &after_slashes[..authority_end];
    let tail = &after_slashes[authority_end..];
    let (host, port) = split_host_and_port(authority);
    let port_number = port.unwrap_or(0);
    let (host_section, mode) = if host.is_empty() {
        (EMPTY_HOST_LABEL.to_string(), 'e')
    } else if is_plain_lowercase_host(host) {
        (host.to_string(), 'h')
    } else {
        (encode_hex_labels(host.as_bytes()), 'x')
    };
    format!("https://{host_section}.{mode}{port_number}.{scheme_label}{VIRTUAL_SUFFIX}{tail}")
}

/// Reverses a private `.gamebridge.invalid` HTTPS address back to its original own-scheme address.
///
/// Leaves any non-virtual address unchanged.
pub fn from_virtual(address: &str) -> String {
    let Some(after_scheme) = strip_https_prefix(address) else {
        return address.to_string();
    };
    let authority_end = after_scheme.find(['/', '?', '#']).unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let tail = &after_scheme[authority_end..];
    let Some((scheme, kind, host, port)) = decode_virtual_authority(authority) else {
        return address.to_string();
    };
    match kind {
        VirtualKind::Opaque { had_leading_slash } => {
            let trimmed = tail.strip_prefix('/').unwrap_or(tail);
            if had_leading_slash {
                format!("{scheme}:/{trimmed}")
            } else {
                format!("{scheme}:{trimmed}")
            }
        }
        VirtualKind::Hierarchical => match port {
            Some(port) => format!("{scheme}://{host}:{port}{tail}"),
            None => format!("{scheme}://{host}{tail}"),
        },
    }
}

/// Reports whether `address` uses our private `.gamebridge.invalid` virtual host.
pub fn is_virtual(address: &str) -> bool {
    let Some(after_scheme) = strip_https_prefix(address) else {
        return false;
    };
    let authority_end = after_scheme.find(['/', '?', '#']).unwrap_or(after_scheme.len());
    decode_virtual_authority(&after_scheme[..authority_end]).is_some()
}

/// The scheme + host + optional port origin of `address` (without path, query, or fragment).
pub fn origin_part(address: &str) -> Option<String> {
    let (scheme, after_colon) = address.split_once(':')?;
    let after_slashes = after_colon.strip_prefix("//")?;
    let authority_end = after_slashes.find(['/', '?', '#']).unwrap_or(after_slashes.len());
    let authority = &after_slashes[..authority_end];
    Some(format!("{}://{authority}", scheme.to_ascii_lowercase()))
}

/// Translates an `Origin` or `Referer` header value from a virtual address back to its own scheme.
pub fn translate_request_origin(value: &str) -> String {
    if is_virtual(value) {
        from_virtual(value)
    } else {
        value.to_string()
    }
}

/// Translates an `Access-Control-Allow-Origin` response value from an own scheme to its virtual origin.
pub fn translate_allow_origin(value: &str, own_schemes: &[String]) -> String {
    let trimmed = value.trim();
    if trimmed == "*" || trimmed.eq_ignore_ascii_case("null") {
        return value.to_string();
    }
    let translated = to_virtual(trimmed, own_schemes);
    if translated != trimmed {
        return translated;
    }
    value.to_string()
}

/// Rewrites a cookie's `Domain=` attribute when sending a cookie to Android for a virtual host.
pub fn translate_cookie_outbound(address: &str, line: &str, own_schemes: &[String]) -> (String, String) {
    let virtual_address = to_virtual(address, own_schemes);
    if virtual_address == address {
        return (virtual_address, line.to_string());
    }
    let Some(virtual_host) = host_of_https(&virtual_address) else {
        return (virtual_address, line.to_string());
    };
    let rewritten = rewrite_cookie_domain(line, |_| Some(virtual_host.clone()));
    (virtual_address, rewritten)
}

/// Rewrites a cookie's address and `Domain=` attribute when reading cookies back from Android.
pub fn translate_cookie_inbound(address: &str, line: &str) -> String {
    if !is_virtual(address) {
        return line.to_string();
    }
    rewrite_cookie_domain(line, |domain| {
        let trimmed = domain.trim_start_matches('.');
        let (_, _, host, _) = decode_virtual_authority(trimmed)?;
        (!host.is_empty()).then_some(host)
    })
}

/// Rewrites absolute own-scheme `url(...)` references inside a CSS stylesheet to virtual HTTPS.
///
/// Handles unquoted, single-quoted, and double-quoted `url(...)` values so `@font-face` and CSS
/// images on own-scheme pages stay same-origin inside Chromium.
pub fn rewrite_css_urls(css: &str, own_schemes: &[String]) -> String {
    if own_schemes.is_empty() {
        return css.to_string();
    }
    let bytes = css.as_bytes();
    let mut output = String::with_capacity(css.len());
    let mut cursor = 0;
    while cursor < bytes.len() {
        if let Some(found) = find_css_url(&css[cursor..]) {
            let start = cursor + found;
            output.push_str(&css[cursor..start]);
            let inner_start = start + 4;
            if let Some(inner_end_offset) = find_closing_paren(&css[inner_start..]) {
                let inner_end = inner_start + inner_end_offset;
                let inner = css[inner_start..inner_end].trim();
                let (quote, raw_url) = strip_matching_quotes(inner);
                let translated = to_virtual(raw_url, own_schemes);
                output.push_str("url(");
                if let Some(quote_char) = quote {
                    output.push(quote_char);
                    output.push_str(&translated);
                    output.push(quote_char);
                } else {
                    output.push_str(&translated);
                }
                output.push(')');
                cursor = inner_end + 1;
                continue;
            }
        }
        output.push_str(&css[cursor..]);
        break;
    }
    output
}

// ----- Encoding helpers -----

enum VirtualKind {
    Hierarchical,
    Opaque { had_leading_slash: bool },
}

fn strip_https_prefix(address: &str) -> Option<&str> {
    let (scheme, rest) = address.split_once("://")?;
    scheme.eq_ignore_ascii_case("https").then_some(rest)
}

fn host_of_https(address: &str) -> Option<String> {
    let rest = strip_https_prefix(address)?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let (host, _) = split_host_and_port(authority);
    (!host.is_empty()).then(|| host.to_string())
}

fn split_host_and_port(authority: &str) -> (&str, Option<u16>) {
    if authority.starts_with('[') {
        if let Some(close) = authority.find(']') {
            let host = &authority[..=close];
            let port = authority[close + 1..]
                .strip_prefix(':')
                .and_then(|digits| digits.parse::<u16>().ok());
            return (host, port);
        }
        return (authority, None);
    }
    if let Some((host, digits)) = authority.rsplit_once(':') {
        if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
            if let Ok(port) = digits.parse::<u16>() {
                return (host, Some(port));
            }
        }
    }
    (authority, None)
}

fn is_plain_lowercase_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 180 {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= MAX_LABEL_LENGTH
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    })
}

/// Encodes an own-scheme name into its DNS label form for `.gamebridge.invalid` hosts and CSP rules.
pub fn encode_scheme_label(scheme: &str) -> String {
    encode_scheme(&scheme.to_ascii_lowercase())
}

fn encode_scheme(scheme: &str) -> String {
    let plain = !scheme.is_empty()
        && scheme.len() <= MAX_LABEL_LENGTH
        && !scheme.starts_with(ENCODED_SCHEME_PREFIX)
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    if plain {
        scheme.to_string()
    } else {
        format!("{ENCODED_SCHEME_PREFIX}{}", hex_encode(scheme.as_bytes()))
    }
}

fn decode_scheme(label: &str) -> Option<String> {
    let lower = label.to_ascii_lowercase();
    if let Some(hex) = lower.strip_prefix(ENCODED_SCHEME_PREFIX) {
        let bytes = hex_decode(hex)?;
        let text = String::from_utf8(bytes).ok()?;
        return (!text.is_empty()).then_some(text);
    }
    (!lower.is_empty()
        && lower
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit()))
    .then_some(lower)
}

fn decode_virtual_authority(authority: &str) -> Option<(String, VirtualKind, String, Option<u16>)> {
    let (hostname, _) = split_host_and_port(authority);
    let lower = hostname.to_ascii_lowercase();
    let without_suffix = lower.strip_suffix(VIRTUAL_SUFFIX)?;
    let (before_scheme, scheme_label) = without_suffix.rsplit_once('.')?;
    let scheme = decode_scheme(scheme_label)?;
    let (host_section, meta_label) = before_scheme.rsplit_once('.')?;
    let mode = meta_label.as_bytes().first().copied()?;
    let port_digits = &meta_label[1..];
    let port_value: u32 = port_digits.parse().ok()?;
    if port_value > MAX_PORT {
        return None;
    }
    let port = (port_value > 0).then_some(port_value as u16);
    match mode {
        b'h' => Some((scheme, VirtualKind::Hierarchical, host_section.to_string(), port)),
        b'e' => Some((scheme, VirtualKind::Hierarchical, String::new(), port)),
        b'x' => {
            let joined: String = host_section.split('.').collect();
            let bytes = hex_decode(&joined)?;
            let host = String::from_utf8(bytes).ok()?;
            Some((scheme, VirtualKind::Hierarchical, host, port))
        }
        b'o' => Some((
            scheme,
            VirtualKind::Opaque {
                had_leading_slash: port_value == 1,
            },
            String::new(),
            None,
        )),
        _ => None,
    }
}

fn encode_hex_labels(bytes: &[u8]) -> String {
    let hex = hex_encode(bytes);
    let mut labels = Vec::new();
    let mut offset = 0;
    while offset < hex.len() {
        let end = (offset + HEX_LABEL_CHUNK).min(hex.len());
        labels.push(&hex[offset..end]);
        offset = end;
    }
    labels.join(".")
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let nibble = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    };
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        out.push((nibble(pair[0])? << 4) | nibble(pair[1])?);
    }
    Some(out)
}

fn rewrite_cookie_domain(line: &str, replace: impl Fn(&str) -> Option<String>) -> String {
    let mut parts = Vec::new();
    for (index, segment) in line.split(';').enumerate() {
        if index > 0 {
            let trimmed = segment.trim();
            if let Some((name, value)) = trimmed.split_once('=') {
                if name.trim().eq_ignore_ascii_case("Domain") {
                    if let Some(mapped) = replace(value.trim()) {
                        parts.push(format!(" Domain={mapped}"));
                    }
                    continue;
                }
            }
        }
        parts.push(segment.to_string());
    }
    parts.join(";")
}

fn find_css_url(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    for index in 0..bytes.len().saturating_sub(3) {
        if bytes[index..index + 4].eq_ignore_ascii_case(b"url(") {
            let boundary_ok = index == 0
                || !bytes[index - 1].is_ascii_alphanumeric() && bytes[index - 1] != b'-' && bytes[index - 1] != b'_';
            if boundary_ok {
                return Some(index);
            }
        }
    }
    None
}

fn find_closing_paren(text: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    let mut escaped = false;
    for (index, byte) in text.bytes().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            continue;
        }
        match quote {
            Some(current) if byte == current => quote = None,
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b')' => return Some(index),
            _ => {}
        }
    }
    None
}

fn strip_matching_quotes(text: &str) -> (Option<char>, &str) {
    if text.len() >= 2 {
        if let Some(inner) = text.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')) {
            return (Some('"'), inner.trim());
        }
        if let Some(inner) = text.strip_prefix('\'').and_then(|rest| rest.strip_suffix('\'')) {
            return (Some('\''), inner.trim());
        }
    }
    (None, text)
}
