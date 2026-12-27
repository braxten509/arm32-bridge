// Wraps a key for transport and unwraps it after checking its integrity.
//
// Used by games that move symmetric keys between devices.
// Uses the Rust AES key-wrap operations.
//
// Main parts, in order: the C call, wrapping, and unwrapping.

import Foundation

@_silgen_name("gamebridge_crypto_key_wrap")
private func keyWrap(
    _ opening: UInt32, _ key: UnsafeRawPointer?, _ keyCount: Int, _ input: UnsafeRawPointer?,
    _ inputCount: Int, _ output: UnsafeMutableRawPointer?
) -> Int32

extension AES {
    public enum KeyWrap: Sendable {
        public static func wrap(_ keyToWrap: SymmetricKey, using kek: SymmetricKey) throws -> Data {
            let count = keyToWrap.bitCount / 8
            try validate(kek, inputCount: count, minimum: 16)
            var wrapped = Data(count: count + 8)
            let status = wrapped.withUnsafeMutableBytes { output in
                run(opening: false, key: kek, input: keyToWrap, output: output.baseAddress!)
            }
            guard status == 0 else { throw CryptoKitError.wrapFailure }
            return wrapped
        }

        public static func unwrap<WrappedKey: DataProtocol>(
            _ wrappedKey: WrappedKey, using kek: SymmetricKey
        ) throws -> SymmetricKey {
            try validate(kek, inputCount: wrappedKey.count, minimum: 24)
            let count = wrappedKey.count - 8
            return try withUnsafeTemporaryAllocation(of: UInt8.self, capacity: count) { output in
                let destination = UnsafeMutableRawPointer(output.baseAddress!)
                defer { _ = clearBytes(destination, count, 0, count) }
                let status = run(opening: true, key: kek, input: Data(wrappedKey), output: destination)
                guard status == 0 else { throw CryptoKitError.unwrapFailure }
                return SymmetricKey(data: UnsafeRawBufferPointer(output))
            }
        }

        private static func validate(_ key: SymmetricKey, inputCount: Int, minimum: Int) throws {
            guard [128, 192, 256].contains(key.bitCount) else { throw CryptoKitError.incorrectKeySize }
            guard inputCount >= minimum, inputCount.isMultiple(of: 8) else {
                throw CryptoKitError.incorrectParameterSize
            }
        }

        private static func run(
            opening: Bool, key: SymmetricKey, input: some ContiguousBytes, output: UnsafeMutableRawPointer
        ) -> Int32 {
            key.withUnsafeBytes { keyBytes in
                input.withUnsafeBytes { inputBytes in
                    keyWrap(
                        opening ? 1 : 0, keyBytes.baseAddress, keyBytes.count,
                        inputBytes.baseAddress, inputBytes.count, output
                    )
                }
            }
        }
    }
}
