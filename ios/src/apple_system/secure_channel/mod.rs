//! Platform-backed byte-in/byte-out TLS engine and X.509 verifier shared across Apple layers.
//!
//! Used by `crate::apple::services::network` (TLS connections, listeners, and `wss` WebSockets),
//! `crate::apple::media::web::socket_stream` (`CFStream`/`NSStream` TLS),
//! `crate::apple::core_data::security::secure_transport` (Secure Transport `SSL*` APIs), and
//! `crate::apple::core_data::security::trust_chain` (`SecTrust` evaluation).
//!
//! Uses `super::openssl` / `super::openssl_verify` on Linux PC builds (`dlopen("libssl.so.3")`)
//! and `super::android` on Android (`javax.net.ssl.SSLEngine` and `CertPathValidator` over JNI).
//! Peer certificate chain and hostname checks are enabled by default on every path.
//!
//! Main parts, in order: protocol version and Apple SSL status constants, TLS configuration and
//! X.509 verification types, `SecureChannel` wrapper, and platform backend dispatch.

pub mod cipher_suites;

#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_os = "android"))]
mod openssl;
#[cfg(not(target_os = "android"))]
mod openssl_api;
#[cfg(not(target_os = "android"))]
mod openssl_setup;
#[cfg(not(target_os = "android"))]
mod openssl_verify;

/// TLS wire protocol versions matching Apple `tls_protocol_version_t`.
pub const TLS_VERSION_1_0: u16 = 0x0301;
pub const TLS_VERSION_1_1: u16 = 0x0302;
pub const TLS_VERSION_1_2: u16 = 0x0303;
pub const TLS_VERSION_1_3: u16 = 0x0304;

/// Apple `OSStatus` error codes from `<Security/SecureTransport.h>`.
pub const ERROR_SSL_PROTOCOL: i32 = -9800;
pub const ERROR_SSL_WOULD_BLOCK: i32 = -9803;
pub const ERROR_SSL_CLOSED_GRACEFUL: i32 = -9805;
pub const ERROR_SSL_CLOSED_ABORT: i32 = -9806;
pub const ERROR_SSL_CERT_CHAIN_INVALID: i32 = -9807;
pub const ERROR_SSL_BAD_CERT: i32 = -9808;
pub const ERROR_SSL_INTERNAL: i32 = -9810;
pub const ERROR_SSL_UNKNOWN_ROOT_CERT: i32 = -9812;
pub const ERROR_SSL_NO_ROOT_CERT: i32 = -9813;
pub const ERROR_SSL_CERT_EXPIRED: i32 = -9814;
pub const ERROR_SSL_CERT_NOT_YET_VALID: i32 = -9815;
pub const ERROR_SSL_PEER_HANDSHAKE_FAIL: i32 = -9824;
pub const ERROR_SSL_PEER_CERT_REVOKED: i32 = -9828;
pub const ERROR_SSL_ILLEGAL_PARAM: i32 = -9830;
pub const ERROR_SSL_PEER_PROTOCOL_VERSION: i32 = -9836;
pub const ERROR_SSL_BAD_CONFIGURATION: i32 = -9839;
pub const ERROR_SSL_SERVER_AUTH_COMPLETED: i32 = -9841;
pub const ERROR_SSL_HOST_NAME_MISMATCH: i32 = -9843;
pub const ERROR_SSL_RECORD_OVERFLOW: i32 = -9847;
pub const ERROR_SEC_UNIMPLEMENTED: i32 = -4;
pub const ERROR_SEC_PARAM: i32 = -50;

/// Bit flags reported by `verify_certificate_chain` for `SecTrust` failure classification.
pub const VERIFY_FAILURE_UNTRUSTED_ROOT: u32 = 1 << 0;
pub const VERIFY_FAILURE_EXPIRED: u32 = 1 << 1;
pub const VERIFY_FAILURE_HOSTNAME_MISMATCH: u32 = 1 << 2;
pub const VERIFY_FAILURE_EXTENDED_USAGE: u32 = 1 << 3;
pub const VERIFY_FAILURE_WEAK_KEY: u32 = 1 << 4;
pub const VERIFY_FAILURE_REVOKED: u32 = 1 << 5;
pub const VERIFY_FAILURE_REVOCATION_INCOMPLETE: u32 = 1 << 6;

/// DER-encoded certificate chain (leaf first) and matching private key for server or client auth.
#[derive(Clone)]
pub struct LocalIdentity {
    pub certificate_chain_der: Vec<Vec<u8>>,
    pub private_key_der: Vec<u8>,
}

/// Settings for creating a `SecureChannel`; peer certificate and hostname checks default to true.
#[derive(Clone)]
pub struct ChannelSettings {
    pub is_server: bool,
    pub server_name: Option<String>,
    pub min_protocol: Option<u16>,
    pub max_protocol: Option<u16>,
    pub alpn_protocols: Vec<String>,
    pub cipher_suites: Vec<u16>,
    pub local_identity: Option<LocalIdentity>,
    pub verify_peer: bool,
    pub verify_hostname: bool,
    pub allow_any_root: bool,
    pub defer_peer_verification: bool,
    pub custom_anchors_der: Option<Vec<Vec<u8>>>,
    pub request_client_certificate: bool,
    pub require_client_certificate: bool,
}

impl Default for ChannelSettings {
    fn default() -> Self {
        Self {
            is_server: false,
            server_name: None,
            min_protocol: Some(TLS_VERSION_1_2),
            max_protocol: Some(TLS_VERSION_1_3),
            alpn_protocols: Vec::new(),
            cipher_suites: Vec::new(),
            local_identity: None,
            verify_peer: true,
            verify_hostname: true,
            allow_any_root: false,
            defer_peer_verification: false,
            custom_anchors_der: None,
            request_client_certificate: false,
            require_client_certificate: false,
        }
    }
}

/// One policy entry passed to the platform X.509 verifier for `SecTrust`.
#[derive(Clone)]
pub enum TrustPolicyRequest {
    BasicX509,
    Ssl { server: bool, hostname: Option<String> },
    Revocation { flags: usize },
}

/// Inputs for `verify_certificate_chain`.
pub struct TrustVerifyRequest<'a> {
    pub certificates_der: &'a [&'a [u8]],
    pub policies: &'a [TrustPolicyRequest],
    pub custom_anchors_der: Option<&'a [&'a [u8]]>,
    pub anchor_certificates_only: bool,
    pub verify_date_unix: Option<i64>,
    pub ocsp_responses_der: &'a [&'a [u8]],
}

/// Output of `verify_certificate_chain`.
#[derive(Default)]
pub struct TrustVerifyOutcome {
    pub failure_flags: u32,
    pub fatal: bool,
    pub verified_chain_der: Vec<Vec<u8>>,
}

/// Progress state returned by `SecureChannel::handshake`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandshakeOutcome {
    Complete,
    NeedsInput,
    NeedsOutput,
    /// Server certificate received before client credentials were sent; caller must call `approve_peer`.
    VerifyPeer,
}

/// Result of attempting to read decrypted application bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOutcome {
    Data(usize),
    WouldBlock,
    /// Clean TLS `close_notify` received from peer.
    EndOfStream,
}

/// Negotiated TLS parameters and peer certificate chain from a completed or verifying handshake.
#[derive(Clone, Default)]
pub struct ChannelMetadata {
    pub protocol_version: u16,
    pub cipher_suite: u16,
    pub negotiated_alpn: Option<String>,
    pub peer_certificates_der: Vec<Vec<u8>>,
    pub server_name: Option<String>,
    pub early_data_accepted: bool,
    pub session_resumed: bool,
}

/// Categorized TLS errors mapped to Apple `OSStatus` codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelError {
    LibraryUnavailable,
    BadConfiguration,
    CertificateChainInvalid,
    CertificateExpired,
    CertificateNotYetValid,
    HostNameMismatch,
    UnknownRootCertificate,
    UntrustedRoot,
    SelfSigned,
    WeakKey,
    InvalidPurpose,
    BadCertificate,
    PeerCertificateRevoked,
    PeerHandshakeFailure,
    RecordOverflow,
    Protocol,
    ClosedGraceful,
    ClosedAbort,
    Internal,
}

impl ChannelError {
    /// Returns the Apple `OSStatus` code used by Network.framework (`kNWErrorDomainTLS`).
    pub fn to_network_os_status(self) -> i32 {
        match self {
            ChannelError::UntrustedRoot | ChannelError::UnknownRootCertificate => ERROR_SSL_NO_ROOT_CERT,
            ChannelError::SelfSigned
            | ChannelError::WeakKey
            | ChannelError::InvalidPurpose
            | ChannelError::BadCertificate
            | ChannelError::CertificateChainInvalid
            | ChannelError::CertificateExpired
            | ChannelError::CertificateNotYetValid
            | ChannelError::HostNameMismatch
            | ChannelError::PeerCertificateRevoked => ERROR_SSL_BAD_CERT,
            ChannelError::RecordOverflow => ERROR_SSL_PEER_PROTOCOL_VERSION,
            other => other.to_os_status(),
        }
    }

    /// Returns the Apple `OSStatus` code used by CFStream and Secure Transport (`SSL*`).
    pub fn to_stream_os_status(self) -> i32 {
        match self {
            ChannelError::CertificateChainInvalid
            | ChannelError::CertificateExpired
            | ChannelError::CertificateNotYetValid
            | ChannelError::HostNameMismatch
            | ChannelError::UnknownRootCertificate
            | ChannelError::UntrustedRoot
            | ChannelError::SelfSigned
            | ChannelError::WeakKey
            | ChannelError::InvalidPurpose
            | ChannelError::BadCertificate
            | ChannelError::PeerCertificateRevoked => ERROR_SSL_CERT_CHAIN_INVALID,
            ChannelError::RecordOverflow => ERROR_SSL_RECORD_OVERFLOW,
            other => other.to_os_status(),
        }
    }

    /// Returns the documented Apple `OSStatus` (`errSSL*` / `errSec*`) code for this failure.
    pub fn to_os_status(self) -> i32 {
        match self {
            ChannelError::LibraryUnavailable => ERROR_SSL_PROTOCOL,
            ChannelError::BadConfiguration => ERROR_SSL_BAD_CONFIGURATION,
            ChannelError::CertificateChainInvalid => ERROR_SSL_CERT_CHAIN_INVALID,
            ChannelError::CertificateExpired => ERROR_SSL_CERT_EXPIRED,
            ChannelError::CertificateNotYetValid => ERROR_SSL_CERT_NOT_YET_VALID,
            ChannelError::HostNameMismatch => ERROR_SSL_HOST_NAME_MISMATCH,
            ChannelError::UnknownRootCertificate => ERROR_SSL_UNKNOWN_ROOT_CERT,
            ChannelError::UntrustedRoot => ERROR_SSL_NO_ROOT_CERT,
            ChannelError::SelfSigned
            | ChannelError::WeakKey
            | ChannelError::InvalidPurpose
            | ChannelError::BadCertificate => ERROR_SSL_BAD_CERT,
            ChannelError::PeerCertificateRevoked => ERROR_SSL_PEER_CERT_REVOKED,
            ChannelError::PeerHandshakeFailure => ERROR_SSL_PEER_HANDSHAKE_FAIL,
            ChannelError::RecordOverflow => ERROR_SSL_RECORD_OVERFLOW,
            ChannelError::Protocol => ERROR_SSL_PROTOCOL,
            ChannelError::ClosedGraceful => ERROR_SSL_CLOSED_GRACEFUL,
            ChannelError::ClosedAbort => ERROR_SSL_CLOSED_ABORT,
            ChannelError::Internal => ERROR_SSL_INTERNAL,
        }
    }
}

/// A single byte-in/byte-out TLS session backed by OpenSSL 3 (PC) or Android `SSLEngine`.
pub struct SecureChannel {
    #[cfg(not(target_os = "android"))]
    inner: openssl::OpenSslChannel,
    #[cfg(target_os = "android")]
    inner: android::AndroidChannel,
    awaiting_verification: bool,
    handshake_complete: bool,
    received_close_notify: bool,
    transport_eof: bool,
    failed: Option<ChannelError>,
    closed: bool,
}

impl SecureChannel {
    /// Creates a new TLS channel with `settings`, failing cleanly if the platform stack is absent.
    pub fn new(settings: ChannelSettings) -> Result<Self, ChannelError> {
        #[cfg(not(target_os = "android"))]
        let inner = openssl::OpenSslChannel::new(&settings)?;
        #[cfg(target_os = "android")]
        let inner = android::AndroidChannel::new(&settings)?;
        Ok(Self {
            inner,
            awaiting_verification: false,
            handshake_complete: false,
            received_close_notify: false,
            transport_eof: false,
            failed: None,
            closed: false,
        })
    }

    /// Feeds encrypted wire bytes received from the peer into the TLS engine.
    pub fn feed_encrypted(&mut self, bytes: &[u8]) -> Result<usize, ChannelError> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        self.inner.feed_encrypted(bytes)
    }

    /// Records that the underlying transport closed (EOF) without sending further encrypted bytes.
    pub fn note_transport_eof(&mut self) {
        self.transport_eof = true;
    }

    /// Takes any pending encrypted wire bytes ready to send to the peer.
    pub fn take_encrypted(&mut self) -> Vec<u8> {
        self.inner.take_encrypted()
    }

    /// Reports whether the TLS engine currently has encrypted wire bytes queued for sending.
    pub fn has_pending_encrypted(&self) -> bool {
        self.inner.has_pending_encrypted()
    }

    /// Advances the TLS handshake state machine.
    pub fn handshake(&mut self) -> Result<HandshakeOutcome, ChannelError> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        if self.handshake_complete {
            return Ok(HandshakeOutcome::Complete);
        }
        if self.awaiting_verification {
            return Ok(HandshakeOutcome::VerifyPeer);
        }
        match self.inner.handshake() {
            Ok(HandshakeOutcome::Complete) => {
                self.handshake_complete = true;
                Ok(HandshakeOutcome::Complete)
            }
            Ok(HandshakeOutcome::VerifyPeer) => {
                self.awaiting_verification = true;
                Ok(HandshakeOutcome::VerifyPeer)
            }
            Ok(HandshakeOutcome::NeedsInput) if self.transport_eof => {
                self.failed = Some(ChannelError::ClosedAbort);
                Err(ChannelError::ClosedAbort)
            }
            Ok(other) => Ok(other),
            Err(error) => {
                self.failed = Some(error);
                Err(error)
            }
        }
    }

    /// Delivers the caller's custom peer-trust decision after `HandshakeOutcome::VerifyPeer`.
    ///
    /// On approval, callers must continue driving `handshake()` until `HandshakeOutcome::Complete`
    /// so client credentials and `Finished` are only sent after approval.
    pub fn approve_peer(&mut self, trusted: bool) -> Result<(), ChannelError> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        if !self.awaiting_verification {
            return Ok(());
        }
        self.awaiting_verification = false;
        if trusted {
            self.inner.approve_peer(true)
        } else {
            let _ = self.inner.approve_peer(false);
            self.failed = Some(ChannelError::BadCertificate);
            Err(ChannelError::BadCertificate)
        }
    }

    /// Reads decrypted plaintext bytes into `output`.
    pub fn read_plain(&mut self, output: &mut [u8]) -> Result<ReadOutcome, ChannelError> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        if !self.handshake_complete {
            return Err(ChannelError::Protocol);
        }
        match self.inner.read_plain(output) {
            Ok(ReadOutcome::Data(count)) => Ok(ReadOutcome::Data(count)),
            Ok(ReadOutcome::EndOfStream) => {
                self.received_close_notify = true;
                self.closed = true;
                Ok(ReadOutcome::EndOfStream)
            }
            Ok(ReadOutcome::WouldBlock) => {
                if self.received_close_notify {
                    Ok(ReadOutcome::EndOfStream)
                } else if self.transport_eof {
                    self.failed = Some(ChannelError::ClosedAbort);
                    Err(ChannelError::ClosedAbort)
                } else {
                    Ok(ReadOutcome::WouldBlock)
                }
            }
            Err(ChannelError::ClosedGraceful) => {
                self.received_close_notify = true;
                self.closed = true;
                Ok(ReadOutcome::EndOfStream)
            }
            Err(error) => {
                self.failed = Some(error);
                Err(error)
            }
        }
    }

    /// Encrypts plaintext bytes from `input` into the outgoing encrypted buffer.
    pub fn write_plain(&mut self, input: &[u8]) -> Result<usize, ChannelError> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        if !self.handshake_complete {
            return Err(ChannelError::Protocol);
        }
        match self.inner.write_plain(input) {
            Ok(written) => Ok(written),
            Err(error) => {
                self.failed = Some(error);
                Err(error)
            }
        }
    }

    /// Returns the number of decrypted bytes buffered and immediately readable.
    pub fn buffered_plain_bytes(&self) -> usize {
        if !self.handshake_complete {
            0
        } else {
            self.inner.buffered_plain_bytes()
        }
    }

    /// Initiates a TLS `close_notify` shutdown and queues the alert in `take_encrypted()`.
    pub fn close(&mut self) -> Result<(), ChannelError> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        self.inner.close()
    }

    /// Returns negotiated protocol version, cipher suite, ALPN, SNI, and peer certificates.
    pub fn metadata(&self) -> ChannelMetadata {
        self.inner.metadata()
    }

    /// Returns any peer certificates captured so far (even if verification failed).
    pub fn peer_certificates_der(&self) -> Vec<Vec<u8>> {
        self.inner.peer_certificates_der()
    }

    /// Reports whether the TLS handshake has completed.
    pub fn is_handshake_complete(&self) -> bool {
        self.handshake_complete
    }

    /// Reports whether the peer sent a clean TLS `close_notify`.
    pub fn received_close_notify(&self) -> bool {
        self.received_close_notify
    }
}

/// Verifies an X.509 certificate chain using the platform's maintained verifier.
pub fn verify_certificate_chain(request: &TrustVerifyRequest<'_>) -> TrustVerifyOutcome {
    #[cfg(not(target_os = "android"))]
    {
        openssl_verify::verify_certificate_chain(request)
    }
    #[cfg(target_os = "android")]
    {
        android::verify_certificate_chain(request)
    }
}

/// Generates an RSA private key using the platform crypto library and returns DER bytes.
pub fn generate_rsa_private_key_der(bits: usize) -> Option<Vec<u8>> {
    #[cfg(not(target_os = "android"))]
    {
        openssl_api::generate_rsa_private_key_der(bits)
    }
    #[cfg(target_os = "android")]
    {
        android::generate_rsa_private_key_der(bits)
    }
}
