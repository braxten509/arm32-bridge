// The X-Wing keys, which send a new secret with ML-KEM-768 and X25519 at once.
//
// Used by games that want a secret safe from today's and tomorrow's computers, and by HPKE.
// Uses the ML-KEM calls, Curve25519 and SHA-3, as draft-connolly-cfrg-xwing-kem combines them.
//
// Main parts, in order: the public key, the private key, the key used once, and the combining.

import Foundation

public enum XWingMLKEM768X25519: Sendable {}

extension XWingMLKEM768X25519 {
    public struct PublicKey: KEMPublicKey {
        let lattice: Data
        let curve: Curve25519.KeyAgreement.PublicKey

        init(lattice: Data, curve: Curve25519.KeyAgreement.PublicKey) {
            self.lattice = lattice
            self.curve = curve
        }

        public init<Bytes: ContiguousBytes>(rawRepresentation: Bytes) throws {
            let data = rawRepresentation.withUnsafeBytes { buffer in Data(buffer) }
            let count = LatticeEncapsulation.medium.publicCount
            guard data.count == count + 32 else { throw CryptoKitError.incorrectKeySize }
            lattice = try LatticeEncapsulation.medium.checkedPublicKey(Data(data.prefix(count)))
            curve = try Curve25519.KeyAgreement.PublicKey(rawRepresentation: Data(data.suffix(32)))
        }

        public var rawRepresentation: Data { lattice + curve.rawRepresentation }

        public func encapsulate() throws -> KEM.EncapsulationResult {
            let sent = try LatticeEncapsulation.medium.encapsulate(to: lattice)
            let once = Curve25519.KeyAgreement.PrivateKey()
            let agreed = try once.sharedSecretFromKeyAgreement(with: curve)
            let onceBytes = once.publicKey.rawRepresentation
            let secret = xWingSecret(sent.sharedSecret, agreed, onceBytes, curve.rawRepresentation)
            return KEM.EncapsulationResult(sharedSecret: secret, encapsulated: sent.encapsulated + onceBytes)
        }
    }

    public struct PrivateKey: KEMPrivateKey {
        public typealias PublicKey = XWingMLKEM768X25519.PublicKey

        private let seed: SymmetricKey
        private let latticeSeed: SymmetricKey
        private let curve: Curve25519.KeyAgreement.PrivateKey
        private let latticePublic: Data

        fileprivate init(seed: SymmetricKey) throws {
            var sponge = HashSponge(rate: 136)
            seed.withUnsafeBytes { sponge.update($0) }
            var grown = sponge.finalize(count: 96, padding: 0x1f)
            defer { grown.resetBytes(in: grown.startIndex..<grown.endIndex) }
            self.seed = seed
            latticeSeed = grown.prefix(64).withUnsafeBytes { SymmetricKey(data: $0) }
            curve = try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: grown.suffix(32))
            latticePublic = LatticeEncapsulation.medium.publicKey(seed: latticeSeed)
        }

        public static func generate() throws -> XWingMLKEM768X25519.PrivateKey {
            try XWingMLKEM768X25519.PrivateKey()
        }

        public var seedRepresentation: Data { seed.withUnsafeBytes { Data($0) } }

        public var integrityCheckedRepresentation: Data {
            seedRepresentation + Data(SHA3_256.hash(data: publicKey.rawRepresentation))
        }

        public func decapsulate(_ encapsulated: Data) throws -> SymmetricKey {
            let count = LatticeEncapsulation.medium.ciphertextCount
            guard encapsulated.count == count + 32 else { throw CryptoKitError.incorrectParameterSize }
            let sent = Data(encapsulated.prefix(count))
            let once = Data(encapsulated.suffix(32))
            let first = try LatticeEncapsulation.medium.decapsulate(sent, seed: latticeSeed)
            let other = try Curve25519.KeyAgreement.PublicKey(rawRepresentation: once)
            let second = try curve.sharedSecretFromKeyAgreement(with: other)
            return xWingSecret(first, second, once, curve.publicKey.rawRepresentation)
        }

        public var publicKey: XWingMLKEM768X25519.PublicKey {
            XWingMLKEM768X25519.PublicKey(lattice: latticePublic, curve: curve.publicKey)
        }
    }

    public struct OneTimePrivateKey: KEMOneTimePrivateKey, ~Copyable {
        public typealias PublicKey = XWingMLKEM768X25519.PublicKey

        private let key: XWingMLKEM768X25519.PrivateKey

        private init(key: XWingMLKEM768X25519.PrivateKey) { self.key = key }

        public static func generate() throws -> XWingMLKEM768X25519.OneTimePrivateKey {
            try XWingMLKEM768X25519.OneTimePrivateKey(key: XWingMLKEM768X25519.PrivateKey())
        }

        public consuming func decapsulate(_ encapsulated: Data) throws -> SymmetricKey {
            try key.decapsulate(encapsulated)
        }

        public var publicKey: XWingMLKEM768X25519.PublicKey { key.publicKey }
    }
}

/// The one secret made of both: a hash over the two secrets, the curve's bytes and X-Wing's mark.
private func xWingSecret(
    _ lattice: SymmetricKey, _ curve: SharedSecret, _ sent: Data, _ recipient: Data
) -> SymmetricKey {
    var hash = SHA3_256()
    lattice.withUnsafeBytes { hash.update(bufferPointer: $0) }
    curve.withUnsafeBytes { hash.update(bufferPointer: $0) }
    hash.update(data: sent)
    hash.update(data: recipient)
    hash.update(data: Data([0x5c, 0x2e, 0x2f, 0x2f, 0x5e, 0x5c]))
    return hash.finalize().withUnsafeBytes { SymmetricKey(data: $0) }
}

extension XWingMLKEM768X25519.PrivateKey: HPKEKEMPrivateKeyGeneration {
    public init() throws {
        try self.init(seed: SymmetricKey(size: .bits256))
    }

    public init<Bytes: DataProtocol>(
        seedRepresentation: Bytes, publicKey: XWingMLKEM768X25519.PublicKey?
    ) throws {
        try self.init(seed: try SeededKey.checkedSeed(seedRepresentation, count: 32))
        if let publicKey, publicKey.rawRepresentation != self.publicKey.rawRepresentation {
            throw KEM.Errors.publicKeyMismatchDuringInitialization
        }
    }

    public init<Bytes: DataProtocol>(integrityCheckedRepresentation: Bytes) throws {
        let parts = try SeededKey.split(integrityCheckedRepresentation, seedCount: 32)
        try self.init(seedRepresentation: parts.seed, publicKey: nil)
        guard sameBytes(parts.hash, Data(SHA3_256.hash(data: publicKey.rawRepresentation))) else {
            throw KEM.Errors.publicKeyMismatchDuringInitialization
        }
    }
}

extension XWingMLKEM768X25519.PublicKey: HPKEKEMPublicKey {
    public typealias EphemeralPrivateKey = XWingMLKEM768X25519.PrivateKey
    public typealias HPKEEphemeralPrivateKey = XWingMLKEM768X25519.PrivateKey

    public init<Bytes: ContiguousBytes>(_ serialization: Bytes, kem: HPKE.KEM) throws {
        guard kem == .XWingMLKEM768X25519 else { throw HPKE.Errors.inconsistentCiphersuiteAndKey }
        try self.init(rawRepresentation: serialization)
    }

    public func hpkeRepresentation(kem: HPKE.KEM) throws -> Data {
        guard kem == .XWingMLKEM768X25519 else { throw HPKE.Errors.inconsistentCiphersuiteAndKey }
        return rawRepresentation
    }
}
