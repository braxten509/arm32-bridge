// Checks messages using a hash and a shared key.
//
// Used by games that make or check message authentication codes.
// Uses hash functions and the fixed-time byte comparison.
//
// Main parts, in order: code operations, the hash code, and HMAC.

import Foundation

@preconcurrency public protocol MessageAuthenticationCode:
    ContiguousBytes, CustomStringConvertible, Hashable, Sendable, Sequence where Element == UInt8 {
    var byteCount: Int { get }
}

extension MessageAuthenticationCode {
    public static func == (lhs: Self, rhs: Self) -> Bool {
        sameBytes(lhs, rhs)
    }

    public static func == <Bytes: DataProtocol>(lhs: Self, rhs: Bytes) -> Bool {
        sameBytes(lhs, Data(rhs))
    }

    public func makeIterator() -> Array<UInt8>.Iterator {
        withUnsafeBytes { Array($0).makeIterator() }
    }

    public var description: String { hexadecimal(self) }
}

public struct HashedAuthenticationCode<H: HashFunction>: MessageAuthenticationCode, Sendable {
    public typealias Element = UInt8
    public typealias Iterator = Array<UInt8>.Iterator

    let digest: H.Digest

    public var byteCount: Int { H.Digest.byteCount }
    public var description: String { "HMAC with " + digest.description }

    public func withUnsafeBytes<Result>(_ body: (UnsafeRawBufferPointer) throws -> Result) rethrows -> Result {
        try digest.withUnsafeBytes(body)
    }

    public func hash(into hasher: inout Hasher) {
        digest.hash(into: &hasher)
    }
}

public struct HMAC<H: HashFunction>: Sendable {
    public typealias Key = SymmetricKey
    public typealias MAC = HashedAuthenticationCode<H>

    private var inner: H
    private let outer: H

    public init(key: SymmetricKey) {
        var inner = H()
        var outer = H()
        let blockSize = H.blockByteCount
        let normalKey = key.bitCount / 8 > blockSize
            ? key.withUnsafeBytes { SymmetricKey(data: H.hash(bufferPointer: $0)) }
            : key
        normalKey.withUnsafeBytes { bytes in
            withUnsafeTemporaryAllocation(of: UInt8.self, capacity: blockSize) { pad in
                pad.initialize(repeating: 0x36)
                for index in bytes.indices {
                    pad[index] ^= bytes[index]
                }
                inner.update(bufferPointer: UnsafeRawBufferPointer(pad))
                for index in pad.indices {
                    pad[index] ^= 0x36 ^ 0x5c
                }
                outer.update(bufferPointer: UnsafeRawBufferPointer(pad))
                _ = clearBytes(UnsafeMutableRawPointer(pad.baseAddress!), blockSize, 0, blockSize)
            }
        }
        self.inner = inner
        self.outer = outer
    }

    mutating func update(bufferPointer: UnsafeRawBufferPointer) {
        inner.update(bufferPointer: bufferPointer)
    }

    public mutating func update<Bytes: DataProtocol>(data: Bytes) {
        inner.update(data: data)
    }

    public mutating func update(bytes: RawSpan) {
        inner.update(bytes: bytes)
    }

    public func finalize() -> MAC {
        var hash = outer
        inner.finalize().withUnsafeBytes { hash.update(bufferPointer: $0) }
        return MAC(digest: hash.finalize())
    }

    public static func authenticationCode<Bytes: DataProtocol>(for data: Bytes, using key: SymmetricKey) -> MAC {
        var authenticator = Self(key: key)
        authenticator.update(data: data)
        return authenticator.finalize()
    }

    public static func authenticationCode(for data: RawSpan, using key: SymmetricKey) -> MAC {
        var authenticator = Self(key: key)
        authenticator.update(bytes: data)
        return authenticator.finalize()
    }

    public static func isValidAuthenticationCode(
        _ mac: MAC, authenticating bufferPointer: UnsafeRawBufferPointer, using key: SymmetricKey
    ) -> Bool {
        var authenticator = Self(key: key)
        authenticator.inner.update(bufferPointer: bufferPointer)
        return sameBytes(mac, authenticator.finalize())
    }

    public static func isValidAuthenticationCode<Bytes: DataProtocol>(
        _ authenticationCode: MAC, authenticating authenticatedData: Bytes, using key: SymmetricKey
    ) -> Bool {
        sameBytes(authenticationCode, Self.authenticationCode(for: authenticatedData, using: key))
    }

    public static func isValidAuthenticationCode<Code: ContiguousBytes, Bytes: DataProtocol>(
        _ authenticationCode: Code, authenticating authenticatedData: Bytes, using key: SymmetricKey
    ) -> Bool {
        sameBytes(authenticationCode, Self.authenticationCode(for: authenticatedData, using: key))
    }

    @usableFromInline internal static func isValidAuthenticationCode<Bytes: DataProtocol>(
        _ authenticationCode: any ContiguousBytes, authenticating authenticatedData: Bytes, using key: SymmetricKey
    ) -> Bool {
        sameBytes(authenticationCode, Self.authenticationCode(for: authenticatedData, using: key))
    }
}
