// HPKE's choices, errors and key protocols (RFC 9180).
//
// Used by games that seal messages to a public key.
// Uses nothing else.
//
// Main parts, in order: the three choices, a suite of them, the errors, and the key protocols.

import Foundation

public enum HPKE: Sendable {}

extension HPKE {
    public enum KEM: CaseIterable, Hashable, Sendable {
        public static var allCases: [HPKE.KEM] {
            [.P256_HKDF_SHA256, .P384_HKDF_SHA384, .P521_HKDF_SHA512, .Curve25519_HKDF_SHA256, .XWingMLKEM768X25519]
        }

        case P256_HKDF_SHA256
        case P384_HKDF_SHA384
        case P521_HKDF_SHA512
        case Curve25519_HKDF_SHA256
        case XWingMLKEM768X25519

        /// The number the standard gives it.
        var identifier: UInt16 {
            switch self {
            case .P256_HKDF_SHA256: return 0x0010
            case .P384_HKDF_SHA384: return 0x0011
            case .P521_HKDF_SHA512: return 0x0012
            case .Curve25519_HKDF_SHA256: return 0x0020
            case .XWingMLKEM768X25519: return 0x647a
            }
        }

        /// The hash that turns an agreed secret into the one that is used.
        var hash: HPKE.KDF {
            switch self {
            case .P384_HKDF_SHA384: return .HKDF_SHA384
            case .P521_HKDF_SHA512: return .HKDF_SHA512
            default: return .HKDF_SHA256
            }
        }
    }
}

extension HPKE {
    public enum KDF: CaseIterable, Hashable, Sendable {
        case HKDF_SHA256
        case HKDF_SHA384
        case HKDF_SHA512

        public nonisolated static var allCases: [HPKE.KDF] { [.HKDF_SHA256, .HKDF_SHA384, .HKDF_SHA512] }

        var identifier: UInt16 {
            switch self {
            case .HKDF_SHA256: return 1
            case .HKDF_SHA384: return 2
            case .HKDF_SHA512: return 3
            }
        }

        var byteCount: Int {
            switch self {
            case .HKDF_SHA256: return 32
            case .HKDF_SHA384: return 48
            case .HKDF_SHA512: return 64
            }
        }

        func extract(salt: Data, secret: Data) -> SymmetricKey {
            let key = secret.withUnsafeBytes { SymmetricKey(data: $0) }
            switch self {
            case .HKDF_SHA256:
                return HKDF<SHA256>.extract(inputKeyMaterial: key, salt: salt).withUnsafeBytes {
                    SymmetricKey(data: $0)
                }
            case .HKDF_SHA384:
                return HKDF<SHA384>.extract(inputKeyMaterial: key, salt: salt).withUnsafeBytes {
                    SymmetricKey(data: $0)
                }
            case .HKDF_SHA512:
                return HKDF<SHA512>.extract(inputKeyMaterial: key, salt: salt).withUnsafeBytes {
                    SymmetricKey(data: $0)
                }
            }
        }

        func expand(_ key: SymmetricKey, info: Data, count: Int) -> SymmetricKey {
            switch self {
            case .HKDF_SHA256:
                return HKDF<SHA256>.expand(pseudoRandomKey: key, info: info, outputByteCount: count)
            case .HKDF_SHA384:
                return HKDF<SHA384>.expand(pseudoRandomKey: key, info: info, outputByteCount: count)
            case .HKDF_SHA512:
                return HKDF<SHA512>.expand(pseudoRandomKey: key, info: info, outputByteCount: count)
            }
        }
    }
}

extension HPKE {
    public enum AEAD: CaseIterable, Hashable, Sendable {
        case AES_GCM_128
        case AES_GCM_256
        case chaChaPoly
        case exportOnly

        public nonisolated static var allCases: [HPKE.AEAD] { [.AES_GCM_128, .AES_GCM_256, .chaChaPoly, .exportOnly] }

        var identifier: UInt16 {
            switch self {
            case .AES_GCM_128: return 1
            case .AES_GCM_256: return 2
            case .chaChaPoly: return 3
            case .exportOnly: return 0xffff
            }
        }

        var keyByteCount: Int {
            switch self {
            case .AES_GCM_128: return 16
            case .AES_GCM_256, .chaChaPoly: return 32
            case .exportOnly: return 0
            }
        }
    }
}

extension HPKE {
    public struct Ciphersuite: Sendable {
        public static let P256_SHA256_AES_GCM_256 = Ciphersuite(
            kem: .P256_HKDF_SHA256, kdf: .HKDF_SHA256, aead: .AES_GCM_256
        )
        public static let P384_SHA384_AES_GCM_256 = Ciphersuite(
            kem: .P384_HKDF_SHA384, kdf: .HKDF_SHA384, aead: .AES_GCM_256
        )
        public static let P521_SHA512_AES_GCM_256 = Ciphersuite(
            kem: .P521_HKDF_SHA512, kdf: .HKDF_SHA512, aead: .AES_GCM_256
        )
        public static let Curve25519_SHA256_ChachaPoly = Ciphersuite(
            kem: .Curve25519_HKDF_SHA256, kdf: .HKDF_SHA256, aead: .chaChaPoly
        )
        public static let XWingMLKEM768X25519_SHA256_AES_GCM_256 = Ciphersuite(
            kem: .XWingMLKEM768X25519, kdf: .HKDF_SHA256, aead: .AES_GCM_256
        )

        public let kem: HPKE.KEM
        public let kdf: HPKE.KDF
        public let aead: HPKE.AEAD

        public init(kem: HPKE.KEM, kdf: HPKE.KDF, aead: HPKE.AEAD) {
            self.kem = kem
            self.kdf = kdf
            self.aead = aead
        }
    }
}

extension HPKE {
    public enum Errors: Error {
        case inconsistentParameters
        case inconsistentCiphersuiteAndKey
        case exportOnlyMode
        case inconsistentPSKInputs
        case expectedPSK
        case unexpectedPSK
        case outOfRangeSequenceNumber
        case ciphertextTooShort
    }

    public enum DHKEM: Sendable {}
}

extension HPKE.Errors: Equatable {}
extension HPKE.Errors: Hashable {}

@preconcurrency public protocol HPKEPublicKeySerialization: Sendable {
    init<Bytes: ContiguousBytes>(_ serialization: Bytes, kem: HPKE.KEM) throws
    func hpkeRepresentation(kem: HPKE.KEM) throws -> Data
}

@preconcurrency public protocol HPKEDiffieHellmanPublicKey: HPKEPublicKeySerialization {
    associatedtype EphemeralPrivateKey: HPKEDiffieHellmanPrivateKeyGeneration
        where Self == EphemeralPrivateKey.PublicKey
}

@preconcurrency public protocol HPKEKEMPublicKey: HPKEPublicKeySerialization, KEMPublicKey {
    associatedtype EphemeralPrivateKey: HPKEKEMPrivateKeyGeneration where Self == EphemeralPrivateKey.PublicKey
}

@preconcurrency public protocol HPKEDiffieHellmanPrivateKey: DiffieHellmanKeyAgreement
    where PublicKey: HPKEDiffieHellmanPublicKey {}

@preconcurrency public protocol HPKEKEMPrivateKey: KEMPrivateKey where PublicKey: HPKEKEMPublicKey {}

@preconcurrency public protocol HPKEDiffieHellmanPrivateKeyGeneration: HPKEDiffieHellmanPrivateKey {
    init()
}

@preconcurrency public protocol HPKEKEMPrivateKeyGeneration: HPKEKEMPrivateKey {
    init() throws
}
