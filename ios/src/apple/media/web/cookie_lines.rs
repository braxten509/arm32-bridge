//! Reads the cookies servers set, and writes the ones a question goes out with.
//!
//! Used by `super::conversation` for live questions and by `super::cookies_and_cache` when a game
//! reads the headers itself. Uses `super::cookies_and_cache` (the storages),
//! `crate::apple::core_data` and `crate::apple::services::extras` (dates).
//!
//! Main parts, in order: `cookies_to_send` and `keep_cookies`, one `Set-Cookie` line with its place,
//! date and server, and several in one header.

use super::cookies_and_cache::{
    cookie_with_properties, request_headers_for_cookies, storage_cookies_for_url, storage_set_cookie,
};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple_objects::runtime::{self, Id};

/// The `Cookie` header for a question to `address`, if there are any for it. Needs a pool.
pub(super) fn cookies_to_send(storage: Id, address: &str) -> Option<String> {
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make(address)],
    );
    let cookies = storage_cookies_for_url(storage, 0, url);
    let headers = request_headers_for_cookies(0, 0, cookies);
    let text = collections::dictionary_named(headers, "Cookie");
    (text != 0).then(|| string::get(text))
}

/// Keeps what the headers of an answer from `address` set. Needs a pool.
pub(super) fn keep_cookies(storage: Id, address: &str, headers: &[(String, String)]) {
    let mut lines = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("Set-Cookie"))
        .peekable();
    if lines.peek().is_none() {
        return;
    }
    let Some((_, host, _, uri)) = gamebridge_offline::http::split_url(address) else {
        return;
    };
    let path = uri.split(['?', '#']).next().unwrap_or("/");
    for (_, line) in lines {
        if let Some(cookie) = parse_set_cookie_line(line, &host, folder_of(path)) {
            storage_set_cookie(storage, 0, cookie);
        }
    }
}

pub(super) fn parse_set_cookie_line(line: &str, default_domain: &str, default_path: &str) -> Option<Id> {
    let mut parts = line.split(';');
    let first = parts.next()?.trim();
    let (raw_name, raw_value) = first.split_once('=')?;
    let name = raw_name.trim();
    if name.is_empty() {
        return None;
    }
    let value = raw_value.trim();
    let mut domain = default_domain.to_ascii_lowercase();
    let mut explicit_domain = false;
    let mut path = default_path.to_string();
    let mut secure = false;
    let mut http_only = false;
    let now = extras::now_since_2001();
    let (mut max_age, mut expires): (Option<f64>, Option<f64>) = (None, None);
    for attribute in parts {
        let trimmed = attribute.trim();
        if trimmed.is_empty() {
            continue;
        }
        match trimmed.split_once('=') {
            Some((key, entry_value)) => match key.trim().to_ascii_lowercase().as_str() {
                "domain" if !entry_value.trim().is_empty() => {
                    let candidate = entry_value.trim().to_ascii_lowercase();
                    if !default_domain.is_empty() && !domain_allows_origin(&candidate, default_domain) {
                        return None;
                    }
                    domain = if candidate.starts_with('.') {
                        candidate
                    } else {
                        format!(".{candidate}")
                    };
                    explicit_domain = true;
                }
                "path" if !entry_value.trim().is_empty() => path = entry_value.trim().to_string(),
                "max-age" => max_age = entry_value.trim().parse::<f64>().ok().map(|age| age + now),
                "expires" => expires = parse_date(entry_value),
                _ => {}
            },
            None => match trimmed.to_ascii_lowercase().as_str() {
                "secure" => secure = true,
                "httponly" => http_only = true,
                _ => {}
            },
        }
    }
    let mut pairs = vec![
        (string::hand_out("Name"), string::hand_out(name)),
        (string::hand_out("Value"), string::hand_out(value)),
        (string::hand_out("Domain"), string::hand_out(&domain)),
        (string::hand_out("Path"), string::hand_out(&path)),
        (
            string::hand_out("HostOnly"),
            string::hand_out(if explicit_domain { "FALSE" } else { "TRUE" }),
        ),
    ];
    if secure {
        pairs.push((string::hand_out("Secure"), string::hand_out("TRUE")));
    }
    if http_only {
        pairs.push((string::hand_out("HttpOnly"), string::hand_out("TRUE")));
    }
    if let Some(end) = max_age.or(expires) {
        pairs.push((string::hand_out("Expires"), extras::date(end)));
    }
    let map = collections::dictionary_from(&pairs);
    Some(cookie_with_properties(runtime::class_named("NSHTTPCookie"), 0, map))
}

/// The folder a page lies in: where its cookies belong when they don't say.
pub(super) fn folder_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(end) if end > 0 => &path[..end],
        _ => "/",
    }
}

/// Reads a date such as `Wed, 09 Jun 2027 10:18:14 GMT` in any of the forms servers use, in seconds
/// since 2001.
pub(super) fn parse_date(text: &str) -> Option<f64> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    const DAYS_TO_2001: i64 = 730_791;
    let (mut day, mut month, mut year, mut time) = (None, None, None, None);
    for word in text.split([' ', '-', ',']).filter(|word| !word.is_empty()) {
        if word.contains(':') {
            let mut parts = word.split(':').map(|part| part.parse::<i64>().ok());
            time = Some(parts.next()?? * 3600 + parts.next()?? * 60 + parts.next().flatten().unwrap_or(0));
        } else if let Ok(number) = word.parse::<i64>() {
            match day {
                None => day = Some(number),
                Some(_) if year.is_none() => year = Some(number),
                Some(_) => {}
            }
        } else if month.is_none() {
            let start = word.get(..3).unwrap_or("").to_ascii_lowercase();
            month = MONTHS
                .iter()
                .position(|&name| name == start)
                .map(|place| place as i64 + 1);
        }
    }
    let (day, month, mut year) = (day?, month?, year?);
    if year < 100 {
        year += if year < 70 { 2000 } else { 1900 };
    }
    // Days since the first of March of year 0, with the leap day at a year's end.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = year * 365 + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    let days = days + (month * 153 + 2) / 5 + day - 1;
    Some(((days - DAYS_TO_2001) * 86_400 + time.unwrap_or(0)) as f64)
}

pub(super) fn domain_allows_origin(cookie_domain: &str, origin_host: &str) -> bool {
    let domain = cookie_domain.trim_start_matches('.').to_ascii_lowercase();
    let host = origin_host.to_ascii_lowercase();
    if domain.is_empty() || host.is_empty() {
        return false;
    }
    if host == domain {
        return true;
    }
    if !domain.contains('.') {
        return false;
    }
    host.ends_with(&domain) && host.as_bytes()[host.len() - domain.len() - 1] == b'.'
}

/// Several cookies in one header, with commas between them; a date has commas of its own.
pub(super) fn separate_cookies(header: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut start = 0;
    for (comma, _) in header.match_indices(',') {
        let rest = header[comma + 1..].trim_start();
        let name = rest.split(['=', ';', ',']).next().unwrap_or("");
        let begins_cookie = rest[name.len()..].starts_with('=') && !name.is_empty() && !name.contains(' ');
        if begins_cookie {
            found.push(header[start..comma].trim());
            start = comma + 1;
        }
    }
    found.push(header[start..].trim());
    found
}
