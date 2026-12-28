//! Unit tests for `CFNetwork` messages, authentication, hosts, proxies, FTP listings, and Bonjour.
//!
//! Compiled under `#[cfg(feature = "own_tests")]` by `super::mod`. Uses `crate::apple::core_data::{collections,
//! data, string}`, `crate::apple_objects::runtime`, and `crate::loader::{run, symbols}`.
//!
//! Main parts, in order: shared symbol lookup helpers and unit tests covering `CFHTTPMessage`,
//! `CFHTTPAuthentication`, `CFHost`, `CFProxySupport`, `CFNetDiagnostics`, `CFFTPStream`, and
//! `CFNetServices`.

use std::sync::Once;

use super::CFStreamError;
use crate::apple::core_data::{collections, data, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::{run, symbols};

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

fn function(name: &str) -> usize {
    symbols::lookup(&format!("_{name}"))
        .unwrap_or_else(|| panic!("missing symbol {name}"))
        .0
}

fn data_object(name: &str) -> Id {
    let (address, _) = symbols::lookup(&format!("_{name}")).unwrap_or_else(|| panic!("missing data symbol {name}"));
    unsafe { *(address as *const Id) }
}

#[own_test]
fn http_message_parses_serializes_and_copies_with_type_ids() {
    setup();
    let get_type_id: extern "C" fn() -> usize = unsafe { std::mem::transmute(function("CFHTTPMessageGetTypeID")) };
    let cf_get_type_id: extern "C" fn(Id) -> usize = unsafe { std::mem::transmute(function("CFGetTypeID")) };
    let create_empty: extern "C" fn(usize, bool) -> Id =
        unsafe { std::mem::transmute(function("CFHTTPMessageCreateEmpty")) };
    let append_bytes: extern "C" fn(Id, *const u8, isize) -> bool =
        unsafe { std::mem::transmute(function("CFHTTPMessageAppendBytes")) };
    let is_complete: extern "C" fn(Id) -> bool =
        unsafe { std::mem::transmute(function("CFHTTPMessageIsHeaderComplete")) };
    let status_code: extern "C" fn(Id) -> isize =
        unsafe { std::mem::transmute(function("CFHTTPMessageGetResponseStatusCode")) };
    let copy_status_line: extern "C" fn(Id) -> Id =
        unsafe { std::mem::transmute(function("CFHTTPMessageCopyResponseStatusLine")) };
    let copy_header: extern "C" fn(Id, Id) -> Id =
        unsafe { std::mem::transmute(function("CFHTTPMessageCopyHeaderFieldValue")) };
    let copy_body: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(function("CFHTTPMessageCopyBody")) };
    let copy_serialized: extern "C" fn(Id) -> Id =
        unsafe { std::mem::transmute(function("CFHTTPMessageCopySerializedMessage")) };
    let create_request: extern "C" fn(usize, Id, Id, Id) -> Id =
        unsafe { std::mem::transmute(function("CFHTTPMessageCreateRequest")) };
    let copy_url: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(function("CFHTTPMessageCopyRequestURL")) };
    let copy_method: extern "C" fn(Id) -> Id =
        unsafe { std::mem::transmute(function("CFHTTPMessageCopyRequestMethod")) };
    let cf_release: extern "C" fn(Id) = unsafe { std::mem::transmute(function("CFRelease")) };

    let response = create_empty(0, false);
    assert_ne!(response, 0);
    assert_eq!(cf_get_type_id(response), get_type_id());
    assert!(!is_complete(response));

    let part_one = b"HTTP/1.1 201 Created\r\nX-Custom: alpha\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2\r\n";
    let part_two = b"Content-Type: text/plain\r\n\r\nhello world";
    assert!(append_bytes(response, part_one.as_ptr(), part_one.len() as isize));
    assert!(!is_complete(response));
    assert!(append_bytes(response, part_two.as_ptr(), part_two.len() as isize));
    assert!(is_complete(response));
    assert_eq!(status_code(response), 201);
    assert_eq!(string::get(copy_status_line(response)), "HTTP/1.1 201 Created");
    assert_eq!(string::get(copy_header(response, string::make("x-custom"))), "alpha");
    assert_eq!(data::bytes(copy_body(response)), b"hello world");
    let wire = String::from_utf8_lossy(&data::bytes(copy_serialized(response))).into_owned();
    assert!(wire.starts_with("HTTP/1.1 201 Created\r\n"));
    assert!(wire.contains("Set-Cookie: a=1\r\nSet-Cookie: b=2\r\n"));
    cf_release(response);

    let query_only_url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("https://example.com?q=1#frag")],
    );
    let query_request = create_request(0, string::make("GET"), query_only_url, 0);
    let query_wire = String::from_utf8(data::bytes(copy_serialized(query_request))).unwrap();
    assert!(query_wire.starts_with("GET /?q=1 HTTP/1.1\r\n"));
    assert!(query_wire.contains("Host: example.com\r\n"));
    cf_release(query_request);

    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("https://example.com:8443/api/score?v=1")],
    );
    let version = data_object("kCFHTTPVersion1_1");
    assert_eq!(string::get(version), "HTTP/1.1");
    let request = create_request(0, string::make("POST"), url, version);
    assert_eq!(string::get(copy_method(request)), "POST");
    let copied_url = copy_url(request);
    assert_ne!(copied_url, 0);
    let request_wire = String::from_utf8(data::bytes(copy_serialized(request))).unwrap();
    assert!(request_wire.starts_with("POST /api/score?v=1 HTTP/1.1\r\n"));
    assert!(request_wire.contains("Host: example.com:8443\r\n"));
    cf_release(copied_url);
    cf_release(request);
}

#[own_test]
fn http_authentication_applies_basic_and_digest_credentials() {
    setup();
    let create_response: extern "C" fn(usize, isize, Id, Id) -> Id =
        unsafe { std::mem::transmute(function("CFHTTPMessageCreateResponse")) };
    let create_request: extern "C" fn(usize, Id, Id, Id) -> Id =
        unsafe { std::mem::transmute(function("CFHTTPMessageCreateRequest")) };
    let set_header: extern "C" fn(Id, Id, Id) =
        unsafe { std::mem::transmute(function("CFHTTPMessageSetHeaderFieldValue")) };
    let copy_header: extern "C" fn(Id, Id) -> Id =
        unsafe { std::mem::transmute(function("CFHTTPMessageCopyHeaderFieldValue")) };
    let create_auth: extern "C" fn(usize, Id) -> Id =
        unsafe { std::mem::transmute(function("CFHTTPAuthenticationCreateFromResponse")) };
    let is_valid: extern "C" fn(Id, *mut CFStreamError) -> bool =
        unsafe { std::mem::transmute(function("CFHTTPAuthenticationIsValid")) };
    let copy_realm: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(function("CFHTTPAuthenticationCopyRealm")) };
    let copy_method: extern "C" fn(Id) -> Id =
        unsafe { std::mem::transmute(function("CFHTTPAuthenticationCopyMethod")) };
    let apply_credentials: extern "C" fn(Id, Id, Id, Id, *mut CFStreamError) -> bool =
        unsafe { std::mem::transmute(function("CFHTTPMessageApplyCredentials")) };

    let basic_response = create_response(0, 401, 0, 0);
    set_header(
        basic_response,
        string::make("WWW-Authenticate"),
        string::make("Basic realm=\"GameVault\""),
    );
    let basic_auth = create_auth(0, basic_response);
    let mut error = CFStreamError::NONE;
    assert!(is_valid(basic_auth, &mut error));
    assert_eq!(string::get(copy_realm(basic_auth)), "GameVault");
    assert_eq!(string::get(copy_method(basic_auth)), "Basic");

    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("http://example.com/private")],
    );
    let request = create_request(0, string::make("GET"), url, 0);
    assert!(apply_credentials(
        request,
        basic_auth,
        string::make("alice"),
        string::make("secret"),
        &mut error
    ));
    assert_eq!(
        string::get(copy_header(request, string::make("Authorization"))),
        "Basic YWxpY2U6c2VjcmV0"
    );

    let digest_response = create_response(0, 401, 0, 0);
    set_header(
        digest_response,
        string::make("WWW-Authenticate"),
        string::make("Digest realm=\"Arena\", nonce=\"abc123\", qop=\"auth\""),
    );
    let digest_auth = create_auth(0, digest_response);
    assert!(is_valid(digest_auth, &mut error));
    assert!(apply_credentials(
        request,
        digest_auth,
        string::make("alice"),
        string::make("secret"),
        &mut error
    ));
    let digest_header = string::get(copy_header(request, string::make("Authorization")));
    assert!(digest_header.starts_with("Digest username=\"alice\", realm=\"Arena\""));
    assert!(digest_header.contains("response=\""));
}

#[own_test]
fn host_proxy_diagnostics_ftp_and_net_services_work_offline() {
    setup();
    // CFHost resolves localhost offline into an Apple sockaddr_in.
    let create_host: extern "C" fn(usize, Id) -> Id = unsafe { std::mem::transmute(function("CFHostCreateWithName")) };
    let start_resolution: extern "C" fn(Id, i32, *mut CFStreamError) -> bool =
        unsafe { std::mem::transmute(function("CFHostStartInfoResolution")) };
    let get_addressing: extern "C" fn(Id, *mut bool) -> Id =
        unsafe { std::mem::transmute(function("CFHostGetAddressing")) };
    let host = create_host(0, string::make("localhost"));
    let mut error = CFStreamError::NONE;
    assert!(start_resolution(host, 0, &mut error));
    let mut resolved = false;
    let addresses = get_addressing(host, &mut resolved);
    assert!(resolved);
    let first_sockaddr = data::bytes(collections::array_items(addresses)[0]);
    assert_eq!(&first_sockaddr[4..8], &[127, 0, 0, 1]);

    // CFProxySupport evaluates proxy dictionaries and PAC directives.
    let proxies_for_url: extern "C" fn(Id, Id) -> Id =
        unsafe { std::mem::transmute(function("CFNetworkCopyProxiesForURL")) };
    let proxies_for_pac: extern "C" fn(Id, Id, *mut Id) -> Id =
        unsafe { std::mem::transmute(function("CFNetworkCopyProxiesForAutoConfigurationScript")) };
    let settings = collections::dictionary_from(&[
        (data_object("kCFNetworkProxiesHTTPEnable"), collections::number_int(1)),
        (data_object("kCFNetworkProxiesHTTPProxy"), string::make("proxy.local")),
        (data_object("kCFNetworkProxiesHTTPPort"), collections::number_int(8080)),
    ]);
    let target_url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("http://example.com/data")],
    );
    let proxy_list = proxies_for_url(target_url, settings);
    let first_proxy = collections::array_items(proxy_list)[0];
    assert_eq!(
        string::get(collections::dictionary_get(
            first_proxy,
            data_object("kCFProxyHostNameKey")
        )),
        "proxy.local"
    );
    let pac_list = proxies_for_pac(
        string::make("function FindProxyForURL(u, h) { return \"PROXY pac.local:3128; DIRECT\"; }"),
        target_url,
        std::ptr::null_mut(),
    );
    assert_eq!(collections::array_items(pac_list).len(), 2);

    // CFFTPCreateParsedResourceListing parses Unix ls -l lines.
    let parse_ftp: extern "C" fn(usize, *const u8, isize, *mut Id) -> isize =
        unsafe { std::mem::transmute(function("CFFTPCreateParsedResourceListing")) };
    let listing = b"-rw-r--r-- 1 player staff 1234 Jan 15 12:30 save.dat\r\n";
    let mut parsed_entry: Id = 0;
    let consumed = parse_ftp(0, listing.as_ptr(), listing.len() as isize, &mut parsed_entry);
    assert_eq!(consumed as usize, listing.len());
    assert_eq!(
        string::get(collections::dictionary_get(
            parsed_entry,
            data_object("kCFFTPResourceName")
        )),
        "save.dat"
    );
    assert_eq!(
        collections::number_as_i64(collections::dictionary_get(
            parsed_entry,
            data_object("kCFFTPResourceSize")
        )),
        1234
    );

    // CFNetServices registers, resolves, and round-trips RFC 1035 TXT records.
    let create_service: extern "C" fn(usize, Id, Id, Id, i32) -> Id =
        unsafe { std::mem::transmute(function("CFNetServiceCreate")) };
    let register_service: extern "C" fn(Id, *mut CFStreamError) -> bool =
        unsafe { std::mem::transmute(function("CFNetServiceRegister")) };
    let resolve_service: extern "C" fn(Id, *mut CFStreamError) -> bool =
        unsafe { std::mem::transmute(function("CFNetServiceResolve")) };
    let cancel_service: extern "C" fn(Id) = unsafe { std::mem::transmute(function("CFNetServiceCancel")) };
    let record_from_dictionary: extern "C" fn(usize, Id) -> Id =
        unsafe { std::mem::transmute(function("CFNetServiceCreateTXTDataWithDictionary")) };
    let dictionary_from_record: extern "C" fn(usize, Id) -> Id =
        unsafe { std::mem::transmute(function("CFNetServiceCreateDictionaryWithTXTData")) };
    let get_port: extern "C" fn(Id) -> i32 = unsafe { std::mem::transmute(function("CFNetServiceGetPortNumber")) };

    let published = create_service(
        0,
        string::make("local."),
        string::make("_game._tcp."),
        string::make("MatchRoom"),
        7777,
    );
    assert!(register_service(published, &mut error));
    let client = create_service(
        0,
        string::make("local."),
        string::make("_game._tcp."),
        string::make("MatchRoom"),
        0,
    );
    assert!(resolve_service(client, &mut error));
    assert_eq!(get_port(client), 7777);
    cancel_service(published);

    let record_dictionary = collections::dictionary_from(&[
        (string::make("map"), string::make("arena")),
        (string::make("ver"), data::make(b"2")),
    ]);
    let record_bytes = record_from_dictionary(0, record_dictionary);
    let round_trip = dictionary_from_record(0, record_bytes);
    assert_eq!(
        data::bytes(collections::dictionary_get(round_trip, string::make("map"))),
        b"arena"
    );
    assert_eq!(
        data::bytes(collections::dictionary_get(round_trip, string::make("ver"))),
        b"2"
    );
}
