//! A website data store's proxies, and fetching a web view's pages through them.
//!
//! Used by `super::{loading, downloads}` and `super` for registration. Uses `media::web` for direct
//! requests, `services::network` for proxy configurations and `gamebridge_offline` to record.
//!
//! Main parts, in order: `register`, the store's list, fetching, and the plain HTTP exchange with a proxy.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use crate::apple::core_data::{collections, data, string};
use crate::apple::services::network::proxy_of;
pub(super) use crate::apple::services::network::Proxy;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use gamebridge_offline::http::{effective_port, split_url};
use gamebridge_offline::{global_mode, record_global_exchange, Request, Response};

const LIST: &str = "proxyConfigurations";
const WAIT: Duration = Duration::from_secs(20);
/// A page bigger than this is not fetched through a proxy.
const MOST_BYTES: u64 = 64 * 1024 * 1024;

pub(super) fn register() {
    methods(
        runtime::class_named("WKWebsiteDataStore"),
        &[
            ("proxyConfigurations", configurations as usize),
            ("setProxyConfigurations:", set_configurations as usize),
        ],
    );
}

extern "C" fn configurations(this: Id, _: Sel) -> Id {
    property_get(this, LIST).unwrap_or(0) as Id
}

extern "C" fn set_configurations(this: Id, _: Sel, list: Id) {
    property_set_object(this, LIST, list);
}

/// The first proxy of the view's data store, if it has one.
pub(super) fn for_view(view: Id) -> Option<Proxy> {
    let configuration = runtime::send(view, "configuration", &[]);
    let store = runtime::send(configuration, "websiteDataStore", &[]);
    collections::array_items(configurations(store, 0))
        .into_iter()
        .find_map(proxy_of)
}

/// Asks for a page, through `proxy` when there is one, using the data store's isolated `cookie_storage`.
pub(super) fn fetch(request: Id, proxy: Option<Proxy>, cookie_storage: Id) -> Option<(Id, Response)> {
    let Some(proxy) = proxy else {
        return direct(request, cookie_storage);
    };
    let url = runtime::send(request, "URL", &[]);
    let address = string::get(runtime::send(url, "absoluteString", &[]));
    let (scheme, host, port, uri) = split_url(&address)?;
    if proxy.excludes(&host) || !global_mode().reaches_internet() {
        return direct(request, cookie_storage);
    }
    let asked = Request {
        port: effective_port(&scheme, port),
        scheme,
        host,
        method: string::get(runtime::send(request, "HTTPMethod", &[])),
        uri,
        headers: headers_of(request),
        body: match runtime::send(request, "HTTPBody", &[]) {
            0 => Vec::new(),
            body => data::bytes(body),
        },
    };
    // Secure pages need a tunnel with its own handshake, which the engine has no code for.
    if asked.scheme != "http" {
        crate::log!("web view: {address} can't go through the proxy; only plain HTTP can");
        return proxy
            .allows_failover()
            .then(|| direct(request, cookie_storage))
            .flatten();
    }
    match exchange(&proxy, &asked) {
        Some(response) => {
            let _ = record_global_exchange(&asked, &response);
            Some((url, response))
        }
        None => proxy
            .allows_failover()
            .then(|| direct(request, cookie_storage))
            .flatten(),
    }
}

fn direct(request: Id, cookie_storage: Id) -> Option<(Id, Response)> {
    gamebridge_offline::is_global_active()
        .then(|| {
            crate::apple::media::web::fetch_request_with_cookies(
                request,
                cookie_storage,
                crate::apple::media::web::CredentialsMode::Include,
                None,
            )
        })
        .flatten()
}

fn headers_of(request: Id) -> Vec<(String, String)> {
    let fields = runtime::send(request, "allHTTPHeaderFields", &[]);
    collections::dictionary_pairs(fields)
        .into_iter()
        .map(|(name, value)| (string::get(name), string::get(value)))
        .collect()
}

/// One request through an HTTP or SOCKS 5 proxy, and its whole answer.
fn exchange(proxy: &Proxy, request: &Request) -> Option<Response> {
    let mut stream = TcpStream::connect((proxy.host.as_str(), proxy.port)).ok()?;
    stream.set_read_timeout(Some(WAIT)).ok()?;
    stream.set_write_timeout(Some(WAIT)).ok()?;
    let target = if proxy.socks {
        let port = u16::try_from(request.port).ok()?;
        socks_connect(&mut stream, proxy, &request.host, port)?;
        request.uri.clone()
    } else {
        format!("http://{}:{}{}", request.host, request.port, request.uri)
    };
    let mut head = format!(
        "{} {target} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept-Encoding: identity\r\n",
        request.method, request.host
    );
    for (name, value) in &request.headers {
        if !name.eq_ignore_ascii_case("Host") && !name.eq_ignore_ascii_case("Content-Length") {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    if let (false, Some(secret)) = (proxy.socks, &proxy.credential) {
        let words = format!("{}:{}", secret.0, secret.1);
        head.push_str(&format!("Proxy-Authorization: Basic {}\r\n", base64(words.as_bytes())));
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", request.body.len()));
    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(&request.body).ok()?;
    let mut answer = Vec::new();
    stream.take(MOST_BYTES).read_to_end(&mut answer).ok()?;
    parse(&answer)
}

fn socks_connect(stream: &mut TcpStream, proxy: &Proxy, host: &str, port: u16) -> Option<()> {
    let method = if proxy.credential.is_some() { 2 } else { 0 };
    stream.write_all(&[5, 1, method]).ok()?;
    let mut chosen = [0u8; 2];
    stream.read_exact(&mut chosen).ok()?;
    if chosen != [5, method] {
        return None;
    }
    if let Some((name, password)) = &proxy.credential {
        let mut sign = vec![1, name.len().min(255) as u8];
        sign.extend_from_slice(&name.as_bytes()[..name.len().min(255)]);
        sign.push(password.len().min(255) as u8);
        sign.extend_from_slice(&password.as_bytes()[..password.len().min(255)]);
        stream.write_all(&sign).ok()?;
        let mut told = [0u8; 2];
        stream.read_exact(&mut told).ok()?;
        if told[1] != 0 {
            return None;
        }
    }
    let mut ask = vec![5, 1, 0, 3, host.len().min(255) as u8];
    ask.extend_from_slice(&host.as_bytes()[..host.len().min(255)]);
    ask.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&ask).ok()?;
    let mut reply = [0u8; 4];
    stream.read_exact(&mut reply).ok()?;
    if reply[1] != 0 {
        return None;
    }
    let rest = match reply[3] {
        1 => 4 + 2,
        4 => 16 + 2,
        _ => {
            let mut length = [0u8];
            stream.read_exact(&mut length).ok()?;
            usize::from(length[0]) + 2
        }
    };
    let mut skipped = vec![0u8; rest];
    stream.read_exact(&mut skipped).ok()
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for group in bytes.chunks(3) {
        let mut word = [0u8; 3];
        word[..group.len()].copy_from_slice(group);
        let number = u32::from_be_bytes([0, word[0], word[1], word[2]]);
        for place in 0..4 {
            if place <= group.len() {
                out.push(LETTERS[(number >> (18 - 6 * place) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The answer of a server that closes when done, with chunked bodies joined.
fn parse(raw: &[u8]) -> Option<Response> {
    let end = raw.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
        .collect();
    let chunked = headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("Transfer-Encoding") && value.to_ascii_lowercase().contains("chunked")
    });
    let mut body = &raw[end + 4..];
    let joined = if chunked {
        let mut joined = Vec::new();
        while let Some(line) = body.windows(2).position(|window| window == b"\r\n") {
            let length = std::str::from_utf8(&body[..line]).ok()?;
            let length = usize::from_str_radix(length.split(';').next()?.trim(), 16).ok()?;
            let data = body.get(line + 2..line + 2 + length)?;
            if length == 0 {
                break;
            }
            joined.extend_from_slice(data);
            body = body.get(line + 4 + length..).unwrap_or(&[]);
        }
        joined
    } else {
        body.to_vec()
    };
    Some(Response::from_parts(status, headers, joined))
}
