//! `CFNetwork` string/integer constants, `CFStreamError`, and shared client-context helpers.
//!
//! Used by `super::register` and sibling `CFNetwork` modules (`cfnetwork`, `http_message`,
//! `http_authentication`, `network_host`, `network_services`), plus `iphone_32bit::apple` for
//! `CFStreamError` marshaling. Uses `crate::apple::core_data::string`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: shared error/status constants, `CFStreamError` and `ClientContext` C
//! structs with retain/release helpers, the exact iOS 6.1 string constant table, integer error
//! domain constants, and `register`.

use std::sync::Arc;

use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

/// `kCFStreamErrorDomainSSL`.
pub(super) const ERROR_DOMAIN_SSL: i32 = 3;
/// `kCFStreamErrorDomainHTTP`.
pub(super) const ERROR_DOMAIN_HTTP: i32 = 4;
/// `kCFStreamErrorDomainSOCKS`.
pub(super) const ERROR_DOMAIN_SOCKS: i32 = 5;
/// `kCFStreamErrorDomainFTP`.
pub(super) const ERROR_DOMAIN_FTP: i32 = 6;
/// `kCFStreamErrorDomainWinSock`.
pub(super) const ERROR_DOMAIN_WINSOCK: isize = 7;
/// `kCFStreamErrorDomainNetServices`.
pub(super) const ERROR_DOMAIN_NET_SERVICES: i32 = 10;
/// `kCFStreamErrorDomainMach`.
pub(super) const ERROR_DOMAIN_MACH: i32 = 11;
/// `kCFStreamErrorDomainNetDB`.
pub(super) const ERROR_DOMAIN_NET_DB: i32 = 12;
/// `kCFStreamErrorDomainSystemConfiguration`.
pub(super) const ERROR_DOMAIN_SYSTEM_CONFIGURATION: i32 = 13;

/// `kCFStreamErrorHTTPAuthenticationTypeUnsupported`.
pub(super) const AUTH_ERROR_UNSUPPORTED: i32 = -1000;
/// `kCFStreamErrorHTTPAuthenticationBadUserName`.
pub(super) const AUTH_ERROR_BAD_USERNAME: i32 = -1001;
/// `kCFStreamErrorHTTPAuthenticationBadPassword`.
pub(super) const AUTH_ERROR_BAD_PASSWORD: i32 = -1002;

/// `CFNetDiagnosticStatusValues`.
pub(super) const DIAGNOSTIC_NO_ERROR: isize = 0;
pub(super) const DIAGNOSTIC_ERROR: isize = -66560;
pub(super) const DIAGNOSTIC_CONNECTION_UP: isize = -66559;
pub(super) const DIAGNOSTIC_CONNECTION_DOWN: isize = -66557;

/// `CFNetServicesError` codes.
pub(super) const NET_SERVICE_ERROR_COLLISION: i32 = -72001;
pub(super) const NET_SERVICE_ERROR_NOT_FOUND: i32 = -72002;
pub(super) const NET_SERVICE_ERROR_BAD_ARGUMENT: i32 = -72004;

/// Apple `CFStreamError` (`{ CFIndex domain; SInt32 error; }`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CFStreamError {
    pub domain: isize,
    pub error: i32,
}

impl CFStreamError {
    /// Zeroed no-error value.
    pub const NONE: Self = Self { domain: 0, error: 0 };

    /// Creates a `CFStreamError` for the given domain and code.
    pub const fn new(domain: isize, error: i32) -> Self {
        Self { domain, error }
    }
}

/// Writes `value` to `out_error` when `out_error` is non-null.
pub(super) fn write_stream_error(out_error: *mut CFStreamError, value: CFStreamError) {
    if !out_error.is_null() {
        unsafe { *out_error = value };
    }
}

/// Shared layout of `CFStreamClientContext`, `CFHostClientContext`, and `CFNetServiceClientContext`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct ClientContext {
    pub(super) version: isize,
    pub(super) info: usize,
    pub(super) retain: Option<extern "C" fn(usize) -> usize>,
    pub(super) release: Option<extern "C" fn(usize)>,
    pub(super) copy_description: Option<extern "C" fn(usize) -> Id>,
}

struct ClientContextInner {
    info: usize,
    release: Option<extern "C" fn(usize)>,
}

impl Drop for ClientContextInner {
    fn drop(&mut self) {
        if let Some(release_callback) = self.release {
            if self.info != 0 {
                release_callback(self.info);
            }
        }
    }
}

/// Reference-counted client context keeping `info` alive across queued asynchronous callbacks.
#[derive(Clone, Default)]
pub(super) struct OwnedClientContext {
    inner: Option<Arc<ClientContextInner>>,
}

impl OwnedClientContext {
    /// Retains `context.info` through `context.retain` if provided.
    ///
    /// Callers must invoke this without holding internal state locks because `retain` is guest code.
    pub(super) fn from_pointer(context: *const ClientContext) -> Self {
        if context.is_null() {
            return Self::default();
        }
        let raw = unsafe { *context };
        let retained_info = match raw.retain {
            Some(retain_callback) if raw.info != 0 => retain_callback(raw.info),
            _ => raw.info,
        };
        Self {
            inner: Some(Arc::new(ClientContextInner {
                info: retained_info,
                release: raw.release,
            })),
        }
    }

    /// Returns the retained client info pointer (or `0` when no context is attached).
    pub(super) fn info(&self) -> usize {
        self.inner.as_ref().map_or(0, |entry| entry.info)
    }

    /// Drops this handle outside any internal state lock so `release` runs unlocked if last owner.
    pub(super) fn release_now(self) {
        drop(self);
    }
}

/// Exact iOS 6.1 `CFStringRef` constants exported by `CFNetwork.framework`.
const STRING_CONSTANTS: &[(&str, &str)] = &[
    // CFNetworkErrors.h
    ("kCFDNSServiceFailureKey", "kCFDNSServiceFailureKey"),
    ("kCFErrorDomainCFNetwork", "kCFErrorDomainCFNetwork"),
    ("kCFErrorDomainWinSock", "kCFErrorDomainWinSock"),
    ("kCFFTPStatusCodeKey", "kCFFTPStatusCodeKey"),
    ("kCFGetAddrInfoFailureKey", "kCFGetAddrInfoFailureKey"),
    ("kCFSOCKSNegotiationMethodKey", "kCFSOCKSNegotiationMethodKey"),
    ("kCFSOCKSStatusCodeKey", "kCFSOCKSStatusCodeKey"),
    ("kCFSOCKSVersionKey", "kCFSOCKSVersionKey"),
    ("kCFURLErrorFailingURLErrorKey", "NSErrorFailingURLKey"),
    ("kCFURLErrorFailingURLStringErrorKey", "NSErrorFailingURLStringKey"),
    // CFFTPStream.h
    ("kCFFTPResourceGroup", "kCFFTPResourceGroup"),
    ("kCFFTPResourceLink", "kCFFTPResourceLink"),
    ("kCFFTPResourceModDate", "kCFFTPResourceModDate"),
    ("kCFFTPResourceMode", "kCFFTPResourceMode"),
    ("kCFFTPResourceName", "kCFFTPResourceName"),
    ("kCFFTPResourceOwner", "kCFFTPResourceOwner"),
    ("kCFFTPResourceSize", "kCFFTPResourceSize"),
    ("kCFFTPResourceType", "kCFFTPResourceType"),
    (
        "kCFStreamPropertyFTPAttemptPersistentConnection",
        "kCFStreamPropertyFTPAttemptPersistentConnection",
    ),
    (
        "kCFStreamPropertyFTPFetchResourceInfo",
        "kCFStreamPropertyFTPFetchResourceInfo",
    ),
    (
        "kCFStreamPropertyFTPFileTransferOffset",
        "kCFStreamPropertyFTPFileTransferOffset",
    ),
    ("kCFStreamPropertyFTPPassword", "kCFStreamPropertyFTPPassword"),
    ("kCFStreamPropertyFTPProxy", "kCFStreamPropertyFTPProxy"),
    ("kCFStreamPropertyFTPProxyHost", "FTPProxy"),
    ("kCFStreamPropertyFTPProxyPassword", "kCFStreamPropertyFTPProxyPassword"),
    ("kCFStreamPropertyFTPProxyPort", "FTPPort"),
    ("kCFStreamPropertyFTPProxyUser", "kCFStreamPropertyFTPProxyUser"),
    ("kCFStreamPropertyFTPResourceSize", "kCFStreamPropertyFTPResourceSize"),
    (
        "kCFStreamPropertyFTPUsePassiveMode",
        "kCFStreamPropertyFTPUsePassiveMode",
    ),
    ("kCFStreamPropertyFTPUserName", "kCFStreamPropertyFTPUserName"),
    // CFHTTPAuthentication.h
    (
        "kCFHTTPAuthenticationAccountDomain",
        "kCFHTTPAuthenticationAccountDomain",
    ),
    ("kCFHTTPAuthenticationPassword", "kCFHTTPAuthenticationPassword"),
    ("kCFHTTPAuthenticationUsername", "kCFHTTPAuthenticationUsername"),
    // CFHTTPMessage.h
    ("kCFHTTPAuthenticationSchemeBasic", "Basic"),
    ("kCFHTTPAuthenticationSchemeDigest", "Digest"),
    ("kCFHTTPAuthenticationSchemeKerberos", "Kerberos"),
    ("kCFHTTPAuthenticationSchemeNTLM", "NTLM"),
    ("kCFHTTPAuthenticationSchemeNegotiate", "Negotiate"),
    ("kCFHTTPAuthenticationSchemeNegotiate2", "Nego2"),
    ("kCFHTTPAuthenticationSchemeXMobileMeAuthToken", "X-MobileMe-AuthToken"),
    ("kCFHTTPVersion1_0", "HTTP/1.0"),
    ("kCFHTTPVersion1_1", "HTTP/1.1"),
    // CFHTTPStream.h
    (
        "kCFStreamPropertyHTTPAttemptPersistentConnection",
        "kCFStreamPropertyHTTPAttemptPersistentConnection",
    ),
    ("kCFStreamPropertyHTTPFinalRequest", "kCFStreamPropertyHTTPFinalRequest"),
    ("kCFStreamPropertyHTTPFinalURL", "kCFStreamPropertyHTTPFinalURL"),
    ("kCFStreamPropertyHTTPProxy", "kCFStreamPropertyHTTPProxy"),
    ("kCFStreamPropertyHTTPProxyHost", "HTTPProxy"),
    ("kCFStreamPropertyHTTPProxyPort", "HTTPPort"),
    (
        "kCFStreamPropertyHTTPRequestBytesWrittenCount",
        "kCFStreamPropertyHTTPRequestBytesWrittenCount",
    ),
    (
        "kCFStreamPropertyHTTPResponseHeader",
        "kCFStreamPropertyHTTPResponseHeader",
    ),
    ("kCFStreamPropertyHTTPSProxyHost", "HTTPSProxy"),
    ("kCFStreamPropertyHTTPSProxyPort", "HTTPSPort"),
    (
        "kCFStreamPropertyHTTPShouldAutoredirect",
        "kCFStreamPropertyHTTPShouldAutoredirect",
    ),
    // CFProxySupport.h
    ("kCFNetworkProxiesExceptionsList", "ExceptionsList"),
    ("kCFNetworkProxiesExcludeSimpleHostnames", "ExcludeSimpleHostnames"),
    ("kCFNetworkProxiesFTPEnable", "FTPEnable"),
    ("kCFNetworkProxiesFTPPassive", "FTPPassive"),
    ("kCFNetworkProxiesFTPPort", "FTPPort"),
    ("kCFNetworkProxiesFTPProxy", "FTPProxy"),
    ("kCFNetworkProxiesGopherEnable", "GopherEnable"),
    ("kCFNetworkProxiesGopherPort", "GopherPort"),
    ("kCFNetworkProxiesGopherProxy", "GopherProxy"),
    ("kCFNetworkProxiesHTTPEnable", "HTTPEnable"),
    ("kCFNetworkProxiesHTTPPort", "HTTPPort"),
    ("kCFNetworkProxiesHTTPProxy", "HTTPProxy"),
    ("kCFNetworkProxiesHTTPSEnable", "HTTPSEnable"),
    ("kCFNetworkProxiesHTTPSPort", "HTTPSPort"),
    ("kCFNetworkProxiesHTTPSProxy", "HTTPSProxy"),
    ("kCFNetworkProxiesProxyAutoConfigEnable", "ProxyAutoConfigEnable"),
    (
        "kCFNetworkProxiesProxyAutoConfigJavaScript",
        "ProxyAutoConfigJavaScript",
    ),
    ("kCFNetworkProxiesProxyAutoConfigURLString", "ProxyAutoConfigURLString"),
    ("kCFNetworkProxiesProxyAutoDiscoveryEnable", "ProxyAutoDiscoveryEnable"),
    ("kCFNetworkProxiesRTSPEnable", "RTSPEnable"),
    ("kCFNetworkProxiesRTSPPort", "RTSPPort"),
    ("kCFNetworkProxiesRTSPProxy", "RTSPProxy"),
    ("kCFNetworkProxiesSOCKSEnable", "SOCKSEnable"),
    ("kCFNetworkProxiesSOCKSPort", "SOCKSPort"),
    ("kCFNetworkProxiesSOCKSProxy", "SOCKSProxy"),
    (
        "kCFProxyAutoConfigurationHTTPResponseKey",
        "kCFProxyAutoConfigurationHTTPResponseKey",
    ),
    (
        "kCFProxyAutoConfigurationJavaScriptKey",
        "kCFProxyAutoConfigurationJavaScriptKey",
    ),
    ("kCFProxyAutoConfigurationURLKey", "kCFProxyAutoConfigurationURLKey"),
    ("kCFProxyHostNameKey", "kCFProxyHostNameKey"),
    ("kCFProxyPasswordKey", "kCFProxyPasswordKey"),
    ("kCFProxyPortNumberKey", "kCFProxyPortNumberKey"),
    (
        "kCFProxyTypeAutoConfigurationJavaScript",
        "kCFProxyTypeAutoConfigurationJavaScript",
    ),
    ("kCFProxyTypeAutoConfigurationURL", "kCFProxyTypeAutoConfigurationURL"),
    ("kCFProxyTypeFTP", "kCFProxyTypeFTP"),
    ("kCFProxyTypeHTTP", "kCFProxyTypeHTTP"),
    ("kCFProxyTypeHTTPS", "kCFProxyTypeHTTPS"),
    ("kCFProxyTypeKey", "kCFProxyTypeKey"),
    ("kCFProxyTypeNone", "kCFProxyTypeNone"),
    ("kCFProxyTypeSOCKS", "kCFProxyTypeSOCKS"),
    ("kCFProxyUsernameKey", "kCFProxyUsernameKey"),
    // CFSocketStream.h
    ("kCFStreamNetworkServiceType", "kCFStreamNetworkServiceType"),
    (
        "kCFStreamNetworkServiceTypeBackground",
        "kCFStreamNetworkServiceTypeBackground",
    ),
    ("kCFStreamNetworkServiceTypeVideo", "kCFStreamNetworkServiceTypeVideo"),
    ("kCFStreamNetworkServiceTypeVoIP", "kCFStreamNetworkServiceTypeVoIP"),
    ("kCFStreamNetworkServiceTypeVoice", "kCFStreamNetworkServiceTypeVoice"),
    (
        "kCFStreamPropertyConnectionIsCellular",
        "kCFStreamPropertyConnectionIsCellular",
    ),
    ("kCFStreamPropertyNoCellular", "kCFStreamPropertyNoCellular"),
    ("kCFStreamPropertyProxyLocalBypass", "ExcludeSimpleHostnames"),
    ("kCFStreamPropertySOCKSPassword", "kCFStreamPropertySOCKSPassword"),
    ("kCFStreamPropertySOCKSProxy", "kCFStreamPropertySOCKSProxy"),
    ("kCFStreamPropertySOCKSProxyHost", "SOCKSProxy"),
    ("kCFStreamPropertySOCKSProxyPort", "SOCKSPort"),
    ("kCFStreamPropertySOCKSUser", "kCFStreamPropertySOCKSUser"),
    ("kCFStreamPropertySOCKSVersion", "kCFStreamPropertySOCKSVersion"),
    ("kCFStreamPropertySSLContext", "kCFStreamPropertySSLContext"),
    (
        "kCFStreamPropertySSLPeerCertificates",
        "kCFStreamPropertySSLPeerCertificates",
    ),
    ("kCFStreamPropertySSLPeerTrust", "kCFStreamPropertySSLPeerTrust"),
    ("kCFStreamPropertySSLSettings", "kCFStreamPropertySSLSettings"),
    (
        "kCFStreamPropertyShouldCloseNativeSocket",
        "kCFStreamPropertyShouldCloseNativeSocket",
    ),
    ("kCFStreamPropertySocketRemoteHost", "kCFStreamPropertySocketRemoteHost"),
    (
        "kCFStreamPropertySocketRemoteNetService",
        "kCFStreamPropertySocketRemoteNetService",
    ),
    (
        "kCFStreamPropertySocketSecurityLevel",
        "kCFStreamPropertySocketSecurityLevel",
    ),
    ("kCFStreamSSLAllowsAnyRoot", "kCFStreamSSLAllowsAnyRoot"),
    (
        "kCFStreamSSLAllowsExpiredCertificates",
        "kCFStreamSSLAllowsExpiredCertificates",
    ),
    ("kCFStreamSSLAllowsExpiredRoots", "kCFStreamSSLAllowsExpiredRoots"),
    ("kCFStreamSSLCertificates", "kCFStreamSSLCertificates"),
    ("kCFStreamSSLIsServer", "kCFStreamSSLIsServer"),
    ("kCFStreamSSLLevel", "kCFStreamSSLLevel"),
    ("kCFStreamSSLPeerName", "kCFStreamSSLPeerName"),
    (
        "kCFStreamSSLValidatesCertificateChain",
        "kCFStreamSSLValidatesCertificateChain",
    ),
    ("kCFStreamSocketSOCKSVersion4", "kCFStreamSocketSOCKSVersion4"),
    ("kCFStreamSocketSOCKSVersion5", "kCFStreamSocketSOCKSVersion5"),
    (
        "kCFStreamSocketSecurityLevelNegotiatedSSL",
        "kCFStreamSocketSecurityLevelNegotiatedSSL",
    ),
    ("kCFStreamSocketSecurityLevelNone", "kCFStreamSocketSecurityLevelNone"),
    ("kCFStreamSocketSecurityLevelSSLv2", "kCFStreamSocketSecurityLevelSSLv2"),
    ("kCFStreamSocketSecurityLevelSSLv3", "kCFStreamSocketSecurityLevelSSLv3"),
    ("kCFStreamSocketSecurityLevelTLSv1", "kCFStreamSocketSecurityLevelTLSv1"),
];

const ERROR_DOMAIN_I32_CONSTANTS: &[(&str, i32)] = &[
    ("kCFStreamErrorDomainSSL", ERROR_DOMAIN_SSL),
    ("kCFStreamErrorDomainHTTP", ERROR_DOMAIN_HTTP),
    ("kCFStreamErrorDomainSOCKS", ERROR_DOMAIN_SOCKS),
    ("kCFStreamErrorDomainFTP", ERROR_DOMAIN_FTP),
    ("kCFStreamErrorDomainNetServices", ERROR_DOMAIN_NET_SERVICES),
    ("kCFStreamErrorDomainMach", ERROR_DOMAIN_MACH),
    ("kCFStreamErrorDomainNetDB", ERROR_DOMAIN_NET_DB),
    (
        "kCFStreamErrorDomainSystemConfiguration",
        ERROR_DOMAIN_SYSTEM_CONFIGURATION,
    ),
];

/// Registers all 139 `CFNetwork` string and integer error-domain constants.
pub(super) fn register(registry: &mut Registry) {
    for &(name, value) in STRING_CONSTANTS {
        registry.data(name, leak(string::make(value)));
    }
    for &(name, value) in ERROR_DOMAIN_I32_CONSTANTS {
        registry.data(name, leak(value));
    }
    registry.data("kCFStreamErrorDomainWinSock", leak(ERROR_DOMAIN_WINSOCK));
}
