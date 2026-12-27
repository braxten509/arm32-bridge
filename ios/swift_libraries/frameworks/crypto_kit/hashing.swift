// Common operations for hash functions and their output.
//
// Used by games that hash data and by the key derivation calls.
// Uses Foundation byte buffers and the shared byte comparison.
//
// Main parts, in order: byte display, digest operations, and hash functions.

import Foundation

func hexadecimal(_ bytes: some ContiguousBytes) -> String {
    let digits = Array("0123456789abcdef".utf8)
    return bytes.withUnsafeBytes { buffer in
        String(decoding: buffer.flatMap { byte in
            [digits[Int(byte >> 4)], digits[Int(byte & 15)]]
        }, as: UTF8.self)
    }
}

@preconcurrency public protocol Digest: ContiguousBytes, CustomStringConvertible, Hashable, Sendable, Sequence
    where Element == UInt8 {
    static var byteCount: Int { get }
}

extension Digest {
    public func makeIterator() -> Array<UInt8>.Iterator {
        withUnsafeBytes { Array($0).makeIterator() }
    }

    public static func == (lhs: Self, rhs: Self) -> Bool {
        sameBytes(lhs, rhs)
    }

    public static func == <Bytes: DataProtocol>(lhs: Self, rhs: Bytes) -> Bool {
        sameBytes(lhs, Data(rhs))
    }

    public var description: String { hexadecimal(self) }
}

@preconcurrency public protocol HashFunction: Sendable {
    static var blockByteCount: Int { get }
    associatedtype Digest: CryptoKit.Digest

    init()
    mutating func update(bufferPointer: UnsafeRawBufferPointer)
    func finalize() -> Digest
}

extension HashFunction {
    @inlinable internal static func hash(bufferPointer: UnsafeRawBufferPointer) -> Digest {
        var hash = Self()
        hash.update(bufferPointer: bufferPointer)
        return hash.finalize()
    }

    @export(implementation) public mutating func update(bytes: RawSpan) {
        bytes.withUnsafeBytes { buffer in update(bufferPointer: buffer) }
    }

    @export(implementation) public static func hash(bytes: RawSpan) -> Digest {
        bytes.withUnsafeBytes { buffer in hash(bufferPointer: buffer) }
    }

    @inlinable public static func hash<Bytes: DataProtocol>(data: Bytes) -> Digest {
        var hash = Self()
        hash.update(data: data)
        return hash.finalize()
    }

    @inlinable public mutating func update<Bytes: DataProtocol>(data: Bytes) {
        for region in data.regions {
            region.withUnsafeBytes { buffer in update(bufferPointer: buffer) }
        }
    }
}

public enum Insecure: Sendable {}
