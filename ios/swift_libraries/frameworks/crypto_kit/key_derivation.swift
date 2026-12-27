// Makes keys from shared secrets using a hash.
//
// Used by games that derive keys for different messages or sessions.
// Uses HMAC for HKDF and a hash for the X9.63 derivation.
//
// Main parts, in order: HKDF, its calls on raw bytes, and shared secrets.

import Foundation

public struct HKDF<H: HashFunction>: Sendable {
    public static func deriveKey<Salt: DataProtocol, Info: DataProtocol>(
        inputKeyMaterial: SymmetricKey, salt: Salt, info: Info, outputByteCount: Int
    ) -> SymmetricKey {
        expand(
            pseudoRandomKey: extract(inputKeyMaterial: inputKeyMaterial, salt: salt),
            info: info,
            outputByteCount: outputByteCount
        )
    }

    public static func deriveKey<Info: DataProtocol>(
        inputKeyMaterial: SymmetricKey, info: Info, outputByteCount: Int
    ) -> SymmetricKey {
        deriveKey(inputKeyMaterial: inputKeyMaterial, salt: Data(), info: info, outputByteCount: outputByteCount)
    }

    public static func deriveKey<Salt: DataProtocol>(
        inputKeyMaterial: SymmetricKey, salt: Salt, outputByteCount: Int
    ) -> SymmetricKey {
        deriveKey(inputKeyMaterial: inputKeyMaterial, salt: salt, info: Data(), outputByteCount: outputByteCount)
    }

    public static func deriveKey(inputKeyMaterial: SymmetricKey, outputByteCount: Int) -> SymmetricKey {
        deriveKey(inputKeyMaterial: inputKeyMaterial, salt: Data(), info: Data(), outputByteCount: outputByteCount)
    }

    public static func extract<Salt: DataProtocol>(
        inputKeyMaterial: SymmetricKey, salt: Salt?
    ) -> HashedAuthenticationCode<H> {
        let saltKey = SymmetricKey(data: salt.map { Data($0) } ?? Data(count: H.Digest.byteCount))
        var authenticator = HMAC<H>(key: saltKey)
        inputKeyMaterial.withUnsafeBytes { authenticator.update(bufferPointer: $0) }
        return authenticator.finalize()
    }

    public static func expand<Key: ContiguousBytes, Info: DataProtocol>(
        pseudoRandomKey key: Key, info: Info?, outputByteCount: Int
    ) -> SymmetricKey {
        precondition(outputByteCount >= 0 && outputByteCount <= 255 * H.Digest.byteCount)
        let authenticator = HMAC<H>(key: SymmetricKey(data: key))
        var previous: HashedAuthenticationCode<H>?
        var position = 0
        return withUnsafeTemporaryAllocation(of: UInt8.self, capacity: max(outputByteCount, 1)) { output in
            while position < outputByteCount {
                var block = authenticator
                if let previous {
                    previous.withUnsafeBytes { block.update(bufferPointer: $0) }
                }
                if let info {
                    block.update(data: info)
                }
                var counter = UInt8(position / H.Digest.byteCount + 1)
                withUnsafeBytes(of: &counter) { block.update(bufferPointer: $0) }
                let code = block.finalize()
                let count = min(code.byteCount, outputByteCount - position)
                code.withUnsafeBytes { bytes in
                    UnsafeMutableRawPointer(output.baseAddress! + position).copyMemory(
                        from: bytes.baseAddress!, byteCount: count
                    )
                }
                previous = code
                position += count
            }
            let key = SymmetricKey(data: UnsafeRawBufferPointer(start: output.baseAddress, count: outputByteCount))
            _ = clearBytes(UnsafeMutableRawPointer(output.baseAddress!), outputByteCount, 0, outputByteCount)
            return key
        }
    }
}

extension HKDF {
    public static func deriveKey(
        inputKeyMaterial: SymmetricKey, salt: RawSpan? = nil, info: RawSpan? = nil,
        output outputKey: inout OutputRawSpan
    ) {
        let code = extract(inputKeyMaterial: inputKeyMaterial, salt: salt)
        code.withUnsafeBytes { bytes in
            fill(&outputKey, from: SymmetricKey(data: bytes), info: copy(info))
        }
    }

    public static func extract(inputKeyMaterial: SymmetricKey, salt: RawSpan?) -> HashedAuthenticationCode<H> {
        let saltBytes: Data? = salt == nil ? nil : copy(salt)
        return extract(inputKeyMaterial: inputKeyMaterial, salt: saltBytes)
    }

    public static func expand(pseudoRandomKey prk: RawSpan, info: RawSpan?, into output: inout OutputRawSpan) {
        let key = prk.withUnsafeBytes { bytes in SymmetricKey(data: bytes) }
        fill(&output, from: key, info: copy(info))
    }

    private static func copy(_ span: RawSpan?) -> Data {
        guard let span else { return Data() }
        return span.withUnsafeBytes { bytes in Data(bytes) }
    }

    private static func fill(_ output: inout OutputRawSpan, from key: SymmetricKey, info: Data) {
        output.withUnsafeMutableBytes { buffer, initialized in
            let room = buffer.count - initialized
            guard room > 0, let start = buffer.baseAddress else { return }
            let derived = key.withUnsafeBytes { expand(pseudoRandomKey: $0, info: info, outputByteCount: room) }
            derived.withUnsafeBytes { bytes in
                (start + initialized).copyMemory(from: bytes.baseAddress!, byteCount: room)
            }
            initialized = buffer.count
        }
    }
}

public struct SharedSecret: ContiguousBytes, Sendable {
    let key: SymmetricKey

    public func withUnsafeBytes<Result>(_ body: (UnsafeRawBufferPointer) throws -> Result) rethrows -> Result {
        try key.withUnsafeBytes(body)
    }

    public func x963DerivedSymmetricKey<H: HashFunction, Info: DataProtocol>(
        using hashFunction: H.Type, sharedInfo: Info, outputByteCount: Int
    ) -> SymmetricKey {
        precondition(outputByteCount >= 0 && outputByteCount <= Int(UInt32.max) * H.Digest.byteCount)
        var input = H()
        withUnsafeBytes { input.update(bufferPointer: $0) }
        var position = 0
        return withUnsafeTemporaryAllocation(of: UInt8.self, capacity: max(outputByteCount, 1)) { output in
            while position < outputByteCount {
                var hash = input
                var counter = UInt32(position / H.Digest.byteCount + 1).bigEndian
                Swift.withUnsafeBytes(of: &counter) { hash.update(bufferPointer: $0) }
                hash.update(data: sharedInfo)
                let count = min(outputByteCount - position, H.Digest.byteCount)
                hash.finalize().withUnsafeBytes { bytes in
                    UnsafeMutableRawPointer(output.baseAddress! + position).copyMemory(
                        from: bytes.baseAddress!, byteCount: count
                    )
                }
                position += count
            }
            let key = SymmetricKey(data: UnsafeRawBufferPointer(start: output.baseAddress, count: outputByteCount))
            _ = clearBytes(UnsafeMutableRawPointer(output.baseAddress!), outputByteCount, 0, outputByteCount)
            return key
        }
    }

    public func hkdfDerivedSymmetricKey<H: HashFunction, Salt: DataProtocol, Info: DataProtocol>(
        using hashFunction: H.Type, salt: Salt, sharedInfo: Info, outputByteCount: Int
    ) -> SymmetricKey {
        HKDF<H>.deriveKey(inputKeyMaterial: key, salt: salt, info: sharedInfo, outputByteCount: outputByteCount)
    }
}

extension SharedSecret: Equatable {
    public static func == (lhs: Self, rhs: Self) -> Bool {
        sameBytes(lhs, rhs)
    }

    public static func == <Bytes: DataProtocol>(lhs: Self, rhs: Bytes) -> Bool {
        sameBytes(lhs, Data(rhs))
    }
}

extension SharedSecret: Hashable {
    public func hash(into hasher: inout Hasher) {
        withUnsafeBytes { hasher.combine(bytes: $0) }
    }
}

extension SharedSecret: CustomStringConvertible {
    public var description: String { "SharedSecret: " + hexadecimal(self) }
}
