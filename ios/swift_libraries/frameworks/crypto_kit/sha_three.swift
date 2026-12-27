// The three SHA-3 hashes and their result types.
//
// Used by games that need SHA-3 for hashing or key derivation.
// Uses the shared SHA-3 sponge to process data a piece at a time.
//
// Main parts, in order: SHA3-256, SHA3-384, and SHA3-512.

import Foundation

@available(iOS 26, *)
public struct SHA3_256: HashFunction {
    public static let blockByteCount = 136
    public static let byteCount = 32
    public typealias Digest = SHA3_256Digest

    private var sponge = HashSponge(rate: Self.blockByteCount)

    public init() {}

    public mutating func update(bufferPointer: UnsafeRawBufferPointer) {
        sponge.update(bufferPointer)
    }

    public func finalize() -> Digest {
        Digest(storage: sponge.finalize(count: Self.byteCount))
    }
}

@available(iOS 26, *)
public struct SHA3_256Digest: Digest {
    public typealias Element = UInt8
    public typealias Iterator = Array<UInt8>.Iterator

    let storage: Data

    public static var byteCount: Int { SHA3_256.byteCount }
    public var description: String { "SHA3_256 digest: " + hexadecimal(self) }

    public func withUnsafeBytes<Result>(_ body: (UnsafeRawBufferPointer) throws -> Result) rethrows -> Result {
        try storage.withUnsafeBytes(body)
    }

    public func hash(into hasher: inout Hasher) {
        withUnsafeBytes { hasher.combine(bytes: $0) }
    }
}

@available(iOS 26, *)
public struct SHA3_384: HashFunction {
    public static let blockByteCount = 104
    public static let byteCount = 48
    public typealias Digest = SHA3_384Digest

    private var sponge = HashSponge(rate: Self.blockByteCount)

    public init() {}

    public mutating func update(bufferPointer: UnsafeRawBufferPointer) {
        sponge.update(bufferPointer)
    }

    public func finalize() -> Digest {
        Digest(storage: sponge.finalize(count: Self.byteCount))
    }
}

@available(iOS 26, *)
public struct SHA3_384Digest: Digest {
    public typealias Element = UInt8
    public typealias Iterator = Array<UInt8>.Iterator

    let storage: Data

    public static var byteCount: Int { SHA3_384.byteCount }
    public var description: String { "SHA3_384 digest: " + hexadecimal(self) }

    public func withUnsafeBytes<Result>(_ body: (UnsafeRawBufferPointer) throws -> Result) rethrows -> Result {
        try storage.withUnsafeBytes(body)
    }

    public func hash(into hasher: inout Hasher) {
        withUnsafeBytes { hasher.combine(bytes: $0) }
    }
}

@available(iOS 26, *)
public struct SHA3_512: HashFunction {
    public static let blockByteCount = 72
    public static let byteCount = 64
    public typealias Digest = SHA3_512Digest

    private var sponge = HashSponge(rate: Self.blockByteCount)

    public init() {}

    public mutating func update(bufferPointer: UnsafeRawBufferPointer) {
        sponge.update(bufferPointer)
    }

    public func finalize() -> Digest {
        Digest(storage: sponge.finalize(count: Self.byteCount))
    }
}

@available(iOS 26, *)
public struct SHA3_512Digest: Digest {
    public typealias Element = UInt8
    public typealias Iterator = Array<UInt8>.Iterator

    let storage: Data

    public static var byteCount: Int { SHA3_512.byteCount }
    public var description: String { "SHA3_512 digest: " + hexadecimal(self) }

    public func withUnsafeBytes<Result>(_ body: (UnsafeRawBufferPointer) throws -> Result) rethrows -> Result {
        try storage.withUnsafeBytes(body)
    }

    public func hash(into hasher: inout Hasher) {
        withUnsafeBytes { hasher.combine(bytes: $0) }
    }
}
