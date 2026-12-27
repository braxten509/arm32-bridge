//! Shared TLS cipher suite identifiers and OpenSSL/JSSE name mappings.
//!
//! Used by `super::openssl`, `super::android`, `crate::apple::core_data::security::secure_transport`,
//! and `crate::apple::core_data::security::protocol_options` to translate between Apple's 16-bit
//! IANA TLS cipher suite numbers and backend cipher suite names.
//!
//! Uses only the Rust standard library.
//!
//! Main parts, in order: TLS 1.3 and TLS 1.2 cipher suite tables, default supported suite list,
//! and lookup helpers between 16-bit IDs and OpenSSL/JSSE names.

/// One TLS cipher suite entry mapping IANA 16-bit ID to OpenSSL and Java JSSE names.
pub struct CipherSuiteInfo {
    pub code: u16,
    pub is_tls13: bool,
    pub openssl_name: &'static str,
    pub java_name: &'static str,
}

/// Standard modern TLS 1.3 and TLS 1.2 cipher suites supported by both OpenSSL 3 and Android JSSE.
pub const CIPHER_SUITES: &[CipherSuiteInfo] = &[
    // TLS 1.3 suites (RFC 8446).
    CipherSuiteInfo {
        code: 0x1301,
        is_tls13: true,
        openssl_name: "TLS_AES_128_GCM_SHA256",
        java_name: "TLS_AES_128_GCM_SHA256",
    },
    CipherSuiteInfo {
        code: 0x1302,
        is_tls13: true,
        openssl_name: "TLS_AES_256_GCM_SHA384",
        java_name: "TLS_AES_256_GCM_SHA384",
    },
    CipherSuiteInfo {
        code: 0x1303,
        is_tls13: true,
        openssl_name: "TLS_CHACHA20_POLY1305_SHA256",
        java_name: "TLS_CHACHA20_POLY1305_SHA256",
    },
    // TLS 1.2 ECDHE AEAD suites (Apple ATS / Modern).
    CipherSuiteInfo {
        code: 0xC02B,
        is_tls13: false,
        openssl_name: "ECDHE-ECDSA-AES128-GCM-SHA256",
        java_name: "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256",
    },
    CipherSuiteInfo {
        code: 0xC02C,
        is_tls13: false,
        openssl_name: "ECDHE-ECDSA-AES256-GCM-SHA384",
        java_name: "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384",
    },
    CipherSuiteInfo {
        code: 0xCCA9,
        is_tls13: false,
        openssl_name: "ECDHE-ECDSA-CHACHA20-POLY1305",
        java_name: "TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256",
    },
    CipherSuiteInfo {
        code: 0xC02F,
        is_tls13: false,
        openssl_name: "ECDHE-RSA-AES128-GCM-SHA256",
        java_name: "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256",
    },
    CipherSuiteInfo {
        code: 0xC030,
        is_tls13: false,
        openssl_name: "ECDHE-RSA-AES256-GCM-SHA384",
        java_name: "TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384",
    },
    CipherSuiteInfo {
        code: 0xCCA8,
        is_tls13: false,
        openssl_name: "ECDHE-RSA-CHACHA20-POLY1305",
        java_name: "TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256",
    },
    // TLS 1.2 ECDHE CBC suites (compatibility).
    CipherSuiteInfo {
        code: 0xC023,
        is_tls13: false,
        openssl_name: "ECDHE-ECDSA-AES128-SHA256",
        java_name: "TLS_ECDHE_ECDSA_WITH_AES_128_CBC_SHA256",
    },
    CipherSuiteInfo {
        code: 0xC024,
        is_tls13: false,
        openssl_name: "ECDHE-ECDSA-AES256-SHA384",
        java_name: "TLS_ECDHE_ECDSA_WITH_AES_256_CBC_SHA384",
    },
    CipherSuiteInfo {
        code: 0xC027,
        is_tls13: false,
        openssl_name: "ECDHE-RSA-AES128-SHA256",
        java_name: "TLS_ECDHE_RSA_WITH_AES_128_CBC_SHA256",
    },
    CipherSuiteInfo {
        code: 0xC028,
        is_tls13: false,
        openssl_name: "ECDHE-RSA-AES256-SHA384",
        java_name: "TLS_ECDHE_RSA_WITH_AES_256_CBC_SHA384",
    },
    CipherSuiteInfo {
        code: 0xC009,
        is_tls13: false,
        openssl_name: "ECDHE-ECDSA-AES128-SHA",
        java_name: "TLS_ECDHE_ECDSA_WITH_AES_128_CBC_SHA",
    },
    CipherSuiteInfo {
        code: 0xC00A,
        is_tls13: false,
        openssl_name: "ECDHE-ECDSA-AES256-SHA",
        java_name: "TLS_ECDHE_ECDSA_WITH_AES_256_CBC_SHA",
    },
    CipherSuiteInfo {
        code: 0xC013,
        is_tls13: false,
        openssl_name: "ECDHE-RSA-AES128-SHA",
        java_name: "TLS_ECDHE_RSA_WITH_AES_128_CBC_SHA",
    },
    CipherSuiteInfo {
        code: 0xC014,
        is_tls13: false,
        openssl_name: "ECDHE-RSA-AES256-SHA",
        java_name: "TLS_ECDHE_RSA_WITH_AES_256_CBC_SHA",
    },
    // RSA key exchange compatibility suites.
    CipherSuiteInfo {
        code: 0x009C,
        is_tls13: false,
        openssl_name: "AES128-GCM-SHA256",
        java_name: "TLS_RSA_WITH_AES_128_GCM_SHA256",
    },
    CipherSuiteInfo {
        code: 0x009D,
        is_tls13: false,
        openssl_name: "AES256-GCM-SHA384",
        java_name: "TLS_RSA_WITH_AES_256_GCM_SHA384",
    },
    CipherSuiteInfo {
        code: 0x003C,
        is_tls13: false,
        openssl_name: "AES128-SHA256",
        java_name: "TLS_RSA_WITH_AES_128_CBC_SHA256",
    },
    CipherSuiteInfo {
        code: 0x003D,
        is_tls13: false,
        openssl_name: "AES256-SHA256",
        java_name: "TLS_RSA_WITH_AES_256_CBC_SHA256",
    },
    CipherSuiteInfo {
        code: 0x002F,
        is_tls13: false,
        openssl_name: "AES128-SHA",
        java_name: "TLS_RSA_WITH_AES_128_CBC_SHA",
    },
    CipherSuiteInfo {
        code: 0x0035,
        is_tls13: false,
        openssl_name: "AES256-SHA",
        java_name: "TLS_RSA_WITH_AES_256_CBC_SHA",
    },
];

/// Returns all supported 16-bit IANA TLS cipher suite codes.
pub fn supported_codes() -> Vec<u16> {
    CIPHER_SUITES.iter().map(|suite| suite.code).collect()
}

/// Returns the suite codes belonging to one Apple `tls_ciphersuite_group_t` value.
pub fn codes_for_group(group: u16) -> Vec<u16> {
    match group {
        // tls_ciphersuite_group_default (0) / tls_ciphersuite_group_ats (2)
        0 | 2 => vec![0x1301, 0x1302, 0x1303, 0xC02B, 0xC02C, 0xCCA9, 0xC02F, 0xC030, 0xCCA8],
        // tls_ciphersuite_group_compatibility (1) / tls_ciphersuite_group_ats_compatibility (3)
        1 | 3 => vec![
            0x1301, 0x1302, 0x1303, 0xC02B, 0xC02C, 0xCCA9, 0xC02F, 0xC030, 0xCCA8, 0xC023, 0xC024, 0xC027, 0xC028,
            0xC009, 0xC00A, 0xC013, 0xC014, 0x009C, 0x009D, 0x002F, 0x0035,
        ],
        // tls_ciphersuite_group_legacy (4)
        4 => supported_codes(),
        _ => Vec::new(),
    }
}

/// Splits a list of IANA 16-bit cipher codes into OpenSSL TLS 1.3 and TLS <=1.2 colon-separated strings.
#[cfg(not(target_os = "android"))]
pub fn openssl_cipher_lists(codes: &[u16]) -> (String, String) {
    let mut tls13_names = Vec::new();
    let mut tls12_names = Vec::new();
    for &code in codes {
        if let Some(info) = CIPHER_SUITES.iter().find(|suite| suite.code == code) {
            if info.is_tls13 {
                if !tls13_names.contains(&info.openssl_name) {
                    tls13_names.push(info.openssl_name);
                }
            } else if !tls12_names.contains(&info.openssl_name) {
                tls12_names.push(info.openssl_name);
            }
        }
    }
    (tls13_names.join(":"), tls12_names.join(":"))
}

/// Maps a list of IANA 16-bit cipher codes to Android JSSE cipher suite names.
#[cfg(target_os = "android")]
pub fn java_cipher_names(codes: &[u16]) -> Vec<&'static str> {
    let mut names = Vec::new();
    for &code in codes {
        if let Some(info) = CIPHER_SUITES.iter().find(|suite| suite.code == code) {
            if !names.contains(&info.java_name) {
                names.push(info.java_name);
            }
        }
    }
    names
}

/// Maps a Java JSSE cipher suite name back to its IANA 16-bit cipher code.
#[cfg(target_os = "android")]
pub fn code_from_java_name(name: &str) -> u16 {
    CIPHER_SUITES
        .iter()
        .find(|suite| suite.java_name == name)
        .map_or(0, |suite| suite.code)
}
