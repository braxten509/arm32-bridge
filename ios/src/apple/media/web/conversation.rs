//! Asks a web server one question as an iPhone does.
//!
//! It goes with the cookies kept for that server and the headers an iPhone adds, follows answers to
//! other addresses, and keeps the cookies every answer sets.
//!
//! Used by `super::{session_transfer, transport}` around their single live request. Uses
//! `super::cookie_lines` and `gamebridge_offline`.
//!
//! Main parts, in order: `Jar` (which cookies a session sends and keeps), `converse`, the headers an
//! iPhone adds by itself, `follow`, and the next request after an answer that points elsewhere.

use gamebridge_offline::http::{effective_port, split_url};
use gamebridge_offline::{Request, Response};

use super::cookie_lines::{cookies_to_send, keep_cookies};
use super::session_transfer::Failure;
use crate::apple::core_data::{string, system_version};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::system_information;

/// Apple gives up after this many answers that point elsewhere.
const MOST_REDIRECTS: usize = 20;
/// `NSHTTPCookieAcceptPolicyNever`.
const NEVER_ACCEPT: usize = 1;

/// How a web-page fetch treats cookies across the initial request and every redirect hop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialsMode {
    /// Never send cookies and never store `Set-Cookie` on any hop.
    Omit,
    /// Send and store cookies only while the hop's origin matches the initiating page's origin.
    SameOrigin,
    /// Send and store cookies on every hop (using the page's data store jar).
    Include,
}

/// The cookies one question may use.
#[derive(Clone, Copy)]
pub(crate) struct Jar {
    /// An `NSHTTPCookieStorage`, or 0 for none. Storages never end.
    storage: Id,
    sends: bool,
    keeps: bool,
}

impl Jar {
    /// The one all of a game's plain questions share.
    pub(super) fn shared() -> Self {
        let class = runtime::class_named("NSHTTPCookieStorage");
        Self {
            storage: runtime::send(class, "sharedHTTPCookieStorage", &[]),
            sends: true,
            keeps: true,
        }
    }

    /// A specific `NSHTTPCookieStorage` (such as a `WKWebsiteDataStore`'s private jar).
    pub(super) fn for_storage(storage: Id) -> Self {
        Self {
            storage,
            sends: storage != 0,
            keeps: storage != 0,
        }
    }

    /// What a session's configuration and the request itself allow.
    pub(super) fn of(configuration: Id, request: Id) -> Self {
        let yes = |object: Id, message: &str| object == 0 || runtime::send(object, message, &[]) & 0xFF != 0;
        if configuration == 0 {
            return Self::shared();
        }
        let handles = yes(request, "HTTPShouldHandleCookies");
        Self {
            storage: runtime::send(configuration, "HTTPCookieStorage", &[]),
            sends: handles && yes(configuration, "HTTPShouldSetCookies"),
            keeps: handles && runtime::send(configuration, "HTTPCookieAcceptPolicy", &[]) != NEVER_ACCEPT,
        }
    }
}

/// Compares the `scheme://host:effective_port` origin of two HTTP(S) URLs.
fn same_http_origin(first: &str, second: &str) -> bool {
    let (Some((first_scheme, first_host, first_port, _)), Some((second_scheme, second_host, second_port, _))) =
        (split_url(first), split_url(second))
    else {
        return false;
    };
    first_scheme.eq_ignore_ascii_case(&second_scheme)
        && first_host.eq_ignore_ascii_case(&second_host)
        && effective_port(&first_scheme, first_port) == effective_port(&second_scheme, second_port)
}

/// Asks with `once` until an answer points nowhere else. The answer says where it came from.
pub(super) fn converse(
    request: &Request,
    jar: Jar,
    once: impl Fn(&Request) -> Result<Response, Failure>,
) -> Result<Response, Failure> {
    converse_asking(request, jar, once, |_, _, next| Some(next))
}

/// Same as [`converse`], enforcing a web fetch's `CredentialsMode` against `page_origin` on every hop.
pub(super) fn converse_with_credentials(
    request: &Request,
    jar: Jar,
    credentials: CredentialsMode,
    page_origin: Option<&str>,
    once: impl Fn(&Request) -> Result<Response, Failure>,
) -> Result<Response, Failure> {
    let allows_hop = |address: &str| -> bool {
        match credentials {
            CredentialsMode::Omit => false,
            CredentialsMode::Include => true,
            CredentialsMode::SameOrigin => page_origin.is_some_and(|origin| same_http_origin(origin, address)),
        }
    };
    let ask = |current: &Request| {
        let address = address_of(current);
        let hop_allows = allows_hop(&address);
        let mut asked = current.clone();
        in_pool(|| add_usual_headers(&mut asked));
        if !hop_allows {
            asked.headers.retain(|(name, _)| !name.eq_ignore_ascii_case("Cookie"));
        } else {
            let own_cookies = asked
                .headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("Cookie"));
            if jar.sends && jar.storage != 0 && !own_cookies {
                if let Some(cookies) = in_pool(|| cookies_to_send(jar.storage, &address)) {
                    asked.headers.push(("Cookie".into(), cookies));
                }
            }
        }
        let mut answer = once(&asked)?;
        if hop_allows && jar.keeps && jar.storage != 0 {
            in_pool(|| keep_cookies(jar.storage, &address, &answer.headers));
        } else if !hop_allows {
            answer
                .headers
                .retain(|(name, _)| !name.eq_ignore_ascii_case("Set-Cookie"));
        }
        Ok(answer)
    };
    follow(request, ask, |_, _, next| Some(next))
}

/// The same, where `goes_on` is asked at every answer that points elsewhere.
///
/// It gets the address asked, the answer and the next request, and gives what to ask instead, or
/// nothing to stay with this answer.
pub(super) fn converse_asking(
    request: &Request,
    jar: Jar,
    once: impl Fn(&Request) -> Result<Response, Failure>,
    goes_on: impl Fn(&str, &Response, Request) -> Option<Request>,
) -> Result<Response, Failure> {
    let ask = |current: &Request| {
        let address = address_of(current);
        let mut asked = current.clone();
        in_pool(|| add_usual_headers(&mut asked));
        let own_cookies = asked
            .headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("Cookie"));
        if jar.sends && jar.storage != 0 && !own_cookies {
            if let Some(cookies) = in_pool(|| cookies_to_send(jar.storage, &address)) {
                asked.headers.push(("Cookie".into(), cookies));
            }
        }
        let answer = once(&asked)?;
        if jar.keeps && jar.storage != 0 {
            in_pool(|| keep_cookies(jar.storage, &address, &answer.headers));
        }
        Ok(answer)
    };
    follow(request, ask, goes_on)
}

/// Goes from answer to answer for as long as they point elsewhere and `goes_on` agrees.
pub(super) fn follow(
    request: &Request,
    ask: impl Fn(&Request) -> Result<Response, Failure>,
    goes_on: impl Fn(&str, &Response, Request) -> Option<Request>,
) -> Result<Response, Failure> {
    let mut current = request.clone();
    for step in 0..=MOST_REDIRECTS {
        let address = address_of(&current);
        let mut answer = ask(&current)?;
        let next = in_pool(|| next_request(&current, &address, &answer));
        match next.and_then(|next| goes_on(&address, &answer, next)) {
            Some(next) => current = next,
            None => {
                if step > 0 {
                    answer.url = Some(address);
                }
                return Ok(answer);
            }
        }
    }
    Err(Failure::TooManyRedirects)
}

/// The headers an iPhone adds to a question that doesn't have them: some servers refuse without.
fn add_usual_headers(request: &mut Request) {
    let has = |request: &Request, name: &str| request.headers.iter().any(|(own, _)| own.eq_ignore_ascii_case(name));
    let mut usual = vec![
        ("Accept", "*/*"),
        ("Accept-Language", "en-US,en;q=0.9"),
        ("Connection", "keep-alive"),
    ];
    // Android's own web part asks for packed answers itself, and unpacks only what it asked for.
    if cfg!(not(target_os = "android")) {
        usual.push(("Accept-Encoding", "gzip, deflate"));
    }
    for (name, value) in usual {
        if !has(request, name) {
            request.headers.push((name.into(), value.into()));
        }
    }
    if !has(request, "User-Agent") {
        request.headers.push(("User-Agent".into(), game_and_system()));
    }
}

/// `Game/12 CFNetwork/1410.0.3 Darwin/22.6.0`, with the numbers of the iPhone the game is told it runs on.
fn game_and_system() -> String {
    /// The web part's version of each Darwin.
    const WEB_VERSIONS: [(u32, &str); 15] = [
        (11, "548.1.4"),
        (13, "609.1.4"),
        (14, "711.3.18"),
        (15, "758.5.3"),
        (16, "811.5.4"),
        (17, "897.15"),
        (18, "978.0.7"),
        (19, "1121.2.2"),
        (20, "1240.0.4"),
        (21, "1335.0.3"),
        (22, "1410.0.3"),
        (23, "1490.0.4"),
        (24, "1568.100.1"),
        (25, "3860.100.1"),
        (27, "3896.300.71"),
    ];
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let fact = |key: &str| {
        let value = runtime::send(
            bundle,
            "objectForInfoDictionaryKey:",
            &[counted::autorelease(string::make(key))],
        );
        if value == 0 {
            String::new()
        } else {
            string::get(value)
        }
    };
    let program = system_information::program_name();
    let name: String = Some(fact("CFBundleName"))
        .filter(|name| !name.is_empty())
        .unwrap_or(program)
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect();
    let version = Some(fact("CFBundleVersion")).filter(|version| !version.is_empty());
    let darwin = system_version::darwin_release();
    let major: u32 = darwin.split('.').next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let newest_known = WEB_VERSIONS.iter().rev().find(|&&(from, _)| from <= major);
    let web = newest_known.unwrap_or(&WEB_VERSIONS[0]).1;
    match version {
        Some(version) => format!("{name}/{version} CFNetwork/{web} Darwin/{darwin}"),
        None => format!("{name} (unknown version) CFNetwork/{web} Darwin/{darwin}"),
    }
}

pub(super) fn in_pool<Answer>(work: impl FnOnce() -> Answer) -> Answer {
    let mark = counted::pool_mark();
    let answer = work();
    counted::pool_drain(mark);
    answer
}

pub(super) fn address_of(request: &Request) -> String {
    let usual = effective_port(&request.scheme, 0);
    let port = match request.port == usual {
        true => String::new(),
        false => format!(":{}", request.port),
    };
    format!("{}://{}{port}{}", request.scheme, request.host, request.uri)
}

/// Where the answer sends the game on to, if it does.
fn next_request(asked: &Request, address: &str, answer: &Response) -> Option<Request> {
    if !matches!(answer.status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    let place = answer.header("Location").filter(|place| !place.is_empty())?;
    let class = runtime::class_named("NSURL");
    let base = runtime::send(class, "URLWithString:", &[string::make(address)]);
    let next = runtime::send(class, "URLWithString:relativeToURL:", &[string::make(place), base]);
    let text = string::get(runtime::send(next, "absoluteString", &[]));
    let (scheme, host, port, uri) = split_url(&text)?;
    if !matches!(scheme.as_str(), "http" | "https") {
        return None;
    }
    let mut request = asked.clone();
    // As every browser does: a form isn't sent twice, except where the server says to.
    let forgets_body = match answer.status {
        303 => asked.method != "HEAD",
        301 | 302 => asked.method == "POST",
        _ => false,
    };
    if forgets_body {
        request.method = "GET".into();
        request.body.clear();
        request
            .headers
            .retain(|(name, _)| !name.to_ascii_lowercase().starts_with("content-"));
    }
    let port = effective_port(&scheme, port);
    if !host.eq_ignore_ascii_case(&asked.host) || port != asked.port || scheme != asked.scheme {
        // Meant for the first server only.
        let own = ["Authorization", "Cookie", "Host"];
        request
            .headers
            .retain(|(name, _)| !own.iter().any(|kept_back| name.eq_ignore_ascii_case(kept_back)));
    }
    request.port = port;
    request.scheme = scheme;
    request.host = host;
    request.uri = uri;
    Some(request)
}
