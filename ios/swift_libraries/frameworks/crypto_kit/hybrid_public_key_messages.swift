// HPKE's key schedule and the two ends of a conversation (RFC 9180).
//
// Used by games that seal messages to a public key and open them.
// Uses HKDF, the authenticated ciphers and the key protocols.
//
// Main parts, in order: labelled hashing, the shared state, the sender, and the recipient.

import Foundation

/// The hash calls with the labels that keep one use of a secret apart from another.
private struct LabeledHash {
    let hash: HPKE.KDF
    let suite: Data

    init(kem: HPKE.KEM) {
        hash = kem.hash
        suite = Data("KEM".utf8) + twoBytes(kem.identifier)
    }

    init(suite chosen: HPKE.Ciphersuite) {
        hash = chosen.kdf
        suite = Data("HPKE".utf8) + twoBytes(chosen.kem.identifier) + twoBytes(chosen.kdf.identifier)
            + twoBytes(chosen.aead.identifier)
    }

    func extract(salt: Data, label: String, secret: Data) -> SymmetricKey {
        var labeled = Data("HPKE-v1".utf8)
        labeled.append(suite)
        labeled.append(Data(label.utf8))
        labeled.append(secret)
        return hash.extract(salt: salt, secret: labeled)
    }

    func expand(_ key: SymmetricKey, label: String, info: Data, count: Int) -> SymmetricKey {
        var labeled = twoBytes(UInt16(truncatingIfNeeded: count))
        labeled.append(Data("HPKE-v1".utf8))
        labeled.append(suite)
        labeled.append(Data(label.utf8))
        labeled.append(info)
        return hash.expand(key, info: labeled, count: count)
    }

    /// The secret of a Diffie-Hellman exchange, bound to the keys that took part.
    func sharedSecret(agreed: Data, context: Data) -> Data {
        let prk = extract(salt: Data(), label: "eae_prk", secret: agreed)
        let secret = expand(prk, label: "shared_secret", info: context, count: hash.byteCount)
        return secret.withUnsafeBytes { Data($0) }
    }
}

private func twoBytes(_ number: UInt16) -> Data {
    Data([UInt8(number >> 8), UInt8(truncatingIfNeeded: number)])
}

private func bytes(of secret: SharedSecret) -> Data {
    secret.withUnsafeBytes { Data($0) }
}

/// What both ends work out from the shared secret, and how far they have got.
private struct HybridState: Sendable {
    let aead: HPKE.AEAD
    let suite: HPKE.Ciphersuite
    let key: SymmetricKey
    let nonce: [UInt8]
    let exporter: SymmetricKey
    var count: UInt64 = 0

    init(
        _ suite: HPKE.Ciphersuite, secret: Data, info: Data, preshared: SymmetricKey?, identifier: Data?,
        authenticated: Bool
    ) throws {
        let psk = preshared.map { key in key.withUnsafeBytes { Data($0) } } ?? Data()
        let pskIdentifier = identifier ?? Data()
        let shares = preshared != nil
        if shares && (psk.isEmpty || pskIdentifier.isEmpty) {
            throw HPKE.Errors.inconsistentPSKInputs
        }
        let mode: UInt8 = (authenticated ? 2 : 0) + (shares ? 1 : 0)
        let labels = LabeledHash(suite: suite)
        var context = Data([mode])
        for (label, value) in [("psk_id_hash", pskIdentifier), ("info_hash", info)] {
            labels.extract(salt: Data(), label: label, secret: value).withUnsafeBytes { context.append(contentsOf: $0) }
        }
        let root = labels.extract(salt: secret, label: "secret", secret: psk)
        aead = suite.aead
        self.suite = suite
        key = labels.expand(root, label: "key", info: context, count: suite.aead.keyByteCount)
        let base = labels.expand(root, label: "base_nonce", info: context, count: 12)
        nonce = base.withUnsafeBytes { Array($0) }
        exporter = labels.expand(root, label: "exp", info: context, count: suite.kdf.byteCount)
    }

    private func nextNonce() throws -> Data {
        guard aead != .exportOnly else { throw HPKE.Errors.exportOnlyMode }
        guard count < UInt64.max else { throw HPKE.Errors.outOfRangeSequenceNumber }
        var result = nonce
        for place in 0..<8 {
            result[11 - place] ^= UInt8(truncatingIfNeeded: count >> (8 * place))
        }
        return Data(result)
    }

    mutating func seal(_ message: some DataProtocol, authenticating data: some DataProtocol) throws -> Data {
        let next = try nextNonce()
        let cipher: AuthenticatedCipher = aead == .chaChaPoly ? .chaChaPoly : .aesGCM
        let sealed = try cipher.seal(message, key: key, nonce: next, associatedData: Data(data))
        count += 1
        return sealed.ciphertext + sealed.tag
    }

    mutating func open(_ ciphertext: some DataProtocol, authenticating data: some DataProtocol) throws -> Data {
        let next = try nextNonce()
        let sealed = Data(ciphertext)
        guard sealed.count >= 16 else { throw HPKE.Errors.ciphertextTooShort }
        let cipher: AuthenticatedCipher = aead == .chaChaPoly ? .chaChaPoly : .aesGCM
        let message = try cipher.open(
            Data(sealed.dropLast(16)), tag: Data(sealed.suffix(16)), key: key, nonce: next,
            associatedData: Data(data)
        )
        count += 1
        return message
    }

    func export(_ context: some DataProtocol, count: Int) -> SymmetricKey {
        LabeledHash(suite: suite).expand(exporter, label: "sec", info: Data(context), count: count)
    }
}

/// A new secret for a Diffie-Hellman recipient: its bytes and what to send along.
private func encapsulate<Recipient: HPKEDiffieHellmanPublicKey>(
    to recipient: Recipient, kem: HPKE.KEM
) throws -> (secret: Data, sent: Data) {
    let recipientBytes = try recipient.hpkeRepresentation(kem: kem)
    let once = Recipient.EphemeralPrivateKey()
    let agreed = bytes(of: try once.sharedSecretFromKeyAgreement(with: recipient))
    let sent = try once.publicKey.hpkeRepresentation(kem: kem)
    return (LabeledHash(kem: kem).sharedSecret(agreed: agreed, context: sent + recipientBytes), sent)
}

/// The same, with the sender's own key mixed in so the recipient knows who sent it.
private func encapsulate<Sender: HPKEDiffieHellmanPrivateKey>(
    to recipient: Sender.PublicKey, kem: HPKE.KEM, from sender: Sender
) throws -> (secret: Data, sent: Data) {
    let recipientBytes = try recipient.hpkeRepresentation(kem: kem)
    let once = Sender.PublicKey.EphemeralPrivateKey()
    var agreed = bytes(of: try once.sharedSecretFromKeyAgreement(with: recipient))
    agreed.append(bytes(of: try sender.sharedSecretFromKeyAgreement(with: recipient)))
    let sent = try once.publicKey.hpkeRepresentation(kem: kem)
    let context = sent + recipientBytes + (try sender.publicKey.hpkeRepresentation(kem: kem))
    return (LabeledHash(kem: kem).sharedSecret(agreed: agreed, context: context), sent)
}

private func decapsulate<Key: HPKEDiffieHellmanPrivateKey>(
    _ sent: Data, with key: Key, kem: HPKE.KEM, from sender: Key.PublicKey?
) throws -> Data {
    let once = try Key.PublicKey(sent, kem: kem)
    var agreed = bytes(of: try key.sharedSecretFromKeyAgreement(with: once))
    var context = sent + (try key.publicKey.hpkeRepresentation(kem: kem))
    if let sender {
        agreed.append(bytes(of: try key.sharedSecretFromKeyAgreement(with: sender)))
        context.append(try sender.hpkeRepresentation(kem: kem))
    }
    return LabeledHash(kem: kem).sharedSecret(agreed: agreed, context: context)
}

extension HPKE {
    public struct Sender: Sendable {
        public let encapsulatedKey: Data
        private var state: HybridState

        private init(
            _ suite: HPKE.Ciphersuite, secret: Data, sent: Data, info: Data, preshared: SymmetricKey?,
            identifier: Data?, authenticated: Bool
        ) throws {
            encapsulatedKey = sent
            state = try HybridState(
                suite, secret: secret, info: info, preshared: preshared, identifier: identifier,
                authenticated: authenticated
            )
        }

        public func exportSecret<Context: DataProtocol>(context: Context, outputByteCount: Int) throws -> SymmetricKey {
            state.export(context, count: outputByteCount)
        }

        public init<PublicKey: HPKEDiffieHellmanPublicKey>(
            recipientKey: PublicKey, ciphersuite: HPKE.Ciphersuite, info: Data
        ) throws {
            let made = try encapsulate(to: recipientKey, kem: ciphersuite.kem)
            try self.init(
                ciphersuite, secret: made.secret, sent: made.sent, info: info, preshared: nil, identifier: nil,
                authenticated: false
            )
        }

        public init<PublicKey: HPKEKEMPublicKey>(
            recipientKey: PublicKey, ciphersuite: HPKE.Ciphersuite, info: Data
        ) throws {
            _ = try recipientKey.hpkeRepresentation(kem: ciphersuite.kem)
            let made = try recipientKey.encapsulate()
            try self.init(
                ciphersuite, secret: made.sharedSecret.withUnsafeBytes { Data($0) }, sent: made.encapsulated,
                info: info, preshared: nil, identifier: nil, authenticated: false
            )
        }

        public init<PublicKey: HPKEDiffieHellmanPublicKey>(
            recipientKey: PublicKey, ciphersuite: HPKE.Ciphersuite, info: Data, presharedKey psk: SymmetricKey,
            presharedKeyIdentifier pskID: Data
        ) throws {
            let made = try encapsulate(to: recipientKey, kem: ciphersuite.kem)
            try self.init(
                ciphersuite, secret: made.secret, sent: made.sent, info: info, preshared: psk, identifier: pskID,
                authenticated: false
            )
        }

        public init<PrivateKey: HPKEDiffieHellmanPrivateKey>(
            recipientKey: PrivateKey.PublicKey, ciphersuite: HPKE.Ciphersuite, info: Data,
            authenticatedBy authenticationKey: PrivateKey
        ) throws {
            let made = try encapsulate(to: recipientKey, kem: ciphersuite.kem, from: authenticationKey)
            try self.init(
                ciphersuite, secret: made.secret, sent: made.sent, info: info, preshared: nil, identifier: nil,
                authenticated: true
            )
        }

        public init<PrivateKey: HPKEDiffieHellmanPrivateKey>(
            recipientKey: PrivateKey.PublicKey, ciphersuite: HPKE.Ciphersuite, info: Data,
            authenticatedBy authenticationKey: PrivateKey, presharedKey psk: SymmetricKey,
            presharedKeyIdentifier pskID: Data
        ) throws {
            let made = try encapsulate(to: recipientKey, kem: ciphersuite.kem, from: authenticationKey)
            try self.init(
                ciphersuite, secret: made.secret, sent: made.sent, info: info, preshared: psk, identifier: pskID,
                authenticated: true
            )
        }

        public mutating func seal<Message: DataProtocol, Associated: DataProtocol>(
            _ msg: Message, authenticating aad: Associated
        ) throws -> Data {
            try state.seal(msg, authenticating: aad)
        }

        public mutating func seal<Message: DataProtocol>(_ msg: Message) throws -> Data {
            try state.seal(msg, authenticating: Data())
        }
    }

    public struct Recipient: Sendable {
        private var state: HybridState

        private init(
            _ suite: HPKE.Ciphersuite, secret: Data, info: Data, preshared: SymmetricKey?, identifier: Data?,
            authenticated: Bool
        ) throws {
            state = try HybridState(
                suite, secret: secret, info: info, preshared: preshared, identifier: identifier,
                authenticated: authenticated
            )
        }

        public func exportSecret<Context: DataProtocol>(context: Context, outputByteCount: Int) throws -> SymmetricKey {
            state.export(context, count: outputByteCount)
        }

        public init<PrivateKey: HPKEDiffieHellmanPrivateKey>(
            privateKey: PrivateKey, ciphersuite: HPKE.Ciphersuite, info: Data, encapsulatedKey: Data
        ) throws {
            let secret = try decapsulate(encapsulatedKey, with: privateKey, kem: ciphersuite.kem, from: nil)
            try self.init(
                ciphersuite, secret: secret, info: info, preshared: nil, identifier: nil, authenticated: false
            )
        }

        public init<PrivateKey: HPKEKEMPrivateKey>(
            privateKey: PrivateKey, ciphersuite: HPKE.Ciphersuite, info: Data, encapsulatedKey: Data
        ) throws {
            _ = try privateKey.publicKey.hpkeRepresentation(kem: ciphersuite.kem)
            let secret = try privateKey.decapsulate(encapsulatedKey).withUnsafeBytes { Data($0) }
            try self.init(
                ciphersuite, secret: secret, info: info, preshared: nil, identifier: nil, authenticated: false
            )
        }

        public init<PrivateKey: HPKEDiffieHellmanPrivateKey>(
            privateKey: PrivateKey, ciphersuite: HPKE.Ciphersuite, info: Data, encapsulatedKey: Data,
            presharedKey psk: SymmetricKey, presharedKeyIdentifier pskID: Data
        ) throws {
            let secret = try decapsulate(encapsulatedKey, with: privateKey, kem: ciphersuite.kem, from: nil)
            try self.init(
                ciphersuite, secret: secret, info: info, preshared: psk, identifier: pskID, authenticated: false
            )
        }

        public init<PrivateKey: HPKEDiffieHellmanPrivateKey>(
            privateKey: PrivateKey, ciphersuite: HPKE.Ciphersuite, info: Data, encapsulatedKey: Data,
            authenticatedBy authenticationKey: PrivateKey.PublicKey
        ) throws {
            let secret = try decapsulate(
                encapsulatedKey, with: privateKey, kem: ciphersuite.kem, from: authenticationKey
            )
            try self.init(
                ciphersuite, secret: secret, info: info, preshared: nil, identifier: nil, authenticated: true
            )
        }

        public init<PrivateKey: HPKEDiffieHellmanPrivateKey>(
            privateKey: PrivateKey, ciphersuite: HPKE.Ciphersuite, info: Data, encapsulatedKey: Data,
            authenticatedBy authenticationKey: PrivateKey.PublicKey, presharedKey psk: SymmetricKey,
            presharedKeyIdentifier pskID: Data
        ) throws {
            let secret = try decapsulate(
                encapsulatedKey, with: privateKey, kem: ciphersuite.kem, from: authenticationKey
            )
            try self.init(
                ciphersuite, secret: secret, info: info, preshared: psk, identifier: pskID, authenticated: true
            )
        }

        public mutating func open<Ciphertext: DataProtocol, Associated: DataProtocol>(
            _ ciphertext: Ciphertext, authenticating aad: Associated
        ) throws -> Data {
            try state.open(ciphertext, authenticating: aad)
        }

        public mutating func open<Ciphertext: DataProtocol>(_ ciphertext: Ciphertext) throws -> Data {
            try state.open(ciphertext, authenticating: Data())
        }
    }
}
