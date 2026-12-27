//! Foundation `NSURLProtectionSpace`: the server or proxy that is asking for a password.
//!
//! Used by `super::register`. Games make these to look up stored credentials, and authentication
//! challenges carry one.
//!
//! Uses `crate::apple::core_data::string`, `crate::apple::shared::{counted, object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: property keys, `register`, the two initializers, the properties, and
//! equality, copying and coding.

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_copy};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const HOST: &str = "protectionHost";
const PORT: &str = "protectionPort";
const PROTOCOL: &str = "protectionProtocol";
const PROXY_TYPE: &str = "protectionProxyType";
const REALM: &str = "protectionRealm";
const METHOD: &str = "protectionMethod";

/// The text properties, with the key each is archived under.
const TEXTS: [(&str, &str); 5] = [
    (HOST, "NS.host"),
    (PROTOCOL, "NS.protocol"),
    (PROXY_TYPE, "NS.proxyType"),
    (REALM, "NS.realm"),
    (METHOD, "NS.authenticationMethod"),
];
const PORT_ARCHIVE_KEY: &str = "NS.port";

const DEFAULT_METHOD: &str = "NSURLAuthenticationMethodDefault";
const DIGEST_METHOD: &str = "NSURLAuthenticationMethodHTTPDigest";
const HTTPS: &str = "https";

/// Registers `NSURLProtectionSpace`.
pub(super) fn register() {
    let class = define_class("NSURLProtectionSpace", "NSObject", INSTANCE_SIZE);
    class_methods(class, &[("supportsSecureCoding", supports_coding as usize)]);
    methods(
        class,
        &[
            (
                "initWithHost:port:protocol:realm:authenticationMethod:",
                init_with_host as usize,
            ),
            (
                "initWithProxyHost:port:type:realm:authenticationMethod:",
                init_with_proxy as usize,
            ),
            ("host", host as usize),
            ("port", port as usize),
            ("protocol", protocol as usize),
            ("proxyType", proxy_type as usize),
            ("realm", realm as usize),
            ("authenticationMethod", method as usize),
            ("isProxy", is_proxy as usize),
            ("receivesCredentialSecurely", receives_securely as usize),
            ("serverTrust", nothing_held as usize),
            ("distinguishedNames", nothing_held as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", decode as usize),
        ],
    );
}

/// Stores a copy of an `NSString` property.
fn set_text(this: Id, key: &'static str, value: Id) {
    let copied = match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    };
    property_set_copy(this, key, value, copied);
}

fn stored(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn text(this: Id, key: &'static str) -> Option<String> {
    match stored(this, key) {
        0 => None,
        value => Some(string::get(value)),
    }
}

fn fill(this: Id, host: Id, port: isize, realm: Id, method: Id) -> Id {
    set_text(this, HOST, host);
    set_text(this, REALM, realm);
    match method {
        0 => set_text(this, METHOD, string::make(DEFAULT_METHOD)),
        method => set_text(this, METHOD, method),
    }
    property_set(this, PORT, port as u64);
    this
}

extern "C" fn init_with_host(this: Id, _: Sel, host: Id, port: isize, protocol: Id, realm: Id, method: Id) -> Id {
    set_text(this, PROTOCOL, protocol);
    fill(this, host, port, realm, method)
}

extern "C" fn init_with_proxy(this: Id, _: Sel, host: Id, port: isize, kind: Id, realm: Id, method: Id) -> Id {
    set_text(this, PROXY_TYPE, kind);
    fill(this, host, port, realm, method)
}

extern "C" fn host(this: Id, _: Sel) -> Id {
    stored(this, HOST)
}

extern "C" fn port(this: Id, _: Sel) -> isize {
    property_get(this, PORT).unwrap_or(0) as isize
}

extern "C" fn protocol(this: Id, _: Sel) -> Id {
    stored(this, PROTOCOL)
}

extern "C" fn proxy_type(this: Id, _: Sel) -> Id {
    stored(this, PROXY_TYPE)
}

extern "C" fn realm(this: Id, _: Sel) -> Id {
    stored(this, REALM)
}

extern "C" fn method(this: Id, _: Sel) -> Id {
    stored(this, METHOD)
}

extern "C" fn is_proxy(this: Id, _: Sel) -> bool {
    stored(this, PROXY_TYPE) != 0
}

/// True over HTTPS, and for digest authentication, which never sends the password itself.
extern "C" fn receives_securely(this: Id, _: Sel) -> bool {
    let secure = |key| text(this, key).is_some_and(|value| value.eq_ignore_ascii_case(HTTPS));
    secure(PROTOCOL) || secure(PROXY_TYPE) || text(this, METHOD).as_deref() == Some(DIGEST_METHOD)
}

/// Server trust and client-certificate names only come with a live TLS challenge.
extern "C" fn nothing_held(_: Id, _: Sel) -> Id {
    0
}

fn identity(this: Id) -> ([Option<String>; 5], isize) {
    (TEXTS.map(|(key, _)| text(this, key)), port(this, 0))
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    let class = runtime::class_named("NSURLProtectionSpace");
    other != 0 && runtime::send(other, "isKindOfClass:", &[class]) & 0xFF != 0 && identity(this) == identity(other)
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let (texts, port) = identity(this);
    texts
        .into_iter()
        .flatten()
        .flat_map(String::into_bytes)
        .fold(port as usize, |hash, byte| hash.wrapping_mul(31) ^ usize::from(byte))
}

/// Protection spaces never change, so a copy is the same object.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn supports_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    for (key, archive_key) in TEXTS {
        let value = stored(this, key);
        if value != 0 {
            runtime::send(coder, "encodeObject:forKey:", &[value, string::make(archive_key)]);
        }
    }
    let port = port(this, 0) as usize;
    runtime::send(coder, "encodeInteger:forKey:", &[port, string::make(PORT_ARCHIVE_KEY)]);
}

extern "C" fn decode(this: Id, _: Sel, coder: Id) -> Id {
    for (key, archive_key) in TEXTS {
        let value = runtime::send(coder, "decodeObjectForKey:", &[string::make(archive_key)]);
        set_text(this, key, value);
    }
    let port = runtime::send(coder, "decodeIntegerForKey:", &[string::make(PORT_ARCHIVE_KEY)]);
    property_set(this, PORT, port as u64);
    this
}
