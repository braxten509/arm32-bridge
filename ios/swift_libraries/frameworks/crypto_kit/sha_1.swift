// The SHA1 hash and its result.
//
// Used by games that hash bytes a piece at a time.
// Uses the matching CommonCrypto calls for the hash state.
//
// Main parts, in order: C calls, the hash, and its result.

import Foundation

@_silgen_name("CC_SHA1_Init")
private func startSHA1(_ state: UnsafeMutableRawPointer?) -> Int32

@_silgen_name("CC_SHA1_Update")
private func updateSHA1(_ state: UnsafeMutableRawPointer?, _ bytes: UnsafeRawPointer?, _ count: UInt32) -> Int32

@_silgen_name("CC_SHA1_Final")
private func finishSHA1(_ digest: UnsafeMutableRawPointer?, _ state: UnsafeMutableRawPointer?) -> Int32

extension Insecure {
    public struct SHA1: HashFunction {
        public static let blockByteCount = 64
        public static let byteCount = 20
        public typealias Digest = SHA1Digest

        private var state: [UInt64]

        public init() {
            state = Array(repeating: 0, count: 32)
            precondition(state.withUnsafeMutableBytes { startSHA1($0.baseAddress) } == 1)
        }

        public mutating func update(bufferPointer: UnsafeRawBufferPointer) {
            guard let address = bufferPointer.baseAddress else { return }
            state.withUnsafeMutableBytes { stateBytes in
                var offset = 0
                while offset < bufferPointer.count {
                    let count = min(bufferPointer.count - offset, Int(UInt32.max))
                    let status = updateSHA1(stateBytes.baseAddress, address + offset, UInt32(count))
                    precondition(status == 1)
                    offset += count
                }
            }
        }

        public func finalize() -> Digest {
            var finishedState = state
            var result = Data(count: Self.byteCount)
            finishedState.withUnsafeMutableBytes { stateBytes in
                let status = result.withUnsafeMutableBytes { finishSHA1($0.baseAddress, stateBytes.baseAddress) }
                precondition(status == 1)
            }
            return Digest(storage: result)
        }
    }

    public struct SHA1Digest: Digest {
        public typealias Element = UInt8
        public typealias Iterator = Array<UInt8>.Iterator

        let storage: Data

        public static var byteCount: Int { SHA1.byteCount }
        public var description: String { "SHA1 digest: " + hexadecimal(self) }

        public func withUnsafeBytes<Result>(_ body: (UnsafeRawBufferPointer) throws -> Result) rethrows -> Result {
            try storage.withUnsafeBytes(body)
        }

        public func hash(into hasher: inout Hasher) {
            withUnsafeBytes { hasher.combine(bytes: $0) }
        }
    }
}
