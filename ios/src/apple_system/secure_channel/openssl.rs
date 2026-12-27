//! OpenSSL 3 memory-BIO TLS session driver for `SecureChannel` on PC builds.
//!
//! Used by `super::SecureChannel` when `not(target_os = "android")`. Drives handshakes,
//! encryption, decryption, deferred peer approval, shutdown, and metadata extraction over
//! in-memory BIO pairs configured by `super::openssl_setup`.
//!
//! Uses `super::{openssl_api, openssl_setup, ChannelError, ChannelMetadata, ChannelSettings,
//! HandshakeOutcome, ReadOutcome}`.
//!
//! Main parts, in order: `OpenSslChannel` struct and `Drop`, session creation, handshake and
//! I/O methods, metadata/certificate inspection, and structured failure classification.

use std::ffi::{c_int, c_uchar, c_uint, c_void, CStr};

use super::openssl_api::{
    load_openssl, map_ssl_queue_error, map_verify_error, OpenSslApi, BIO_CTRL_PENDING, SSL_ERROR_NONE,
    SSL_ERROR_WANT_READ, SSL_ERROR_WANT_RETRY_VERIFY, SSL_ERROR_WANT_WRITE, SSL_ERROR_ZERO_RETURN,
    TLSEXT_NAMETYPE_HOST_NAME, X509_VERIFY_OK,
};
use super::openssl_setup::{
    configure_context, configure_session, encode_x509_der, validate_settings, ServerAlpnContext, VerifyDecision,
    VerifyGate,
};
use super::{ChannelError, ChannelMetadata, ChannelSettings, HandshakeOutcome, ReadOutcome};

/// One OpenSSL 3 TLS session driven over in-memory BIO pairs.
pub(super) struct OpenSslChannel {
    api: &'static OpenSslApi,
    ssl_context: *mut c_void,
    ssl_handle: *mut c_void,
    read_bio: *mut c_void,
    write_bio: *mut c_void,
    is_server: bool,
    requested_server_name: Option<String>,
    verify_gate: Box<VerifyGate>,
    _alpn_context: Option<Box<ServerAlpnContext>>,
}

// SAFETY: Each `OpenSslChannel` owns its private `SSL_CTX`, `SSL`, `VerifyGate`, and BIOs exclusively.
unsafe impl Send for OpenSslChannel {}

impl Drop for OpenSslChannel {
    fn drop(&mut self) {
        unsafe {
            if !self.ssl_handle.is_null() {
                (self.api.ssl_free)(self.ssl_handle);
                self.ssl_handle = std::ptr::null_mut();
            }
            if !self.ssl_context.is_null() {
                (self.api.ssl_ctx_free)(self.ssl_context);
                self.ssl_context = std::ptr::null_mut();
            }
        }
    }
}

impl OpenSslChannel {
    /// Constructs and configures an OpenSSL 3 TLS session from `settings`.
    pub(super) fn new(settings: &ChannelSettings) -> Result<Self, ChannelError> {
        let api = load_openssl().ok_or(ChannelError::LibraryUnavailable)?;
        validate_settings(settings)?;
        unsafe { (api.err_clear_error)() };

        let method = unsafe {
            if settings.is_server {
                (api.tls_server_method)()
            } else {
                (api.tls_client_method)()
            }
        };
        if method.is_null() {
            return Err(ChannelError::Internal);
        }
        let ssl_context = unsafe { (api.ssl_ctx_new)(method) };
        if ssl_context.is_null() {
            return Err(ChannelError::Internal);
        }

        let mut verify_gate = Box::new(VerifyGate {
            api,
            ssl_ex_data_index: unsafe { (api.ssl_get_ex_data_x509_store_ctx_idx)() },
            defer_peer_verification: settings.defer_peer_verification,
            verify_peer: settings.verify_peer,
            allow_any_root: settings.allow_any_root,
            decision: VerifyDecision::Pending,
            captured_chain_der: Vec::new(),
        });
        let mut alpn_context = None;
        if let Err(error) = configure_context(api, ssl_context, settings, &mut verify_gate, &mut alpn_context) {
            unsafe { (api.ssl_ctx_free)(ssl_context) };
            return Err(error);
        }

        let ssl_handle = unsafe { (api.ssl_new)(ssl_context) };
        if ssl_handle.is_null() {
            unsafe { (api.ssl_ctx_free)(ssl_context) };
            return Err(ChannelError::Internal);
        }

        let read_bio = unsafe { (api.bio_new)((api.bio_s_mem)()) };
        let write_bio = unsafe { (api.bio_new)((api.bio_s_mem)()) };
        if read_bio.is_null() || write_bio.is_null() {
            unsafe {
                if !read_bio.is_null() {
                    let _ = (api.bio_free)(read_bio);
                }
                if !write_bio.is_null() {
                    let _ = (api.bio_free)(write_bio);
                }
                (api.ssl_free)(ssl_handle);
                (api.ssl_ctx_free)(ssl_context);
            }
            return Err(ChannelError::Internal);
        }
        unsafe { (api.ssl_set_bio)(ssl_handle, read_bio, write_bio) };

        let channel = Self {
            api,
            ssl_context,
            ssl_handle,
            read_bio,
            write_bio,
            is_server: settings.is_server,
            requested_server_name: settings.server_name.clone(),
            verify_gate,
            _alpn_context: alpn_context,
        };
        configure_session(channel.api, channel.ssl_handle, settings)?;
        // OpenSSL starts no handshake before it knows which side this is.
        unsafe {
            if settings.is_server {
                (api.ssl_set_accept_state)(channel.ssl_handle);
            } else {
                (api.ssl_set_connect_state)(channel.ssl_handle);
            }
        }
        Ok(channel)
    }

    pub(super) fn feed_encrypted(&mut self, bytes: &[u8]) -> Result<usize, ChannelError> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let chunk_length = bytes.len().min(c_int::MAX as usize) as c_int;
        let written = unsafe { (self.api.bio_write)(self.read_bio, bytes.as_ptr().cast(), chunk_length) };
        if written <= 0 {
            return Err(ChannelError::Internal);
        }
        Ok(written as usize)
    }

    pub(super) fn take_encrypted(&mut self) -> Vec<u8> {
        let pending = unsafe { (self.api.bio_ctrl)(self.write_bio, BIO_CTRL_PENDING, 0, std::ptr::null_mut()) };
        if pending <= 0 {
            return Vec::new();
        }
        let mut output = vec![0u8; pending as usize];
        let read_count = unsafe { (self.api.bio_read)(self.write_bio, output.as_mut_ptr().cast(), pending as c_int) };
        if read_count <= 0 {
            return Vec::new();
        }
        output.truncate(read_count as usize);
        output
    }

    pub(super) fn has_pending_encrypted(&self) -> bool {
        unsafe { (self.api.bio_ctrl)(self.write_bio, BIO_CTRL_PENDING, 0, std::ptr::null_mut()) > 0 }
    }

    pub(super) fn handshake(&mut self) -> Result<HandshakeOutcome, ChannelError> {
        unsafe { (self.api.err_clear_error)() };
        let result = unsafe { (self.api.ssl_do_handshake)(self.ssl_handle) };
        if result == 1 {
            // Whoever wished to judge the server itself must have approved it.
            let is_judged = matches!(self.verify_gate.decision, VerifyDecision::Approved);
            if self.verify_gate.defer_peer_verification && !self.is_server && !is_judged {
                return Err(ChannelError::CertificateChainInvalid);
            }
            return Ok(HandshakeOutcome::Complete);
        }
        let ssl_error = unsafe { (self.api.ssl_get_error)(self.ssl_handle, result) };
        match ssl_error {
            SSL_ERROR_WANT_RETRY_VERIFY => Ok(HandshakeOutcome::VerifyPeer),
            SSL_ERROR_WANT_READ => {
                if self.has_pending_encrypted() {
                    Ok(HandshakeOutcome::NeedsOutput)
                } else {
                    Ok(HandshakeOutcome::NeedsInput)
                }
            }
            SSL_ERROR_WANT_WRITE => Ok(HandshakeOutcome::NeedsOutput),
            SSL_ERROR_ZERO_RETURN => Err(ChannelError::ClosedGraceful),
            _ => Err(self.classify_failure()),
        }
    }

    pub(super) fn approve_peer(&mut self, trusted: bool) -> Result<(), ChannelError> {
        self.verify_gate.decision = if trusted {
            VerifyDecision::Approved
        } else {
            VerifyDecision::Rejected
        };
        if !trusted {
            unsafe {
                (self.api.err_clear_error)();
                let _ = (self.api.ssl_do_handshake)(self.ssl_handle);
            }
        }
        Ok(())
    }

    pub(super) fn read_plain(&mut self, output: &mut [u8]) -> Result<ReadOutcome, ChannelError> {
        if output.is_empty() {
            return Ok(ReadOutcome::Data(0));
        }
        unsafe { (self.api.err_clear_error)() };
        let want = output.len().min(c_int::MAX as usize) as c_int;
        let result = unsafe { (self.api.ssl_read)(self.ssl_handle, output.as_mut_ptr().cast(), want) };
        if result > 0 {
            return Ok(ReadOutcome::Data(result as usize));
        }
        let ssl_error = unsafe { (self.api.ssl_get_error)(self.ssl_handle, result) };
        match ssl_error {
            SSL_ERROR_WANT_READ | SSL_ERROR_WANT_WRITE => Ok(ReadOutcome::WouldBlock),
            SSL_ERROR_ZERO_RETURN | SSL_ERROR_NONE => Ok(ReadOutcome::EndOfStream),
            _ => Err(self.classify_failure()),
        }
    }

    pub(super) fn write_plain(&mut self, input: &[u8]) -> Result<usize, ChannelError> {
        if input.is_empty() {
            return Ok(0);
        }
        unsafe { (self.api.err_clear_error)() };
        let length = input.len().min(c_int::MAX as usize) as c_int;
        let result = unsafe { (self.api.ssl_write)(self.ssl_handle, input.as_ptr().cast(), length) };
        if result > 0 {
            return Ok(result as usize);
        }
        let ssl_error = unsafe { (self.api.ssl_get_error)(self.ssl_handle, result) };
        match ssl_error {
            SSL_ERROR_WANT_READ | SSL_ERROR_WANT_WRITE => Ok(0),
            SSL_ERROR_ZERO_RETURN => Err(ChannelError::ClosedGraceful),
            _ => Err(self.classify_failure()),
        }
    }

    pub(super) fn buffered_plain_bytes(&self) -> usize {
        unsafe { (self.api.ssl_pending)(self.ssl_handle) }.max(0) as usize
    }

    pub(super) fn close(&mut self) -> Result<(), ChannelError> {
        unsafe {
            (self.api.err_clear_error)();
            let _ = (self.api.ssl_shutdown)(self.ssl_handle);
        }
        Ok(())
    }

    pub(super) fn metadata(&self) -> ChannelMetadata {
        let protocol_version = unsafe { (self.api.ssl_version)(self.ssl_handle) }.max(0) as u16;
        let cipher_suite = unsafe {
            let cipher = (self.api.ssl_get_current_cipher)(self.ssl_handle);
            if cipher.is_null() {
                0
            } else {
                (self.api.ssl_cipher_get_protocol_id)(cipher)
            }
        };
        let negotiated_alpn = unsafe {
            let mut pointer: *const c_uchar = std::ptr::null();
            let mut length: c_uint = 0;
            (self.api.ssl_get0_alpn_selected)(self.ssl_handle, &mut pointer, &mut length);
            if !pointer.is_null() && length > 0 {
                let bytes = std::slice::from_raw_parts(pointer, length as usize);
                String::from_utf8(bytes.to_vec()).ok()
            } else {
                None
            }
        };
        let server_name = unsafe {
            let pointer = (self.api.ssl_get_servername)(self.ssl_handle, TLSEXT_NAMETYPE_HOST_NAME as c_int);
            if !pointer.is_null() {
                CStr::from_ptr(pointer).to_str().ok().map(String::from)
            } else {
                self.requested_server_name.clone()
            }
        };
        let session_resumed = unsafe { (self.api.ssl_session_reused)(self.ssl_handle) != 0 };
        ChannelMetadata {
            protocol_version,
            cipher_suite,
            negotiated_alpn,
            peer_certificates_der: self.peer_certificates_der(),
            server_name,
            early_data_accepted: false,
            session_resumed,
        }
    }

    pub(super) fn peer_certificates_der(&self) -> Vec<Vec<u8>> {
        if !self.verify_gate.captured_chain_der.is_empty() {
            return self.verify_gate.captured_chain_der.clone();
        }
        let mut certificates = Vec::new();
        let leaf = unsafe { (self.api.ssl_get1_peer_certificate)(self.ssl_handle) };
        let leaf_der = if !leaf.is_null() {
            let der = encode_x509_der(self.api, leaf);
            unsafe { (self.api.x509_free)(leaf) };
            der
        } else {
            None
        };
        if let Some(der) = leaf_der.clone() {
            certificates.push(der);
        }
        let chain = unsafe { (self.api.ssl_get_peer_cert_chain)(self.ssl_handle) };
        if !chain.is_null() {
            let count = unsafe { (self.api.openssl_sk_num)(chain) };
            for index in 0..count {
                let item = unsafe { (self.api.openssl_sk_value)(chain, index) };
                if item.is_null() {
                    continue;
                }
                if let Some(der) = encode_x509_der(self.api, item) {
                    if index == 0 && leaf_der.as_deref() == Some(der.as_slice()) {
                        continue;
                    }
                    certificates.push(der);
                }
            }
        }
        certificates
    }

    fn classify_failure(&self) -> ChannelError {
        let verify_result = unsafe { (self.api.ssl_get_verify_result)(self.ssl_handle) };
        if verify_result != X509_VERIFY_OK {
            return map_verify_error(verify_result);
        }
        let packed = unsafe { (self.api.err_peek_last_error)() };
        crate::log!("secure connection: the handshake or a transfer failed, OpenSSL error {packed:#x}");
        if let Some(mapped) = map_ssl_queue_error(packed) {
            return mapped;
        }
        if self.is_server {
            ChannelError::PeerHandshakeFailure
        } else {
            ChannelError::Protocol
        }
    }
}
