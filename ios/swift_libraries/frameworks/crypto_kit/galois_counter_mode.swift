// The AES-GCM nonce, sealed message, and encryption operations.
//
// Used by games that seal and open messages with a shared key.
// Uses the authenticated encryption backend.
//
// Main parts, in order: the nonce, sealed messages, sealing, and opening.

import Foundation

public enum AES: Sendable {}

extension AES {
    public enum GCM: Sendable {
        public struct Nonce: ContiguousBytes, Sequence, Sendable {
            public typealias Element = UInt8
            public typealias Iterator = Array<UInt8>.Iterator
            let storage: [UInt8]

            public init() { storage = Array(randomBytes(count: 12)) }

            public init<Bytes: DataProtocol>(data: Bytes) throws {
                guard data.count >= 12 else { throw CryptoKitError.incorrectParameterSize }
                storage = Array(data)
            }

            public init(copying bytes: RawSpan) throws {
                try self.init(data: bytes.withUnsafeBytes { Data($0) })
            }

            public var bytes: RawSpan {
                @_lifetime(borrow self)
                _read { yield storage.span.bytes }
            }

            public var count: Int { storage.count }

            public func withUnsafeBytes<Result>(_ body: (UnsafeRawBufferPointer) throws -> Result) rethrows -> Result {
                try storage.withUnsafeBytes(body)
            }

            public func makeIterator() -> Iterator { storage.makeIterator() }
        }

        public struct SealedBox: Sendable {
            private let storedNonce: Nonce
            private let storedCiphertext: Data
            private let storedTag: Data

            public var nonce: Nonce { storedNonce }
            public var ciphertext: Data { storedCiphertext }
            public var tag: Data { storedTag }

            public var combined: Data? {
                guard nonce.count == 12 else { return nil }
                return Data(nonce.storage) + ciphertext + tag
            }

            @usableFromInline internal init(combined: Data) {
                storedNonce = try! Nonce(data: combined.prefix(12))
                storedCiphertext = Data(combined.dropFirst(12).dropLast(16))
                storedTag = Data(combined.suffix(16))
            }

            @inlinable public init<Bytes: DataProtocol>(combined: Bytes) throws {
                guard combined.count >= 28 else { throw CryptoKitError.incorrectParameterSize }
                self.init(combined: Data(combined))
            }

            public init<Ciphertext: DataProtocol, Tag: DataProtocol>(
                nonce: Nonce, ciphertext: Ciphertext, tag: Tag
            ) throws {
                guard tag.count == 16 else { throw CryptoKitError.incorrectParameterSize }
                storedNonce = nonce
                storedCiphertext = Data(ciphertext)
                storedTag = Data(tag)
            }
        }

        public static func seal<Plaintext: DataProtocol, Associated: DataProtocol>(
            _ message: Plaintext, using key: SymmetricKey, nonce: Nonce? = nil,
            authenticating authenticatedData: Associated
        ) throws -> SealedBox {
            let nonce = nonce ?? Nonce()
            let sealed = try AuthenticatedCipher.aesGCM.seal(
                message, key: key, nonce: nonce, associatedData: Data(authenticatedData)
            )
            return try SealedBox(nonce: nonce, ciphertext: sealed.ciphertext, tag: sealed.tag)
        }

        public static func seal(
            inPlace message: inout MutableRawSpan, using key: SymmetricKey, nonce: Nonce,
            authenticating authenticatedData: RawSpan? = nil, tag: inout OutputRawSpan
        ) throws {
            try AuthenticatedCipher.aesGCM.seal(
                inPlace: &message, key: key, nonce: nonce, associatedData: authenticatedData, tag: &tag
            )
        }

        public static func open(
            inPlace message: inout MutableRawSpan, using key: SymmetricKey, nonce: Nonce,
            authenticating authenticatedData: RawSpan? = nil, tag: RawSpan
        ) throws {
            try AuthenticatedCipher.aesGCM.open(
                inPlace: &message, key: key, nonce: nonce, associatedData: authenticatedData, tag: tag
            )
        }

        public static func seal<Plaintext: DataProtocol>(
            _ message: Plaintext, using key: SymmetricKey, nonce: Nonce? = nil
        ) throws -> SealedBox {
            try seal(message, using: key, nonce: nonce, authenticating: Data())
        }

        public static func open<Associated: DataProtocol>(
            _ sealedBox: SealedBox, using key: SymmetricKey, authenticating authenticatedData: Associated
        ) throws -> Data {
            try AuthenticatedCipher.aesGCM.open(
                sealedBox.ciphertext, tag: sealedBox.tag, key: key, nonce: sealedBox.nonce,
                associatedData: Data(authenticatedData)
            )
        }

        public static func open(_ sealedBox: SealedBox, using key: SymmetricKey) throws -> Data {
            try open(sealedBox, using: key, authenticating: Data())
        }
    }
}
