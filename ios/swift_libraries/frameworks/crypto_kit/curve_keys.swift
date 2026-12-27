// Swift keys for X25519 agreement and Ed25519 signatures.
//
// Used by games exchanging a secret or signing a message.
// Uses the Rust curve calls and the shared storage for secret bytes.
//
// Main parts, in order: C calls, key agreement, and signing.

import Foundation

@_silgen_name("gamebridge_crypto_curve25519_public")
private func curvePublicKey(_ algorithm: UInt32, _ secret: UnsafeRawPointer?, _ output: UnsafeMutableRawPointer?)

@_silgen_name("gamebridge_crypto_x25519_shared")
private func curveSharedKey(
    _ secret: UnsafeRawPointer?, _ peer: UnsafeRawPointer?, _ output: UnsafeMutableRawPointer?
) -> Int32

@_silgen_name("gamebridge_crypto_ed25519_sign")
private func curveSign(
    _ secret: UnsafeRawPointer?, _ message: UnsafeRawPointer?, _ count: Int, _ output: UnsafeMutableRawPointer?
)

@_silgen_name("gamebridge_crypto_ed25519_verify")
private func curveVerify(
    _ key: UnsafeRawPointer?, _ message: UnsafeRawPointer?, _ count: Int, _ signature: UnsafeRawPointer?
) -> Int32

@preconcurrency public protocol DiffieHellmanKeyAgreement: Sendable {
    associatedtype PublicKey: Sendable
    var publicKey: PublicKey { get }
    func sharedSecretFromKeyAgreement(with publicKeyShare: PublicKey) throws -> SharedSecret
}

public enum Curve25519: Sendable {
    private static func publicBytes(for secret: SymmetricKey, algorithm: UInt32) -> Data {
        var output = Data(count: 32)
        output.withUnsafeMutableBytes { destination in
            secret.withUnsafeBytes { source in
                curvePublicKey(algorithm, source.baseAddress, destination.baseAddress)
            }
        }
        return output
    }

    private static func checkedBytes(_ source: some ContiguousBytes) throws -> Data {
        try source.withUnsafeBytes { bytes in
            guard bytes.count == 32 else { throw CryptoKitError.incorrectKeySize }
            return Data(bytes)
        }
    }

    private static func checkedSecret(_ source: some ContiguousBytes) throws -> SymmetricKey {
        try source.withUnsafeBytes { bytes in
            guard bytes.count == 32 else { throw CryptoKitError.incorrectKeySize }
            return SymmetricKey(data: bytes)
        }
    }
}

extension Curve25519 {
    public enum KeyAgreement: Sendable {
        public struct PublicKey: Sendable {
            private let storedBytes: Data

            public init<Bytes: ContiguousBytes>(rawRepresentation: Bytes) throws {
                storedBytes = try checkedBytes(rawRepresentation)
            }

            fileprivate init(checked bytes: Data) { storedBytes = bytes }
            public var rawRepresentation: Data { storedBytes }
        }

        public struct PrivateKey: DiffieHellmanKeyAgreement, Sendable {
            public typealias PublicKey = KeyAgreement.PublicKey

            private let secret: SymmetricKey

            public init() { secret = SymmetricKey(size: .bits256) }

            public init<Bytes: ContiguousBytes>(rawRepresentation: Bytes) throws {
                secret = try checkedSecret(rawRepresentation)
            }

            public var rawRepresentation: Data { secret.withUnsafeBytes { Data($0) } }
            public var publicKey: PublicKey { PublicKey(checked: publicBytes(for: secret, algorithm: 1)) }

            public func sharedSecretFromKeyAgreement(with publicKeyShare: PublicKey) throws -> SharedSecret {
                try withUnsafeTemporaryAllocation(of: UInt8.self, capacity: 32) { output in
                    let address = UnsafeMutableRawPointer(output.baseAddress!)
                    defer { _ = clearBytes(address, 32, 0, 32) }
                    let status = secret.withUnsafeBytes { secretBytes in
                        publicKeyShare.rawRepresentation.withUnsafeBytes { peer in
                            curveSharedKey(secretBytes.baseAddress, peer.baseAddress, address)
                        }
                    }
                    guard status == 0 else {
                        throw CryptoKitError.underlyingCoreCryptoError(error: status)
                    }
                    return SharedSecret(key: SymmetricKey(data: UnsafeRawBufferPointer(output)))
                }
            }
        }
    }

    public enum Signing: Sendable {
        public struct PrivateKey: Sendable {
            private let seed: SymmetricKey

            public init() { seed = SymmetricKey(size: .bits256) }

            public init<Bytes: ContiguousBytes>(rawRepresentation data: Bytes) throws {
                seed = try checkedSecret(data)
            }

            public var rawRepresentation: Data { seed.withUnsafeBytes { Data($0) } }
            public var publicKey: PublicKey { PublicKey(checked: publicBytes(for: seed, algorithm: 2)) }

            public func signature<Bytes: DataProtocol>(for data: Bytes) throws -> Data {
                var signature = Data(count: 64)
                signature.withUnsafeMutableBytes { output in
                    seed.withUnsafeBytes { key in
                        Data(data).withUnsafeBytes { message in
                            curveSign(key.baseAddress, message.baseAddress, message.count, output.baseAddress)
                        }
                    }
                }
                return signature
            }
        }

        public struct PublicKey: Sendable {
            private let storedBytes: Data

            public init<Bytes: ContiguousBytes>(rawRepresentation: Bytes) throws {
                storedBytes = try checkedBytes(rawRepresentation)
            }

            fileprivate init(checked bytes: Data) { storedBytes = bytes }
            public var rawRepresentation: Data { storedBytes }

            public func isValidSignature<Signature: DataProtocol, Bytes: DataProtocol>(
                _ signature: Signature, for data: Bytes
            ) -> Bool {
                guard signature.count == 64 else { return false }
                return storedBytes.withUnsafeBytes { key in
                    Data(data).withUnsafeBytes { message in
                        Data(signature).withUnsafeBytes { signedBytes in
                            curveVerify(key.baseAddress, message.baseAddress, message.count, signedBytes.baseAddress)
                                == 1
                        }
                    }
                }
            }
        }
    }
}
