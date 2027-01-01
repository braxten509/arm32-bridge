//! Pre-delivery HTML, Content-Security-Policy, and JavaScript module import rewriting for own schemes.
//!
//! Used by `super::requests`, `super::mod` (for `loadHTMLString:baseURL:`), and
//! `services::web_kit::scheme_tasks` so absolute own-scheme URLs, CSP directives, and static/literal
//! dynamic module imports are translated to virtual HTTPS before Chromium's parser touches them.
//!
//! Main parts, in order: CSP rewriting, HTML document rewriting (tags, attributes, styles, scripts,
//! import maps, referrer policy), and JavaScript static/literal dynamic module import rewriting.

use super::schemes;

/// HTML attributes whose values may hold absolute own-scheme URLs.
const URL_ATTRIBUTES: [&str; 6] = ["src", "href", "action", "poster", "data", "formaction"];
/// Content-Security-Policy header names rewritten when own schemes are active.
const CSP_HEADERS: [&str; 2] = ["content-security-policy", "content-security-policy-report-only"];

/// Rewrites a `Content-Security-Policy` value so any directive allowing an own scheme or own-scheme
/// origin also permits its private `.gamebridge.invalid` HTTPS equivalent.
pub fn rewrite_csp(policy: &str, own_schemes: &[String]) -> String {
    if own_schemes.is_empty() || policy.is_empty() {
        return policy.to_string();
    }
    let mut directives = Vec::new();
    for directive in policy.split(';') {
        let trimmed = directive.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut tokens = Vec::new();
        for token in trimmed.split_ascii_whitespace() {
            tokens.push(token.to_string());
            if let Some(extra) = csp_virtual_companion(token, own_schemes) {
                if !tokens.iter().any(|existing| existing.eq_ignore_ascii_case(&extra)) {
                    tokens.push(extra);
                }
            }
        }
        directives.push(tokens.join(" "));
    }
    directives.join("; ")
}

fn csp_virtual_companion(token: &str, own_schemes: &[String]) -> Option<String> {
    if token.starts_with('\'') {
        return None;
    }
    if let Some(scheme) = token.strip_suffix(':') {
        let lower = scheme.to_ascii_lowercase();
        if own_schemes.iter().any(|known| known.eq_ignore_ascii_case(&lower)) {
            let encoded = schemes::encode_scheme_label(&lower);
            return Some(format!("https://*.{encoded}{}", schemes::VIRTUAL_SUFFIX));
        }
        return None;
    }
    let mapped = schemes::to_virtual(token, own_schemes);
    (mapped != token).then_some(mapped)
}

/// Reports whether `header_name` is a Content-Security-Policy header.
pub fn is_csp_header(header_name: &str) -> bool {
    let lower = header_name.to_ascii_lowercase();
    CSP_HEADERS.contains(&lower.as_str())
}

/// Rewrites own-scheme URLs, CSP `<meta>` tags, `<style>`, `<script>` imports, and referrer policy
/// inside an HTML document before Chromium parses it.
pub fn rewrite_html(html: &str, own_schemes: &[String], add_referrer_policy: bool) -> String {
    let has_scheme = !own_schemes.is_empty();
    if !has_scheme && !add_referrer_policy {
        return html.to_string();
    }
    let mut output = String::with_capacity(html.len() + 64);
    let mut cursor = 0usize;
    let mut has_referrer_meta = false;
    let mut head_insert_at: Option<usize> = None;

    while cursor < html.len() {
        let Some(open_offset) = html[cursor..].find('<') else {
            output.push_str(&html[cursor..]);
            break;
        };
        let tag_start = cursor + open_offset;
        output.push_str(&html[cursor..tag_start]);

        // Preserve HTML comments verbatim.
        if html[tag_start..].starts_with("<!--") {
            let end = html[tag_start + 4..]
                .find("-->")
                .map_or(html.len(), |offset| tag_start + 4 + offset + 3);
            output.push_str(&html[tag_start..end]);
            cursor = end;
            continue;
        }
        let Some(tag_end) = find_tag_end(html, tag_start) else {
            output.push_str(&html[tag_start..]);
            break;
        };
        let raw_tag = &html[tag_start..=tag_end];
        let tag_name = extract_tag_name(raw_tag);

        if tag_name.eq_ignore_ascii_case("meta") && has_meta_referrer(raw_tag) {
            has_referrer_meta = true;
        }
        let rewritten_tag = if has_scheme {
            rewrite_open_tag(raw_tag, &tag_name, own_schemes)
        } else {
            raw_tag.to_string()
        };
        output.push_str(&rewritten_tag);
        if tag_name.eq_ignore_ascii_case("head") && head_insert_at.is_none() {
            head_insert_at = Some(output.len());
        }
        cursor = tag_end + 1;

        if has_scheme && tag_name.eq_ignore_ascii_case("style") {
            if let Some(close_at) = find_closing_tag(html, cursor, "style") {
                let body = &html[cursor..close_at];
                output.push_str(&schemes::rewrite_css_urls(body, own_schemes));
                cursor = close_at;
            }
        } else if has_scheme && tag_name.eq_ignore_ascii_case("script") {
            if let Some(close_at) = find_closing_tag(html, cursor, "script") {
                let body = &html[cursor..close_at];
                if is_importmap_tag(raw_tag) {
                    output.push_str(&rewrite_importmap(body, own_schemes));
                } else {
                    output.push_str(&rewrite_js_imports(body, own_schemes));
                }
                cursor = close_at;
            }
        }
    }

    if add_referrer_policy && !has_referrer_meta {
        let meta = "<meta name=\"referrer\" content=\"same-origin\">";
        if let Some(position) = head_insert_at {
            output.insert_str(position, meta);
        } else {
            output.insert_str(0, meta);
        }
    }
    output
}

fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (offset, byte) in html.as_bytes()[start + 1..].iter().enumerate() {
        match quote {
            Some(active) if *byte == active => quote = None,
            None if *byte == b'"' || *byte == b'\'' => quote = Some(*byte),
            None if *byte == b'>' => return Some(start + 1 + offset),
            _ => {}
        }
    }
    None
}

fn extract_tag_name(raw_tag: &str) -> String {
    let inner = raw_tag.strip_prefix('<').unwrap_or(raw_tag);
    if inner.starts_with('/') || inner.starts_with('!') || inner.starts_with('?') {
        return String::new();
    }
    inner
        .chars()
        .take_while(|character| character.is_ascii_alphanumeric() || *character == '-' || *character == ':')
        .collect()
}

fn find_closing_tag(html: &str, from: usize, tag_name: &str) -> Option<usize> {
    let lower = html[from..].to_ascii_lowercase();
    let needle = format!("</{tag_name}");
    let mut search = 0usize;
    while let Some(found) = lower[search..].find(&needle) {
        let at = search + found;
        let after = at + needle.len();
        let next_byte = lower.as_bytes().get(after).copied();
        if matches!(next_byte, Some(b'>' | b' ' | b'\t' | b'\r' | b'\n' | b'/')) {
            return Some(from + at);
        }
        search = after;
    }
    None
}

fn has_meta_referrer(raw_tag: &str) -> bool {
    let lower = raw_tag.to_ascii_lowercase();
    lower.contains("name=\"referrer\"") || lower.contains("name='referrer'") || lower.contains("name=referrer")
}

fn is_importmap_tag(raw_tag: &str) -> bool {
    let lower = raw_tag.to_ascii_lowercase();
    lower.contains("importmap")
}

fn is_csp_meta_tag(raw_tag: &str) -> bool {
    let lower = raw_tag.to_ascii_lowercase();
    lower.contains("content-security-policy")
}

fn rewrite_open_tag(raw_tag: &str, tag_name: &str, own_schemes: &[String]) -> String {
    if tag_name.is_empty() {
        return raw_tag.to_string();
    }
    let is_csp_meta = tag_name.eq_ignore_ascii_case("meta") && is_csp_meta_tag(raw_tag);
    let bytes = raw_tag.as_bytes();
    let mut output = String::with_capacity(raw_tag.len());
    let mut cursor = 1 + tag_name.len();
    if cursor > bytes.len() {
        return raw_tag.to_string();
    }
    output.push_str(&raw_tag[..cursor]);

    while cursor < bytes.len() {
        let space_start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        output.push_str(&raw_tag[space_start..cursor]);
        if cursor >= bytes.len() || bytes[cursor] == b'>' || bytes[cursor] == b'/' {
            output.push_str(&raw_tag[cursor..]);
            break;
        }
        let name_start = cursor;
        while cursor < bytes.len()
            && !bytes[cursor].is_ascii_whitespace()
            && bytes[cursor] != b'='
            && bytes[cursor] != b'>'
            && bytes[cursor] != b'/'
        {
            cursor += 1;
        }
        let attribute_name = &raw_tag[name_start..cursor];
        output.push_str(attribute_name);

        let after_name = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'=' {
            output.push_str(&raw_tag[after_name..cursor]);
            continue;
        }
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        output.push_str(&raw_tag[after_name..cursor]);
        if cursor >= bytes.len() {
            break;
        }

        let (quote, value_start, value_end, next_cursor) = if bytes[cursor] == b'"' || bytes[cursor] == b'\'' {
            let quote = bytes[cursor];
            let start = cursor + 1;
            let end = raw_tag[start..]
                .find(quote as char)
                .map_or(bytes.len(), |offset| start + offset);
            let next = if end < bytes.len() { end + 1 } else { end };
            (Some(quote as char), start, end, next)
        } else {
            let start = cursor;
            let mut end = start;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() && bytes[end] != b'>' {
                end += 1;
            }
            (None, start, end, end)
        };
        let raw_value = &raw_tag[value_start..value_end];
        let lower_name = attribute_name.to_ascii_lowercase();
        let mapped_value = if is_csp_meta && lower_name == "content" {
            rewrite_csp(raw_value, own_schemes)
        } else if lower_name == "style" {
            schemes::rewrite_css_urls(raw_value, own_schemes)
        } else if lower_name == "srcset" {
            rewrite_srcset(raw_value, own_schemes)
        } else if URL_ATTRIBUTES.contains(&lower_name.as_str()) {
            schemes::to_virtual(raw_value.trim(), own_schemes)
        } else {
            raw_value.to_string()
        };
        if let Some(quote_char) = quote {
            output.push(quote_char);
            output.push_str(&mapped_value);
            output.push(quote_char);
        } else {
            output.push_str(&mapped_value);
        }
        cursor = next_cursor;
    }
    output
}

fn rewrite_srcset(value: &str, own_schemes: &[String]) -> String {
    value
        .split(',')
        .map(|entry| {
            let trimmed = entry.trim();
            if let Some(space) = trimmed.find(|character: char| character.is_ascii_whitespace()) {
                format!(
                    "{}{}",
                    schemes::to_virtual(&trimmed[..space], own_schemes),
                    &trimmed[space..]
                )
            } else {
                schemes::to_virtual(trimmed, own_schemes)
            }
        })
        .collect::<Vec<String>>()
        .join(", ")
}

fn rewrite_importmap(json_text: &str, own_schemes: &[String]) -> String {
    if !mentions_any_scheme(json_text, own_schemes) {
        return json_text.to_string();
    }
    let bytes = json_text.as_bytes();
    let mut output = String::with_capacity(json_text.len());
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        if bytes[cursor] == b'"' {
            if let Some(end) = find_js_string_end(bytes, cursor) {
                let inner = &json_text[cursor + 1..end];
                let mapped = schemes::to_virtual(inner, own_schemes);
                output.push('"');
                output.push_str(&mapped);
                output.push('"');
                cursor = end + 1;
                continue;
            }
        }
        let character = json_text[cursor..].chars().next().unwrap();
        output.push(character);
        cursor += character.len_utf8();
    }
    output
}

// ----- JavaScript static and literal dynamic module import rewriting -----

/// Rewrites absolute own-scheme specifiers in JavaScript module imports.
///
/// Covers static `import`/`export ... from "..."`, side-effect `import "..."`, and literal dynamic
/// `import("...")` / ``import(`scheme://...`)``; computed `import(expr)` is left untouched.
pub fn rewrite_js_imports(source: &str, own_schemes: &[String]) -> String {
    if own_schemes.is_empty() || !mentions_any_scheme(source, own_schemes) {
        return source.to_string();
    }
    let bytes = source.as_bytes();
    let mut output = String::with_capacity(source.len() + 64);
    let mut cursor = 0usize;
    let mut expect_from_string = false;

    while cursor < bytes.len() {
        // Line comment.
        if bytes[cursor] == b'/' && bytes.get(cursor + 1) == Some(&b'/') {
            let end = source[cursor..]
                .find('\n')
                .map_or(bytes.len(), |offset| cursor + offset);
            output.push_str(&source[cursor..end]);
            cursor = end;
            continue;
        }
        // Block comment.
        if bytes[cursor] == b'/' && bytes.get(cursor + 1) == Some(&b'*') {
            let end = source[cursor + 2..]
                .find("*/")
                .map_or(bytes.len(), |offset| cursor + 2 + offset + 2);
            output.push_str(&source[cursor..end]);
            cursor = end;
            continue;
        }
        // String or template literal.
        if matches!(bytes[cursor], b'"' | b'\'' | b'`') {
            let quote = bytes[cursor];
            if let Some(end) = find_js_string_end(bytes, cursor) {
                let raw_literal = &source[cursor..=end];
                if expect_from_string {
                    expect_from_string = false;
                    let inner = &source[cursor + 1..end];
                    let mapped = rewrite_specifier_literal(inner, quote == b'`', own_schemes);
                    output.push(quote as char);
                    output.push_str(&mapped);
                    output.push(quote as char);
                } else {
                    output.push_str(raw_literal);
                }
                cursor = end + 1;
                continue;
            }
        }
        // Identifier / keyword check (`import`, `from`).
        if is_identifier_start(bytes[cursor]) {
            let start = cursor;
            while cursor < bytes.len() && is_identifier_continue(bytes[cursor]) {
                cursor += 1;
            }
            let word = &source[start..cursor];
            let preceded_by_dot = previous_non_space(bytes, start) == Some(b'.');
            output.push_str(word);
            if !preceded_by_dot && word == "from" {
                expect_from_string = true;
            } else if !preceded_by_dot && word == "import" {
                let after_space = skip_spaces(bytes, cursor);
                if matches!(bytes.get(after_space), Some(b'"' | b'\'')) {
                    expect_from_string = true;
                } else if bytes.get(after_space) == Some(&b'(') {
                    let inside = skip_spaces(bytes, after_space + 1);
                    if matches!(bytes.get(inside), Some(b'"' | b'\'' | b'`')) {
                        if let Some(end) = find_js_string_end(bytes, inside) {
                            let quote = bytes[inside];
                            let inner = &source[inside + 1..end];
                            let mapped = rewrite_specifier_literal(inner, quote == b'`', own_schemes);
                            output.push_str(&source[cursor..inside]);
                            output.push(quote as char);
                            output.push_str(&mapped);
                            output.push(quote as char);
                            cursor = end + 1;
                            continue;
                        }
                    }
                }
            } else if !word.is_empty() {
                expect_from_string = false;
            }
            continue;
        }
        if !bytes[cursor].is_ascii_whitespace() {
            expect_from_string = false;
        }
        let character = source[cursor..].chars().next().unwrap();
        output.push(character);
        cursor += character.len_utf8();
    }
    output
}

fn rewrite_specifier_literal(inner: &str, is_template: bool, own_schemes: &[String]) -> String {
    if !is_template || !inner.contains("${") {
        return schemes::to_virtual(inner, own_schemes);
    }
    // For template literals like `capacitor://localhost/${name}.js`, rewrite the leading authority.
    let prefix_end = inner.find("${").unwrap_or(inner.len());
    let prefix = &inner[..prefix_end];
    let mapped_prefix = schemes::to_virtual(prefix, own_schemes);
    if mapped_prefix != prefix {
        format!("{mapped_prefix}{}", &inner[prefix_end..])
    } else {
        inner.to_string()
    }
}

fn mentions_any_scheme(text: &str, own_schemes: &[String]) -> bool {
    let lower = text.to_ascii_lowercase();
    own_schemes.iter().any(|scheme| {
        let needle = format!("{}:", scheme.to_ascii_lowercase());
        lower.contains(&needle)
    })
}

fn find_js_string_end(bytes: &[u8], start: usize) -> Option<usize> {
    let quote = bytes[start];
    let mut index = start + 1;
    let mut escaped = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == quote {
            return Some(index);
        } else if quote != b'`' && (byte == b'\n' || byte == b'\r') {
            return None;
        }
        index += 1;
    }
    None
}

fn is_identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

fn is_identifier_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

fn skip_spaces(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}

fn previous_non_space(bytes: &[u8], mut index: usize) -> Option<u8> {
    while index > 0 {
        index -= 1;
        if !bytes[index].is_ascii_whitespace() {
            return Some(bytes[index]);
        }
    }
    None
}
