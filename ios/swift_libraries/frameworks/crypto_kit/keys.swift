// Shared bytes and errors for the cryptography calls.
//
// Used by games that create keys or check authenticated data.
// Uses the system random source and the fixed-time byte comparison.
//
// Main parts, in order: byte operations, key sizes, keys, and errors.

import Foundation

@_silgen_name("CCRandomGenerateBytes")
private func fillRandom(_ bytes: UnsafeMutableRawPointer?, _ count: Int) -> Int32

@_silgen_name("timingsafe_bcmp")
private func compareBytes(_ left: UnsafeRawPointer?, _ right: UnsafeRawPointer?, _ count: Int) -> Int32

@_silgen_name("memset_s")
func clearBytes(_ bytes: UnsafeMutableRawPointer, _ room: Int, _ byte: Int32, _ count: Int) -> Int32

func randomBytes(count: Int) -> Data {
    var result = Data(count: count)
    if count > 0 {
        precondition(result.withUnsafeMutableBytes { fillRandom($0.baseAddress, $0.count) } == 0)
    }
    return result
}

func sameBytes(_ left: some ContiguousBytes, _ right: some ContiguousBytes) -> Bool {
    left.withUnsafeBytes { first in
        right.withUnsafeBytes { second in
            guard first.count == second.count else { return false }
            return first.isEmpty || compareBytes(first.baseAddress, second.baseAddress, first.count) == 0
        }
    }
}

private final class KeyBytes: @unchecked Sendable {
    private let address: UnsafeMutableRawPointer
    let count: Int

    init(_ bytes: UnsafeRawBufferPointer) {
        count = bytes.count
        address = .allocate(byteCount: max(count, 1), alignment: 16)
        if let source = bytes.baseAddress, count > 0 {
            address.copyMemory(from: source, byteCount: count)
        }
    }

    init(randomCount: Int) {
        count = randomCount
        address = .allocate(byteCount: max(count, 1), alignment: 16)
        if count > 0 {
            precondition(fillRandom(address, count) == 0)
        }
    }

    init(zeroedCount: Int) {
        count = zeroedCount
        address = .allocate(byteCount: max(count, 1), alignment: 16)
        address.initializeMemory(as: UInt8.self, repeating: 0, count: max(count, 1))
    }

    var start: UnsafeRawPointer { UnsafeRawPointer(address) }
    var writableBytes: UnsafeMutableRawBufferPointer { UnsafeMutableRawBufferPointer(start: address, count: count) }

    deinit {
        _ = clearBytes(address, count, 0, count)
        address.deallocate()
    }

    func withUnsafeBytes<Result>(_ body: (UnsafeRawBufferPointer) throws -> Result) rethrows -> Result {
        try body(UnsafeRawBufferPointer(start: address, count: count))
    }
}

public struct SymmetricKeySize: Sendable {
    public let bitCount: Int

    public init(bitCount: Int) {
        precondition(bitCount > 0 && bitCount.isMultiple(of: 8))
        self.bitCount = bitCount
    }

    public static var bits128: Self { Self(bitCount: 128) }
    public static var bits192: Self { Self(bitCount: 192) }
    public static var bits256: Self { Self(bitCount: 256) }
}

public struct SymmetricKey: ContiguousBytes, Sendable {
    private let storage: KeyBytes

    public init<Bytes: ContiguousBytes>(data: Bytes) {
        storage = data.withUnsafeBytes { KeyBytes($0) }
    }

    public init(size: SymmetricKeySize) {
        storage = KeyBytes(randomCount: size.bitCount / 8)
    }

    public init(copyingWithZeroing bytes: inout MutableRawSpan) {
        storage = bytes.withUnsafeMutableBytes { buffer in
            let copy = KeyBytes(UnsafeRawBufferPointer(buffer))
            if let start = buffer.baseAddress {
                _ = clearBytes(start, buffer.count, 0, buffer.count)
            }
            return copy
        }
    }

    public init<Failure: Error>(
        size: SymmetricKeySize, initializingWith callback: (inout OutputRawSpan) throws(Failure) -> Void
    ) throws(Failure) {
        let empty = KeyBytes(zeroedCount: size.bitCount / 8)
        var output = OutputRawSpan(buffer: empty.writableBytes, initializedCount: 0)
        try callback(&output)
        let written = output.finalize(for: empty.writableBytes)
        precondition(written == empty.count, "The whole key has to be written.")
        storage = empty
    }

    @export(implementation) public init(copying bytes: RawSpan) {
        self = bytes.withUnsafeBytes { buffer in SymmetricKey(data: buffer) }
    }

    public var bytes: RawSpan {
        @_lifetime(borrow self)
        get {
            _overrideLifetime(RawSpan(_unsafeStart: storage.start, byteCount: storage.count), borrowing: self)
        }
    }

    public var bitCount: Int { storage.count * 8 }

    public func withUnsafeBytes<Result>(_ body: (UnsafeRawBufferPointer) throws -> Result) rethrows -> Result {
        try storage.withUnsafeBytes(body)
    }
}

extension SymmetricKey: Equatable {
    public static func == (lhs: SymmetricKey, rhs: SymmetricKey) -> Bool {
        sameBytes(lhs, rhs)
    }
}

public enum CryptoKitError: Error, Equatable, Hashable {
    case incorrectKeySize
    case incorrectParameterSize
    case authenticationFailure
    case underlyingCoreCryptoError(error: Int32)
    case wrapFailure
    case unwrapFailure
    case invalidParameter
}

public enum CryptoKitASN1Error: Equatable, Error, Hashable {
    case invalidFieldIdentifier
    case unexpectedFieldType
    case invalidObjectIdentifier
    case invalidASN1Object
    case invalidASN1IntegerEncoding
    case truncatedASN1Field
    case unsupportedFieldLength
    case invalidPEMDocument
}

public typealias CryptoKitMetaError = any Error
