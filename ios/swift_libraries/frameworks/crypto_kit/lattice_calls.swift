// The calls on the shared cryptography code for keys that hold up against quantum computers.
//
// Used by the ML-KEM, ML-DSA and X-Wing keys.
// Uses the Rust backend for ML-KEM (FIPS 203) and ML-DSA (FIPS 204).
//
// Main parts, in order: C calls, the key-sending keys, and the signing keys.

import Foundation

@_silgen_name("gamebridge_crypto_mlkem_public")
private func latticePublic(_ level: UInt32, _ seed: UnsafeRawPointer?, _ output: UnsafeMutableRawPointer?)

@_silgen_name("gamebridge_crypto_mlkem_check_public")
private func latticeCheck(_ level: UInt32, _ key: UnsafeRawPointer?, _ count: Int) -> Int32

@_silgen_name("gamebridge_crypto_mlkem_encapsulate")
private func latticeEncapsulate(
    _ level: UInt32, _ key: UnsafeRawPointer?, _ count: Int, _ ciphertext: UnsafeMutableRawPointer?,
    _ shared: UnsafeMutableRawPointer?
) -> Int32

@_silgen_name("gamebridge_crypto_mlkem_decapsulate")
private func latticeDecapsulate(
    _ level: UInt32, _ seed: UnsafeRawPointer?, _ ciphertext: UnsafeRawPointer?, _ count: Int,
    _ shared: UnsafeMutableRawPointer?
) -> Int32

@_silgen_name("gamebridge_crypto_mldsa_public")
private func signerPublic(_ level: UInt32, _ seed: UnsafeRawPointer?, _ output: UnsafeMutableRawPointer?)

@_silgen_name("gamebridge_crypto_mldsa_sign")
private func signerSign(
    _ level: UInt32, _ seed: UnsafeRawPointer?, _ message: UnsafeRawPointer?, _ count: Int,
    _ context: UnsafeRawPointer?, _ contextCount: Int, _ output: UnsafeMutableRawPointer?
) -> Int32

@_silgen_name("gamebridge_crypto_mldsa_verify")
private func signerVerify(
    _ level: UInt32, _ key: UnsafeRawPointer?, _ message: UnsafeRawPointer?, _ count: Int,
    _ context: UnsafeRawPointer?, _ contextCount: Int, _ signature: UnsafeRawPointer?, _ signatureCount: Int
) -> Int32

/// The sizes and calls of one strength of ML-KEM.
struct LatticeEncapsulation: Sendable {
    let level: UInt32
    let publicCount: Int
    let ciphertextCount: Int

    static let medium = LatticeEncapsulation(level: 768, publicCount: 1184, ciphertextCount: 1088)
    static let large = LatticeEncapsulation(level: 1024, publicCount: 1568, ciphertextCount: 1568)
    static let seedCount = 64

    func publicKey(seed: SymmetricKey) -> Data {
        var output = Data(count: publicCount)
        seed.withUnsafeBytes { source in
            output.withUnsafeMutableBytes { latticePublic(level, source.baseAddress, $0.baseAddress) }
        }
        return output
    }

    func checkedPublicKey(_ bytes: some DataProtocol) throws -> Data {
        let key = Data(bytes)
        guard key.count == publicCount else { throw CryptoKitError.incorrectKeySize }
        guard key.withUnsafeBytes({ latticeCheck(level, $0.baseAddress, $0.count) }) == 0 else {
            throw CryptoKitError.invalidParameter
        }
        return key
    }

    func encapsulate(to key: Data) throws -> KEM.EncapsulationResult {
        var ciphertext = Data(count: ciphertextCount)
        var shared = [UInt8](repeating: 0, count: 32)
        let status = key.withUnsafeBytes { keyBytes in
            ciphertext.withUnsafeMutableBytes { output in
                shared.withUnsafeMutableBytes { secret in
                    latticeEncapsulate(
                        level, keyBytes.baseAddress, keyBytes.count, output.baseAddress, secret.baseAddress
                    )
                }
            }
        }
        guard status == 0 else { throw CryptoKitError.underlyingCoreCryptoError(error: status) }
        let secret = shared.withUnsafeBytes { SymmetricKey(data: $0) }
        return KEM.EncapsulationResult(sharedSecret: secret, encapsulated: ciphertext)
    }

    func decapsulate(_ ciphertext: some DataProtocol, seed: SymmetricKey) throws -> SymmetricKey {
        let bytes = Data(ciphertext)
        guard bytes.count == ciphertextCount else { throw CryptoKitError.incorrectParameterSize }
        var shared = [UInt8](repeating: 0, count: 32)
        let status = seed.withUnsafeBytes { source in
            bytes.withUnsafeBytes { input in
                shared.withUnsafeMutableBytes { secret in
                    latticeDecapsulate(level, source.baseAddress, input.baseAddress, input.count, secret.baseAddress)
                }
            }
        }
        guard status == 0 else { throw CryptoKitError.underlyingCoreCryptoError(error: status) }
        return shared.withUnsafeBytes { SymmetricKey(data: $0) }
    }
}

/// The sizes and calls of one strength of ML-DSA.
struct LatticeSigner: Sendable {
    let level: UInt32
    let publicCount: Int
    let signatureCount: Int

    static let medium = LatticeSigner(level: 65, publicCount: 1952, signatureCount: 3309)
    static let large = LatticeSigner(level: 87, publicCount: 2592, signatureCount: 4627)
    static let seedCount = 32

    func publicKey(seed: SymmetricKey) -> Data {
        var output = Data(count: publicCount)
        seed.withUnsafeBytes { source in
            output.withUnsafeMutableBytes { signerPublic(level, source.baseAddress, $0.baseAddress) }
        }
        return output
    }

    func sign(_ message: some DataProtocol, context: some DataProtocol, seed: SymmetricKey) throws -> Data {
        let text = Data(message)
        let purpose = Data(context)
        guard purpose.count <= 255 else { throw CryptoKitError.invalidParameter }
        var signature = Data(count: signatureCount)
        let status = seed.withUnsafeBytes { key in
            text.withUnsafeBytes { input in
                purpose.withUnsafeBytes { purposeBytes in
                    signature.withUnsafeMutableBytes { output in
                        signerSign(
                            level, key.baseAddress, input.baseAddress, input.count, purposeBytes.baseAddress,
                            purposeBytes.count, output.baseAddress
                        )
                    }
                }
            }
        }
        guard status == 0 else { throw CryptoKitError.underlyingCoreCryptoError(error: status) }
        return signature
    }

    func verify(
        _ signature: some DataProtocol, of message: some DataProtocol, context: some DataProtocol, key: Data
    ) -> Bool {
        let signed = Data(signature)
        let text = Data(message)
        let purpose = Data(context)
        guard signed.count == signatureCount, purpose.count <= 255 else { return false }
        return key.withUnsafeBytes { keyBytes in
            text.withUnsafeBytes { input in
                purpose.withUnsafeBytes { purposeBytes in
                    signed.withUnsafeBytes { signedBytes in
                        signerVerify(
                            level, keyBytes.baseAddress, input.baseAddress, input.count, purposeBytes.baseAddress,
                            purposeBytes.count, signedBytes.baseAddress, signedBytes.count
                        ) == 1
                    }
                }
            }
        }
    }
}

/// A secret seed and the public key that grows from it, as the post-quantum private keys keep them.
struct SeededKey: Sendable {
    let seed: SymmetricKey
    let publicBytes: Data

    /// The seed followed by a hash of the public key, which shows a damaged copy.
    var integrityChecked: Data {
        seed.withUnsafeBytes { Data($0) } + Data(SHA3_256.hash(data: publicBytes))
    }

    static func checkedSeed(_ bytes: some DataProtocol, count: Int) throws -> SymmetricKey {
        let data = Data(bytes)
        guard data.count == count else { throw KEM.Errors.invalidSeed }
        return data.withUnsafeBytes { SymmetricKey(data: $0) }
    }

    func check(publicBytes expected: Data?) throws {
        guard expected.map({ $0 == publicBytes }) ?? true else {
            throw KEM.Errors.publicKeyMismatchDuringInitialization
        }
    }

    /// The seed of a checked copy, after its hash was compared with the key grown from it.
    static func split(_ bytes: some DataProtocol, seedCount: Int) throws -> (seed: Data, hash: Data) {
        let data = Data(bytes)
        guard data.count == seedCount + 32 else { throw CryptoKitError.incorrectKeySize }
        return (Data(data.prefix(seedCount)), Data(data.suffix(32)))
    }

    func check(hash: Data) throws {
        guard sameBytes(hash, Data(SHA3_256.hash(data: publicBytes))) else {
            throw KEM.Errors.publicKeyMismatchDuringInitialization
        }
    }
}
