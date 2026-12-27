// Sends authenticated encryption work to the shared cryptography code.
//
// Used by AES-GCM and ChaChaPoly when sealing or opening messages.
// Uses the Rust backend to check tags before returning any plaintext.
//
// Main parts, in order: the C call, cipher choices, and messages held apart or changed in place.

import Foundation

@_silgen_name("gamebridge_crypto_authenticated_cipher")
private func authenticatedCipher(
    _ cipher: UInt32, _ opening: UInt32, _ key: UnsafeRawPointer?, _ nonce: UnsafeRawPointer?,
    _ associated: UnsafeRawPointer?, _ message: UnsafeMutableRawPointer?, _ tag: UnsafeMutableRawPointer?,
    _ counts: UnsafePointer<Int>?
) -> Int32

enum AuthenticatedCipher: UInt32 {
    case aesGCM = 1
    case chaChaPoly = 2

    func apply(
        opening: Bool, key: SymmetricKey, nonce: some ContiguousBytes, associatedData: Data,
        message: UnsafeMutableRawBufferPointer, tag: UnsafeMutableRawBufferPointer
    ) throws {
        let sizes = [key.bitCount / 8, nonce.withUnsafeBytes { $0.count }, associatedData.count, message.count]
        let keySize = sizes[0]
        let validKey = self == .aesGCM ? [16, 24, 32].contains(keySize) : keySize == 32
        guard validKey else { throw CryptoKitError.incorrectKeySize }
        guard tag.count == 16 else { throw CryptoKitError.incorrectParameterSize }
        let status = sizes.withUnsafeBufferPointer { counts in
            key.withUnsafeBytes { keyBytes in
                nonce.withUnsafeBytes { nonceBytes in
                    associatedData.withUnsafeBytes { associated in
                        authenticatedCipher(
                            rawValue, opening ? 1 : 0, keyBytes.baseAddress, nonceBytes.baseAddress,
                            associated.baseAddress, message.baseAddress, tag.baseAddress, counts.baseAddress
                        )
                    }
                }
            }
        }
        switch status {
        case 0: return
        case 1: throw CryptoKitError.authenticationFailure
        case 2: throw CryptoKitError.incorrectParameterSize
        default: throw CryptoKitError.underlyingCoreCryptoError(error: status)
        }
    }

    func seal(
        _ plaintext: some DataProtocol, key: SymmetricKey, nonce: some ContiguousBytes, associatedData: Data
    ) throws -> (ciphertext: Data, tag: Data) {
        var message = Data(plaintext)
        var tag = Data(count: 16)
        try message.withUnsafeMutableBytes { messageBytes in
            try tag.withUnsafeMutableBytes { tagBytes in
                try apply(
                    opening: false, key: key, nonce: nonce, associatedData: associatedData,
                    message: messageBytes, tag: tagBytes
                )
            }
        }
        return (message, tag)
    }

    func open(
        _ ciphertext: Data, tag: Data, key: SymmetricKey, nonce: some ContiguousBytes, associatedData: Data
    ) throws -> Data {
        var message = Data(ciphertext)
        var expected = Data(tag)
        try message.withUnsafeMutableBytes { messageBytes in
            try expected.withUnsafeMutableBytes { tagBytes in
                try apply(
                    opening: true, key: key, nonce: nonce, associatedData: associatedData,
                    message: messageBytes, tag: tagBytes
                )
            }
        }
        return message
    }

    func seal(
        inPlace message: inout MutableRawSpan, key: SymmetricKey, nonce: some ContiguousBytes,
        associatedData: RawSpan?, tag: inout OutputRawSpan
    ) throws {
        guard tag.freeCapacity >= 16 else { throw CryptoKitError.incorrectParameterSize }
        let associated = copied(associatedData)
        var written = Data(count: 16)
        try message.withUnsafeMutableBytes { messageBytes in
            try written.withUnsafeMutableBytes { tagBytes in
                try apply(
                    opening: false, key: key, nonce: nonce, associatedData: associated,
                    message: messageBytes, tag: tagBytes
                )
            }
        }
        for byte in written {
            tag.append(byte)
        }
    }

    func open(
        inPlace message: inout MutableRawSpan, key: SymmetricKey, nonce: some ContiguousBytes,
        associatedData: RawSpan?, tag: RawSpan
    ) throws {
        let associated = copied(associatedData)
        var expected = tag.withUnsafeBytes { bytes in Data(bytes) }
        try message.withUnsafeMutableBytes { messageBytes in
            try expected.withUnsafeMutableBytes { tagBytes in
                try apply(
                    opening: true, key: key, nonce: nonce, associatedData: associated,
                    message: messageBytes, tag: tagBytes
                )
            }
        }
    }

    private func copied(_ span: RawSpan?) -> Data {
        guard let span else { return Data() }
        return span.withUnsafeBytes { bytes in Data(bytes) }
    }
}
