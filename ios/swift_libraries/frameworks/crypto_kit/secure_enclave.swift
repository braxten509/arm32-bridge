// The keys that would live in an iPhone's security chip, which this phone does not have.
//
// Used by games that ask for keys that cannot leave the phone.
// Uses the public key types; every way of making a key says that there is no such chip.
//
// Main parts, in order: availability, then the P-256 keys and what they can do.

import Foundation
import LocalAuthentication
import Security

/// The system's code for a call that the phone has nothing behind.
private let noSecureEnclave = CryptoKitError.underlyingCoreCryptoError(error: -4)

public enum SecureEnclave: Sendable {
    public static var isAvailable: Bool { false }
}

extension SecureEnclave {
    public enum P256: Sendable {
        public enum Signing: Sendable {
            public struct PrivateKey: Sendable {
                public let publicKey: CryptoKit.P256.Signing.PublicKey
                public let dataRepresentation: Data

                public init(dataRepresentation: Data, authenticationContext: LAContext? = nil) throws {
                    throw noSecureEnclave
                }

                public init(
                    compactRepresentable: Bool = true,
                    accessControl: SecAccessControl = SecAccessControlCreateWithFlags(
                        nil, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, [], nil
                    )!,
                    authenticationContext: LAContext? = nil
                ) throws {
                    throw noSecureEnclave
                }
            }
        }

        public enum KeyAgreement: Sendable {
            public struct PrivateKey: Sendable {
                public let publicKey: CryptoKit.P256.KeyAgreement.PublicKey
                public let dataRepresentation: Data

                public init(dataRepresentation: Data, authenticationContext: LAContext? = nil) throws {
                    throw noSecureEnclave
                }

                public init(
                    compactRepresentable: Bool = true,
                    accessControl: SecAccessControl = SecAccessControlCreateWithFlags(
                        nil, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, [], nil
                    )!,
                    authenticationContext: LAContext? = nil
                ) throws {
                    throw noSecureEnclave
                }
            }
        }
    }
}

extension SecureEnclave.P256.Signing.PrivateKey {
    public func signature<Hashed: Digest>(for digest: Hashed) throws -> CryptoKit.P256.Signing.ECDSASignature {
        throw noSecureEnclave
    }

    public func signature<Bytes: DataProtocol>(for data: Bytes) throws -> CryptoKit.P256.Signing.ECDSASignature {
        throw noSecureEnclave
    }
}

extension SecureEnclave.P256.KeyAgreement.PrivateKey: DiffieHellmanKeyAgreement {
    public typealias PublicKey = CryptoKit.P256.KeyAgreement.PublicKey

    public func sharedSecretFromKeyAgreement(
        with publicKeyShare: CryptoKit.P256.KeyAgreement.PublicKey
    ) throws -> SharedSecret {
        throw noSecureEnclave
    }
}

extension SecureEnclave.P256.KeyAgreement.PrivateKey: HPKEDiffieHellmanPrivateKey {}
