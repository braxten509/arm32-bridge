// The post-quantum keys of an iPhone's security chip, which this phone does not have.
//
// Used by games that ask for post-quantum keys that cannot leave the phone.
// Uses the public key types; every way of making a key says that there is no such chip.
//
// Main parts, in order: ML-DSA-65 and -87, then ML-KEM-768 and -1024.

import Foundation
import LocalAuthentication
import Security

private let noSecureEnclave = CryptoKitError.underlyingCoreCryptoError(error: -4)

extension SecureEnclave {
    public enum MLDSA65: Sendable {
        public struct PrivateKey: Sendable {
            public let publicKey: CryptoKit.MLDSA65.PublicKey
            public let dataRepresentation: Data

            public init(
                accessControl: SecAccessControl = SecAccessControlCreateWithFlags(
                    nil, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, [], nil
                )!,
                authenticationContext: LAContext? = nil
            ) throws {
                throw noSecureEnclave
            }

            public init<Bytes: DataProtocol>(
                dataRepresentation: Bytes, authenticationContext: LAContext? = nil
            ) throws {
                throw noSecureEnclave
            }

            public func signature<Bytes: DataProtocol>(for data: Bytes) throws -> Data {
                throw noSecureEnclave
            }

            public func signature<Bytes: DataProtocol, Context: DataProtocol>(
                for data: Bytes, context: Context
            ) throws -> Data {
                throw noSecureEnclave
            }
        }
    }
}

extension SecureEnclave {
    public enum MLDSA87: Sendable {
        public struct PrivateKey: Sendable {
            public let publicKey: CryptoKit.MLDSA87.PublicKey
            public let dataRepresentation: Data

            public init(
                accessControl: SecAccessControl = SecAccessControlCreateWithFlags(
                    nil, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, [], nil
                )!,
                authenticationContext: LAContext? = nil
            ) throws {
                throw noSecureEnclave
            }

            public init<Bytes: DataProtocol>(
                dataRepresentation: Bytes, authenticationContext: LAContext? = nil
            ) throws {
                throw noSecureEnclave
            }

            public func signature<Bytes: DataProtocol>(for data: Bytes) throws -> Data {
                throw noSecureEnclave
            }

            public func signature<Bytes: DataProtocol, Context: DataProtocol>(
                for data: Bytes, context: Context
            ) throws -> Data {
                throw noSecureEnclave
            }
        }
    }
}

extension SecureEnclave {
    public enum MLKEM768: Sendable {
        public struct PrivateKey: KEMPrivateKey, Sendable {
            public typealias PublicKey = CryptoKit.MLKEM768.PublicKey

            public let publicKey: CryptoKit.MLKEM768.PublicKey
            public let dataRepresentation: Data

            public static func generate() throws -> SecureEnclave.MLKEM768.PrivateKey {
                throw noSecureEnclave
            }

            public init(
                accessControl: SecAccessControl = SecAccessControlCreateWithFlags(
                    nil, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, [], nil
                )!,
                authenticationContext: LAContext? = nil
            ) throws {
                throw noSecureEnclave
            }

            public init<Bytes: DataProtocol>(
                dataRepresentation: Bytes, authenticationContext: LAContext? = nil
            ) throws {
                throw noSecureEnclave
            }

            public func decapsulate<Bytes: DataProtocol>(_ encapsulated: Bytes) throws -> SymmetricKey {
                throw noSecureEnclave
            }
        }
    }
}

extension SecureEnclave {
    public enum MLKEM1024: Sendable {
        public struct PrivateKey: KEMPrivateKey, Sendable {
            public typealias PublicKey = CryptoKit.MLKEM1024.PublicKey

            public let publicKey: CryptoKit.MLKEM1024.PublicKey
            public let dataRepresentation: Data

            public static func generate() throws -> SecureEnclave.MLKEM1024.PrivateKey {
                throw noSecureEnclave
            }

            public init(
                accessControl: SecAccessControl = SecAccessControlCreateWithFlags(
                    nil, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly, [], nil
                )!,
                authenticationContext: LAContext? = nil
            ) throws {
                throw noSecureEnclave
            }

            public init<Bytes: DataProtocol>(
                dataRepresentation: Bytes, authenticationContext: LAContext? = nil
            ) throws {
                throw noSecureEnclave
            }

            public func decapsulate<Bytes: DataProtocol>(_ encapsulated: Bytes) throws -> SymmetricKey {
                throw noSecureEnclave
            }
        }
    }
}
