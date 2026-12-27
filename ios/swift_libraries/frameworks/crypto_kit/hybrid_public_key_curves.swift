// The curve keys as HPKE uses them.
//
// Used by HPKE senders and recipients on the NIST curves and on Curve25519.
// Uses the curve keys' own forms: the long form of a point, or Curve25519's bytes.
//
// Main parts, in order: Curve25519, then P-256, P-384 and P-521.

import Foundation

extension Curve25519.KeyAgreement.PrivateKey: HPKEDiffieHellmanPrivateKeyGeneration {}

extension Curve25519.KeyAgreement.PublicKey: HPKEDiffieHellmanPublicKey {
    public typealias EphemeralPrivateKey = Curve25519.KeyAgreement.PrivateKey
    public typealias HPKEEphemeralPrivateKey = Curve25519.KeyAgreement.PrivateKey

    public init<Bytes: ContiguousBytes>(_ serialization: Bytes, kem: HPKE.KEM) throws {
        guard kem == .Curve25519_HKDF_SHA256 else { throw HPKE.Errors.inconsistentCiphersuiteAndKey }
        try self.init(rawRepresentation: serialization)
    }

    public func hpkeRepresentation(kem: HPKE.KEM) throws -> Data {
        guard kem == .Curve25519_HKDF_SHA256 else { throw HPKE.Errors.inconsistentCiphersuiteAndKey }
        return rawRepresentation
    }
}

extension P256.KeyAgreement.PrivateKey: HPKEDiffieHellmanPrivateKeyGeneration {
    public init() {
        self.init(compactRepresentable: true)
    }
}

extension P256.KeyAgreement.PublicKey: HPKEDiffieHellmanPublicKey {
    public typealias EphemeralPrivateKey = P256.KeyAgreement.PrivateKey
    public typealias HPKEEphemeralPrivateKey = P256.KeyAgreement.PrivateKey

    public init<Bytes: ContiguousBytes>(_ serialization: Bytes, kem: HPKE.KEM) throws {
        guard kem == .P256_HKDF_SHA256 else { throw HPKE.Errors.inconsistentCiphersuiteAndKey }
        try self.init(x963Representation: serialization)
    }

    public func hpkeRepresentation(kem: HPKE.KEM) throws -> Data {
        guard kem == .P256_HKDF_SHA256 else { throw HPKE.Errors.inconsistentCiphersuiteAndKey }
        return x963Representation
    }
}

extension P384.KeyAgreement.PrivateKey: HPKEDiffieHellmanPrivateKeyGeneration {
    public init() {
        self.init(compactRepresentable: true)
    }
}

extension P384.KeyAgreement.PublicKey: HPKEDiffieHellmanPublicKey {
    public typealias EphemeralPrivateKey = P384.KeyAgreement.PrivateKey

    public init<Bytes: ContiguousBytes>(_ serialization: Bytes, kem: HPKE.KEM) throws {
        guard kem == .P384_HKDF_SHA384 else { throw HPKE.Errors.inconsistentCiphersuiteAndKey }
        try self.init(x963Representation: serialization)
    }

    public func hpkeRepresentation(kem: HPKE.KEM) throws -> Data {
        guard kem == .P384_HKDF_SHA384 else { throw HPKE.Errors.inconsistentCiphersuiteAndKey }
        return x963Representation
    }
}

extension P521.KeyAgreement.PrivateKey: HPKEDiffieHellmanPrivateKeyGeneration {
    public init() {
        self.init(compactRepresentable: true)
    }
}

extension P521.KeyAgreement.PublicKey: HPKEDiffieHellmanPublicKey {
    public typealias EphemeralPrivateKey = P521.KeyAgreement.PrivateKey
    public typealias HPKEEphemeralPrivateKey = P521.KeyAgreement.PrivateKey

    public init<Bytes: ContiguousBytes>(_ serialization: Bytes, kem: HPKE.KEM) throws {
        guard kem == .P521_HKDF_SHA512 else { throw HPKE.Errors.inconsistentCiphersuiteAndKey }
        try self.init(x963Representation: serialization)
    }

    public func hpkeRepresentation(kem: HPKE.KEM) throws -> Data {
        guard kem == .P521_HKDF_SHA512 else { throw HPKE.Errors.inconsistentCiphersuiteAndKey }
        return x963Representation
    }
}
