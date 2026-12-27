//! Android JNI backend for `SecureChannel` and `SecTrust` backed by `IosTlsChannel`/`IosTlsVerify`.
//!
//! Used by `super::SecureChannel` and `super::verify_certificate_chain` on Android
//! (`cfg(target_os = "android")`). Serializes settings, byte-in/byte-out TLS steps, and PKIX
//! chain verification across `IosGameActivity.tlsChannelCall` with strict JNI exception handling.
//!
//! Uses `super::{cipher_suites, ChannelError, ChannelMetadata, ChannelSettings, HandshakeOutcome,
//! ReadOutcome, TrustPolicyRequest, TrustVerifyOutcome, TrustVerifyRequest}`,
//! `crate::loader::android::current_java_environment`, and `jni_sys`.
//!
//! Main parts, in order: wire action/status constants, `AndroidChannel` methods, `SecTrust` chain
//! verification, binary envelope encoders/decoders, and exception-checked JNI call helpers.

use std::collections::VecDeque;

use jni_sys::*;

use super::cipher_suites;
use super::{
    ChannelError, ChannelMetadata, ChannelSettings, HandshakeOutcome, ReadOutcome, TrustPolicyRequest,
    TrustVerifyOutcome, TrustVerifyRequest, TLS_VERSION_1_0, TLS_VERSION_1_1, TLS_VERSION_1_2, TLS_VERSION_1_3,
    VERIFY_FAILURE_UNTRUSTED_ROOT,
};
use crate::loader::android::current_java_environment;

const ACTION_FEED_AND_HANDSHAKE: jint = 1;
const ACTION_WRITE_PLAIN: jint = 2;
const ACTION_READ_PLAIN: jint = 3;
const ACTION_CLOSE: jint = 4;
const ACTION_METADATA: jint = 5;
const ACTION_DESTROY: jint = 6;
const ACTION_GENERATE_RSA: jint = 7;
const ACTION_VERIFY_CHAIN: jint = 8;
const ACTION_APPROVE_PEER: jint = 9;

const POLICY_BASIC_X509: u8 = 0;
const POLICY_SSL_SERVER: u8 = 1;
const POLICY_SSL_CLIENT: u8 = 2;
const POLICY_REVOCATION: u8 = 3;

const STATUS_OK: u8 = 0;
const STATUS_NEEDS_INPUT: u8 = 1;
const STATUS_NEEDS_OUTPUT: u8 = 2;
const STATUS_EOF: u8 = 3;
const STATUS_WOULD_BLOCK: u8 = 4;
const STATUS_VERIFY_PEER: u8 = 5;
const STATUS_ERROR_BAD_CONFIG: u8 = 10;
const STATUS_ERROR_CERT_EXPIRED: u8 = 11;
const STATUS_ERROR_CERT_NOT_YET_VALID: u8 = 12;
const STATUS_ERROR_HOSTNAME_MISMATCH: u8 = 13;
const STATUS_ERROR_UNKNOWN_ROOT: u8 = 14;
const STATUS_ERROR_CERT_CHAIN: u8 = 15;
const STATUS_ERROR_HANDSHAKE: u8 = 16;
const STATUS_ERROR_PROTOCOL: u8 = 17;
const STATUS_ERROR_WEAK_KEY: u8 = 18;
const STATUS_ERROR_REVOKED: u8 = 19;

/// Android `SSLEngine` session identified by its Kotlin-side handle.
pub(super) struct AndroidChannel {
    handle: jlong,
    outgoing_encrypted: Vec<u8>,
    buffered_plain: VecDeque<u8>,
    requested_server_name: Option<String>,
}

impl Drop for AndroidChannel {
    fn drop(&mut self) {
        if self.handle != 0 {
            let _ = call_tls_step(self.handle, ACTION_DESTROY, &[]);
            self.handle = 0;
        }
    }
}

impl AndroidChannel {
    pub(super) fn new(settings: &ChannelSettings) -> Result<Self, ChannelError> {
        if !settings.is_server
            && settings.verify_peer
            && !settings.defer_peer_verification
            && settings.verify_hostname
            && settings.server_name.as_deref().is_none_or(str::is_empty)
        {
            return Err(ChannelError::HostNameMismatch);
        }
        let encoded = encode_settings(settings);
        let handle = call_tls_create(&encoded)?;
        if handle == 0 {
            return Err(ChannelError::BadConfiguration);
        }
        Ok(Self {
            handle,
            outgoing_encrypted: Vec::new(),
            buffered_plain: VecDeque::new(),
            requested_server_name: settings.server_name.clone(),
        })
    }

    pub(super) fn feed_encrypted(&mut self, bytes: &[u8]) -> Result<usize, ChannelError> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let reply = call_tls_step(self.handle, ACTION_FEED_AND_HANDSHAKE, bytes)?;
        let (status, encrypted, plain) = decode_step_reply(&reply)?;
        self.outgoing_encrypted.extend_from_slice(&encrypted);
        self.buffered_plain.extend(plain);
        if status >= STATUS_ERROR_BAD_CONFIG {
            return Err(map_status_error(status));
        }
        Ok(bytes.len())
    }

    pub(super) fn take_encrypted(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.outgoing_encrypted)
    }

    pub(super) fn has_pending_encrypted(&self) -> bool {
        !self.outgoing_encrypted.is_empty()
    }

    pub(super) fn handshake(&mut self) -> Result<HandshakeOutcome, ChannelError> {
        let reply = call_tls_step(self.handle, ACTION_FEED_AND_HANDSHAKE, &[])?;
        let (status, encrypted, plain) = decode_step_reply(&reply)?;
        self.outgoing_encrypted.extend_from_slice(&encrypted);
        self.buffered_plain.extend(plain);
        match status {
            STATUS_OK => Ok(HandshakeOutcome::Complete),
            STATUS_VERIFY_PEER => Ok(HandshakeOutcome::VerifyPeer),
            STATUS_NEEDS_OUTPUT => Ok(HandshakeOutcome::NeedsOutput),
            STATUS_NEEDS_INPUT => {
                if !self.outgoing_encrypted.is_empty() {
                    Ok(HandshakeOutcome::NeedsOutput)
                } else {
                    Ok(HandshakeOutcome::NeedsInput)
                }
            }
            STATUS_EOF => Err(ChannelError::ClosedGraceful),
            other => Err(map_status_error(other)),
        }
    }

    pub(super) fn approve_peer(&mut self, trusted: bool) -> Result<(), ChannelError> {
        let flag = [u8::from(trusted)];
        let reply = call_tls_step(self.handle, ACTION_APPROVE_PEER, &flag)?;
        let (status, encrypted, plain) = decode_step_reply(&reply)?;
        self.outgoing_encrypted.extend_from_slice(&encrypted);
        self.buffered_plain.extend(plain);
        if status >= STATUS_ERROR_BAD_CONFIG {
            return Err(map_status_error(status));
        }
        Ok(())
    }

    pub(super) fn read_plain(&mut self, output: &mut [u8]) -> Result<ReadOutcome, ChannelError> {
        if !self.buffered_plain.is_empty() {
            return Ok(ReadOutcome::Data(drain_plain(&mut self.buffered_plain, output)));
        }
        let reply = call_tls_step(self.handle, ACTION_READ_PLAIN, &[])?;
        let (status, encrypted, plain) = decode_step_reply(&reply)?;
        self.outgoing_encrypted.extend_from_slice(&encrypted);
        self.buffered_plain.extend(plain);
        if !self.buffered_plain.is_empty() {
            return Ok(ReadOutcome::Data(drain_plain(&mut self.buffered_plain, output)));
        }
        match status {
            STATUS_OK | STATUS_WOULD_BLOCK | STATUS_NEEDS_INPUT | STATUS_NEEDS_OUTPUT => Ok(ReadOutcome::WouldBlock),
            STATUS_EOF => Ok(ReadOutcome::EndOfStream),
            other => Err(map_status_error(other)),
        }
    }

    pub(super) fn write_plain(&mut self, input: &[u8]) -> Result<usize, ChannelError> {
        if input.is_empty() {
            return Ok(0);
        }
        let reply = call_tls_step(self.handle, ACTION_WRITE_PLAIN, input)?;
        let (status, encrypted, consumed_bytes) = decode_step_reply(&reply)?;
        self.outgoing_encrypted.extend_from_slice(&encrypted);
        let consumed = if consumed_bytes.len() >= 4 {
            u32::from_be_bytes([
                consumed_bytes[0],
                consumed_bytes[1],
                consumed_bytes[2],
                consumed_bytes[3],
            ]) as usize
        } else {
            0
        };
        match status {
            STATUS_OK => Ok(consumed.min(input.len())),
            STATUS_WOULD_BLOCK => Ok(0),
            STATUS_EOF => Err(ChannelError::ClosedGraceful),
            other => Err(map_status_error(other)),
        }
    }

    pub(super) fn buffered_plain_bytes(&self) -> usize {
        self.buffered_plain.len()
    }

    pub(super) fn close(&mut self) -> Result<(), ChannelError> {
        if let Ok(reply) = call_tls_step(self.handle, ACTION_CLOSE, &[]) {
            if let Ok((_, encrypted, _)) = decode_step_reply(&reply) {
                self.outgoing_encrypted.extend_from_slice(&encrypted);
            }
        }
        Ok(())
    }

    pub(super) fn metadata(&self) -> ChannelMetadata {
        let Ok(reply) = call_tls_step(self.handle, ACTION_METADATA, &[]) else {
            return ChannelMetadata {
                server_name: self.requested_server_name.clone(),
                ..ChannelMetadata::default()
            };
        };
        decode_metadata(&reply, self.requested_server_name.clone()).unwrap_or_else(|| ChannelMetadata {
            server_name: self.requested_server_name.clone(),
            ..ChannelMetadata::default()
        })
    }

    pub(super) fn peer_certificates_der(&self) -> Vec<Vec<u8>> {
        self.metadata().peer_certificates_der
    }
}

/// Evaluates an X.509 chain on Android through `IosTlsVerify` (`PKIX CertPathValidator`).
pub(super) fn verify_certificate_chain(request: &TrustVerifyRequest<'_>) -> TrustVerifyOutcome {
    let mut payload = Vec::new();
    write_u32(&mut payload, request.certificates_der.len() as u32);
    for der in request.certificates_der {
        write_bytes(&mut payload, der);
    }
    write_u32(&mut payload, request.policies.len() as u32);
    for policy in request.policies {
        match policy {
            TrustPolicyRequest::BasicX509 => {
                payload.push(POLICY_BASIC_X509);
                write_bytes(&mut payload, &[]);
                payload.extend_from_slice(&0u64.to_be_bytes());
            }
            TrustPolicyRequest::Ssl { server, hostname } => {
                payload.push(if *server { POLICY_SSL_SERVER } else { POLICY_SSL_CLIENT });
                write_bytes(&mut payload, hostname.as_deref().unwrap_or("").as_bytes());
                payload.extend_from_slice(&0u64.to_be_bytes());
            }
            TrustPolicyRequest::Revocation { flags } => {
                payload.push(POLICY_REVOCATION);
                write_bytes(&mut payload, &[]);
                payload.extend_from_slice(&(*flags as u64).to_be_bytes());
            }
        }
    }
    if let Some(anchors) = request.custom_anchors_der {
        payload.push(1);
        write_u32(&mut payload, anchors.len() as u32);
        for der in anchors {
            write_bytes(&mut payload, der);
        }
    } else {
        payload.push(0);
    }
    payload.push(u8::from(request.anchor_certificates_only));
    if let Some(unix) = request.verify_date_unix {
        payload.push(1);
        payload.extend_from_slice(&unix.to_be_bytes());
    } else {
        payload.push(0);
    }
    write_u32(&mut payload, request.ocsp_responses_der.len() as u32);
    for response in request.ocsp_responses_der {
        write_bytes(&mut payload, response);
    }

    let Ok(reply) = call_tls_step(0, ACTION_VERIFY_CHAIN, &payload) else {
        return TrustVerifyOutcome {
            failure_flags: VERIFY_FAILURE_UNTRUSTED_ROOT,
            fatal: true,
            verified_chain_der: Vec::new(),
        };
    };
    decode_verify_outcome(&reply).unwrap_or(TrustVerifyOutcome {
        failure_flags: VERIFY_FAILURE_UNTRUSTED_ROOT,
        fatal: true,
        verified_chain_der: Vec::new(),
    })
}

fn decode_verify_outcome(bytes: &[u8]) -> Option<TrustVerifyOutcome> {
    let mut cursor = 0usize;
    let failure_flags = read_u32(bytes, &mut cursor)?;
    let fatal_byte = *bytes.get(cursor)?;
    cursor += 1;
    let count = read_u32(bytes, &mut cursor)? as usize;
    let mut verified_chain_der = Vec::with_capacity(count.min(32));
    for _ in 0..count {
        verified_chain_der.push(read_chunk(bytes, &mut cursor)?);
    }
    Some(TrustVerifyOutcome {
        failure_flags,
        fatal: fatal_byte != 0,
        verified_chain_der,
    })
}

fn drain_plain(queue: &mut VecDeque<u8>, output: &mut [u8]) -> usize {
    let count = queue.len().min(output.len());
    for slot in output.iter_mut().take(count) {
        *slot = queue.pop_front().unwrap_or(0);
    }
    count
}

fn encode_settings(settings: &ChannelSettings) -> Vec<u8> {
    let mut bytes = Vec::new();
    let flags = u8::from(settings.is_server)
        | (u8::from(settings.verify_peer) << 1)
        | (u8::from(settings.verify_hostname) << 2)
        | (u8::from(settings.defer_peer_verification) << 3)
        | (u8::from(settings.request_client_certificate) << 4)
        | (u8::from(settings.require_client_certificate) << 5)
        | (u8::from(settings.allow_any_root) << 6);
    bytes.push(flags);
    bytes.extend_from_slice(&settings.min_protocol.unwrap_or(0).to_be_bytes());
    bytes.extend_from_slice(&settings.max_protocol.unwrap_or(0).to_be_bytes());
    write_bytes(&mut bytes, settings.server_name.as_deref().unwrap_or("").as_bytes());

    write_u32(&mut bytes, settings.alpn_protocols.len() as u32);
    for protocol in &settings.alpn_protocols {
        write_bytes(&mut bytes, protocol.as_bytes());
    }

    let java_ciphers = cipher_suites::java_cipher_names(&settings.cipher_suites);
    write_u32(&mut bytes, java_ciphers.len() as u32);
    for cipher in java_ciphers {
        write_bytes(&mut bytes, cipher.as_bytes());
    }

    if let Some(anchors) = &settings.custom_anchors_der {
        bytes.push(1);
        write_u32(&mut bytes, anchors.len() as u32);
        for der in anchors {
            write_bytes(&mut bytes, der);
        }
    } else {
        bytes.push(0);
    }

    if let Some(identity) = &settings.local_identity {
        bytes.push(1);
        write_u32(&mut bytes, identity.certificate_chain_der.len() as u32);
        for der in &identity.certificate_chain_der {
            write_bytes(&mut bytes, der);
        }
        write_bytes(&mut bytes, &identity.private_key_der);
    } else {
        bytes.push(0);
    }
    bytes
}

fn write_u32(target: &mut Vec<u8>, value: u32) {
    target.extend_from_slice(&value.to_be_bytes());
}

fn write_bytes(target: &mut Vec<u8>, slice: &[u8]) {
    write_u32(target, slice.len() as u32);
    target.extend_from_slice(slice);
}

fn decode_step_reply(bytes: &[u8]) -> Result<(u8, Vec<u8>, Vec<u8>), ChannelError> {
    if bytes.is_empty() {
        return Err(ChannelError::Internal);
    }
    let status = bytes[0];
    let mut cursor = 1usize;
    let encrypted = read_chunk(bytes, &mut cursor).unwrap_or_default();
    let plain = read_chunk(bytes, &mut cursor).unwrap_or_default();
    Ok((status, encrypted, plain))
}

fn decode_metadata(bytes: &[u8], fallback_server_name: Option<String>) -> Option<ChannelMetadata> {
    let mut cursor = 0usize;
    let protocol_text = String::from_utf8(read_chunk(bytes, &mut cursor)?).ok()?;
    let cipher_text = String::from_utf8(read_chunk(bytes, &mut cursor)?).ok()?;
    let alpn_text = String::from_utf8(read_chunk(bytes, &mut cursor)?).ok()?;
    let chain_count = read_u32(bytes, &mut cursor)? as usize;
    let mut certificates = Vec::with_capacity(chain_count.min(32));
    for _ in 0..chain_count {
        certificates.push(read_chunk(bytes, &mut cursor)?);
    }
    let protocol_version = match protocol_text.as_str() {
        "TLSv1" => TLS_VERSION_1_0,
        "TLSv1.1" => TLS_VERSION_1_1,
        "TLSv1.2" => TLS_VERSION_1_2,
        "TLSv1.3" => TLS_VERSION_1_3,
        _ => 0,
    };
    let cipher_suite = cipher_suites::code_from_java_name(&cipher_text);
    let negotiated_alpn = (!alpn_text.is_empty()).then_some(alpn_text);
    Some(ChannelMetadata {
        protocol_version,
        cipher_suite,
        negotiated_alpn,
        peer_certificates_der: certificates,
        server_name: fallback_server_name,
        early_data_accepted: false,
        session_resumed: false,
    })
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Option<u32> {
    let end = cursor.checked_add(4)?;
    let word = u32::from_be_bytes(bytes.get(*cursor..end)?.try_into().ok()?);
    *cursor = end;
    Some(word)
}

fn read_chunk(bytes: &[u8], cursor: &mut usize) -> Option<Vec<u8>> {
    let length = read_u32(bytes, cursor)? as usize;
    let end = cursor.checked_add(length)?;
    let slice = bytes.get(*cursor..end)?;
    *cursor = end;
    Some(slice.to_vec())
}

fn map_status_error(status: u8) -> ChannelError {
    match status {
        STATUS_ERROR_BAD_CONFIG => ChannelError::BadConfiguration,
        STATUS_ERROR_CERT_EXPIRED => ChannelError::CertificateExpired,
        STATUS_ERROR_CERT_NOT_YET_VALID => ChannelError::CertificateNotYetValid,
        STATUS_ERROR_HOSTNAME_MISMATCH => ChannelError::HostNameMismatch,
        STATUS_ERROR_UNKNOWN_ROOT => ChannelError::UntrustedRoot,
        STATUS_ERROR_CERT_CHAIN => ChannelError::CertificateChainInvalid,
        STATUS_ERROR_HANDSHAKE => ChannelError::PeerHandshakeFailure,
        STATUS_ERROR_WEAK_KEY => ChannelError::WeakKey,
        STATUS_ERROR_REVOKED => ChannelError::PeerCertificateRevoked,
        STATUS_ERROR_PROTOCOL => ChannelError::Protocol,
        _ => ChannelError::Internal,
    }
}

fn call_tls_create(encoded_settings: &[u8]) -> Result<jlong, ChannelError> {
    let reply = call_tls_step(0, 0, encoded_settings)?;
    if reply.len() < 8 {
        return Err(ChannelError::BadConfiguration);
    }
    Ok(i64::from_be_bytes([
        reply[0], reply[1], reply[2], reply[3], reply[4], reply[5], reply[6], reply[7],
    ]))
}

fn call_tls_step(handle: jlong, action: jint, input: &[u8]) -> Result<Vec<u8>, ChannelError> {
    let total_length = 12usize.checked_add(input.len()).ok_or(ChannelError::BadConfiguration)?;
    if total_length > jsize::MAX as usize {
        return Err(ChannelError::BadConfiguration);
    }
    let mut request = Vec::with_capacity(total_length);
    request.extend_from_slice(&handle.to_be_bytes());
    request.extend_from_slice(&action.to_be_bytes());
    request.extend_from_slice(input);
    unsafe {
        let (environment, activity) = current_java_environment().ok_or(ChannelError::LibraryUnavailable)?;
        let functions = &**environment;
        let class = (functions.GetObjectClass.unwrap())(environment, activity);
        if clear_if_exception(environment) || class.is_null() {
            if !class.is_null() {
                (functions.DeleteLocalRef.unwrap())(environment, class);
            }
            return Err(ChannelError::LibraryUnavailable);
        }
        let method =
            (functions.GetMethodID.unwrap())(environment, class, c"tlsChannelCall".as_ptr(), c"([B)[B".as_ptr());
        (functions.DeleteLocalRef.unwrap())(environment, class);
        if clear_if_exception(environment) || method.is_null() {
            return Err(ChannelError::LibraryUnavailable);
        }
        let java_request = make_java_byte_array(environment, &request)?;
        let arguments = [jvalue { l: java_request }];
        let result_object = (functions.CallObjectMethodA.unwrap())(environment, activity, method, arguments.as_ptr());
        (functions.DeleteLocalRef.unwrap())(environment, java_request);
        if clear_if_exception(environment) {
            if !result_object.is_null() {
                (functions.DeleteLocalRef.unwrap())(environment, result_object);
            }
            return Err(ChannelError::Protocol);
        }
        if result_object.is_null() {
            return Err(ChannelError::Internal);
        }
        let byte_array = result_object as jbyteArray;
        let raw_length = (functions.GetArrayLength.unwrap())(environment, byte_array);
        if clear_if_exception(environment) || raw_length < 0 {
            (functions.DeleteLocalRef.unwrap())(environment, result_object);
            return Err(ChannelError::Internal);
        }
        let length = raw_length as usize;
        let mut bytes = vec![0u8; length];
        if length > 0 {
            (functions.GetByteArrayRegion.unwrap())(
                environment,
                byte_array,
                0,
                raw_length,
                bytes.as_mut_ptr() as *mut jbyte,
            );
            if clear_if_exception(environment) {
                (functions.DeleteLocalRef.unwrap())(environment, result_object);
                return Err(ChannelError::Internal);
            }
        }
        (functions.DeleteLocalRef.unwrap())(environment, result_object);
        Ok(bytes)
    }
}

unsafe fn clear_if_exception(environment: *mut JNIEnv) -> bool {
    let functions = &**environment;
    if (functions.ExceptionCheck.unwrap())(environment) != 0 {
        (functions.ExceptionClear.unwrap())(environment);
        true
    } else {
        false
    }
}

unsafe fn make_java_byte_array(environment: *mut JNIEnv, bytes: &[u8]) -> Result<jobject, ChannelError> {
    if bytes.len() > jsize::MAX as usize {
        return Err(ChannelError::BadConfiguration);
    }
    let functions = &**environment;
    let array = (functions.NewByteArray.unwrap())(environment, bytes.len() as jsize);
    if clear_if_exception(environment) || array.is_null() {
        if !array.is_null() {
            (functions.DeleteLocalRef.unwrap())(environment, array as jobject);
        }
        return Err(ChannelError::Internal);
    }
    if !bytes.is_empty() {
        (functions.SetByteArrayRegion.unwrap())(
            environment,
            array,
            0,
            bytes.len() as jsize,
            bytes.as_ptr() as *const jbyte,
        );
        if clear_if_exception(environment) {
            (functions.DeleteLocalRef.unwrap())(environment, array as jobject);
            return Err(ChannelError::Internal);
        }
    }
    Ok(array as jobject)
}

/// Generates an RSA private key on Android via Java `KeyPairGenerator` and returns PKCS#8 DER.
pub(super) fn generate_rsa_private_key_der(bits: usize) -> Option<Vec<u8>> {
    let bits_bytes = (bits as u32).to_be_bytes();
    let reply = call_tls_step(0, ACTION_GENERATE_RSA, &bits_bytes).ok()?;
    let (status, der, _) = decode_step_reply(&reply).ok()?;
    (status == STATUS_OK && !der.is_empty()).then_some(der)
}
