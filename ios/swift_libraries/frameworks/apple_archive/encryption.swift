// Sets up an encrypted archive and opens streams that encrypt or decrypt it.
//
// Used by games that read or write encrypted Apple archives.
// Uses the C encryption context and stream calls.
//
// Main parts, in order: C calls, the context, its choices, its settings, and streams.

import Darwin
import Foundation

@_silgen_name("AEAContextCreateWithProfile")
private func aeaContext(_ profile: UInt32) -> OpaquePointer?
@_silgen_name("AEAContextCreateWithEncryptedStream")
private func aeaReadContext(_ stream: OpaquePointer) -> OpaquePointer?
@_silgen_name("AEAContextDestroy")
private func aeaDestroy(_ context: OpaquePointer)
@_silgen_name("AEAContextGetFieldUInt")
private func aeaNumber(_ context: OpaquePointer, _ field: UInt32) -> UInt64
@_silgen_name("AEAContextSetFieldUInt")
private func aeaSetNumber(_ context: OpaquePointer, _ field: UInt32, _ value: UInt64) -> Int32
@_silgen_name("AEAContextGetFieldBlob")
private func aeaBlob(
    _ context: OpaquePointer, _ field: UInt32, _ form: UInt32, _ capacity: Int,
    _ buffer: UnsafeMutablePointer<UInt8>?, _ size: UnsafeMutablePointer<Int>
) -> Int32
@_silgen_name("AEAContextSetFieldBlob")
private func aeaSetBlob(
    _ context: OpaquePointer, _ field: UInt32, _ form: UInt32, _ buffer: UnsafePointer<UInt8>?, _ size: Int
) -> Int32
@_silgen_name("AEAContextGenerateFieldBlob")
private func aeaGenerate(_ context: OpaquePointer, _ field: UInt32) -> Int32
@_silgen_name("AEAContextDecryptAttributes")
private func aeaDecryptAttributes(_ context: OpaquePointer) -> Int32
@_silgen_name("AEAEncryptionOutputStreamOpen")
private func aeaEncryptionStream(
    _ target: OpaquePointer, _ context: OpaquePointer, _ flags: UInt64, _ threads: Int32
) -> OpaquePointer?
@_silgen_name("AEAEncryptionOutputStreamOpenExisting")
private func aeaAppendingStream(
    _ target: OpaquePointer, _ context: OpaquePointer, _ flags: UInt64, _ threads: Int32
) -> OpaquePointer?
@_silgen_name("AEADecryptionInputStreamOpen")
private func aeaDecryptionStream(
    _ source: OpaquePointer, _ context: OpaquePointer, _ flags: UInt64, _ threads: Int32
) -> OpaquePointer?
@_silgen_name("AEADecryptionRandomAccessInputStreamOpen")
private func aeaRandomAccessStream(
    _ source: OpaquePointer, _ context: OpaquePointer, _ limit: Int, _ flags: UInt64, _ threads: Int32
) -> OpaquePointer?
@_silgen_name("AEAStreamSign")
private func aeaSign(_ stream: OpaquePointer, _ context: OpaquePointer) -> Int32
@_silgen_name("AEAEncryptionOutputStreamCloseAndUpdateContext")
private func aeaClose(_ stream: OpaquePointer, _ context: OpaquePointer) -> Int32

// The numbers of the context's fields.
enum ContextField: UInt32 {
    case profile, signatureMode, encryptionMode, paddingSize, checksumMode, compressionAlgorithm
    case compressionBlockSize, rawSize, containerSize, authData, mainKey, signingPublicKey, signingPrivateKey
    case signatureEncryptionKey, symmetricKey, recipientPublicKey, recipientPrivateKey, password
    case archiveIdentifier
}

public struct AEAContextTraits: _AAObjectTraits {
    public typealias AAType = OpaquePointer
    public static func aaDestroy(_ object: AAType?) {
        if let object { aeaDestroy(object) }
    }
}

public class ArchiveEncryptionContext: _AAObjectWrapper<AEAContextTraits> {
    public init(
        profile: Profile, compressionAlgorithm: ArchiveCompression, compressionBlockSize: Int = 1<<20
    ) {
        guard let context = aeaContext(profile.rawValue) else { fatalError("Could not make the context") }
        super.init(object: context, owned: true)
        self.compressionAlgorithm = compressionAlgorithm
        self.compressionBlockSize = compressionBlockSize
    }

    public init?(from stream: ArchiveByteStream) {
        guard let source = stream.object, let context = aeaReadContext(source) else { return nil }
        super.init(object: context, owned: true)
    }

    func number(_ field: ContextField) -> UInt64 { aeaNumber(object, field.rawValue) }

    func setNumber(_ field: ContextField, _ value: UInt64) {
        _ = aeaSetNumber(object, field.rawValue, value)
    }

    // Form 1 is the X9.63 form of an elliptic curve key; form 0 is the plain bytes.
    func blob(_ field: ContextField, form: UInt32 = 0) -> Data? {
        var size = 0
        guard aeaBlob(object, field.rawValue, form, 0, nil, &size) == 0, size > 0 else { return nil }
        var bytes = [UInt8](repeating: 0, count: size)
        guard aeaBlob(object, field.rawValue, form, bytes.count, &bytes, &size) == 0 else { return nil }
        return Data(bytes.prefix(size))
    }

    func setBlob(_ field: ContextField, _ value: Data?, form: UInt32 = 0) throws {
        let bytes = [UInt8](value ?? Data())
        let status = bytes.withUnsafeBufferPointer {
            aeaSetBlob(object, field.rawValue, form, $0.baseAddress, $0.count)
        }
        if status != 0 { throw ArchiveError.invalidValue }
    }

    func generate(_ field: ContextField) throws {
        if aeaGenerate(object, field.rawValue) != 0 { throw ArchiveError.invalidValue }
    }
}

private func choiceName(_ value: UInt32, _ names: [String]) -> String {
    value < names.count ? names[Int(value)] : "unknown"
}

extension ArchiveEncryptionContext {
    public struct Profile: Equatable, Hashable, RawRepresentable, CustomStringConvertible {
        public var rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }

        public static let hkdf_sha256_hmac__none__ecdsa_p256 = Profile(rawValue: 0)
        public static let hkdf_sha256_aesctr_hmac__symmetric__none = Profile(rawValue: 1)
        public static let hkdf_sha256_aesctr_hmac__symmetric__ecdsa_p256 = Profile(rawValue: 2)
        public static let hkdf_sha256_aesctr_hmac__ecdhe_p256__none = Profile(rawValue: 3)
        public static let hkdf_sha256_aesctr_hmac__ecdhe_p256__ecdsa_p256 = Profile(rawValue: 4)
        public static let hkdf_sha256_aesctr_hmac__scrypt__none = Profile(rawValue: 5)

        public var description: String {
            choiceName(rawValue, [
                "hkdf_sha256_hmac__none__ecdsa_p256", "hkdf_sha256_aesctr_hmac__symmetric__none",
                "hkdf_sha256_aesctr_hmac__symmetric__ecdsa_p256",
                "hkdf_sha256_aesctr_hmac__ecdhe_p256__none",
                "hkdf_sha256_aesctr_hmac__ecdhe_p256__ecdsa_p256", "hkdf_sha256_aesctr_hmac__scrypt__none",
            ])
        }
    }

    public struct SignatureMode: Equatable, Hashable, RawRepresentable, CustomStringConvertible {
        public var rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }
        public static let none = SignatureMode(rawValue: 0)
        public static let ecdsa_p256 = SignatureMode(rawValue: 1)
        public var description: String { choiceName(rawValue, ["none", "ecdsa_p256"]) }
    }

    public struct EncryptionMode: Equatable, Hashable, RawRepresentable, CustomStringConvertible {
        public var rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }
        public static let none = EncryptionMode(rawValue: 0)
        public static let symmetric = EncryptionMode(rawValue: 1)
        public static let ecdhe_p256 = EncryptionMode(rawValue: 2)
        public static let scrypt = EncryptionMode(rawValue: 3)
        public var description: String { choiceName(rawValue, ["none", "symmetric", "ecdhe_p256", "scrypt"]) }
    }

    public struct ChecksumMode: Equatable, Hashable, RawRepresentable, CustomStringConvertible {
        public var rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }
        public static let none = ChecksumMode(rawValue: 0)
        public static let murmurhash64 = ChecksumMode(rawValue: 1)
        public static let sha256 = ChecksumMode(rawValue: 2)
        public var description: String { choiceName(rawValue, ["none", "murmurhash64", "sha256"]) }
    }

    public var profile: Profile { Profile(rawValue: UInt32(truncatingIfNeeded: number(.profile))) }

    public var signatureMode: SignatureMode {
        SignatureMode(rawValue: UInt32(truncatingIfNeeded: number(.signatureMode)))
    }

    public var encryptionMode: EncryptionMode {
        EncryptionMode(rawValue: UInt32(truncatingIfNeeded: number(.encryptionMode)))
    }

    public var paddingSize: Int {
        get { Int(truncatingIfNeeded: number(.paddingSize)) }
        set(value) { setNumber(.paddingSize, UInt64(value)) }
    }

    public var checksumMode: ChecksumMode {
        get { ChecksumMode(rawValue: UInt32(truncatingIfNeeded: number(.checksumMode))) }
        set(value) { setNumber(.checksumMode, UInt64(value.rawValue)) }
    }

    public var compressionAlgorithm: ArchiveCompression {
        get { ArchiveCompression(rawValue: UInt32(truncatingIfNeeded: number(.compressionAlgorithm))) }
        set(value) { setNumber(.compressionAlgorithm, UInt64(value.rawValue)) }
    }

    public var compressionBlockSize: Int {
        get { Int(truncatingIfNeeded: number(.compressionBlockSize)) }
        set(value) { setNumber(.compressionBlockSize, UInt64(value)) }
    }

    public var rawSize: Int { Int(truncatingIfNeeded: number(.rawSize)) }
    public var containerSize: Int { Int(truncatingIfNeeded: number(.containerSize)) }

    public var password: String? {
        get { blob(.password).map { String(decoding: $0, as: UTF8.self) } }
        set(s) { try? setBlob(.password, s.map { Data($0.utf8) }) }
    }

    public func generatePassword() throws -> String {
        try generate(.password)
        guard let password else { throw ArchiveError.invalidValue }
        return password
    }

    public func setPassword(_ password: String) throws {
        try setBlob(.password, Data(password.utf8))
    }

    public var authData: Data? {
        get { blob(.authData) }
        set(data) { try? setBlob(.authData, data) }
    }

    public var archiveIdentifier: Data? { blob(.archiveIdentifier) }

    public static func sign(
        encryptedStream: ArchiveByteStream, encryptionContext context: ArchiveEncryptionContext
    ) throws {
        if aeaSign(try encryptedStream.opened(), context.object) != 0 { throw ArchiveError.ioError }
    }

    public func decryptAttributes() -> Bool { aeaDecryptAttributes(object) == 0 }
}

private func wrapped(_ object: OpaquePointer?) -> ArchiveByteStream? {
    object.map { ArchiveByteStream(object: $0, owned: true) }
}

extension ArchiveByteStream {
    public static func encryptionStream(
        writingTo encryptedStream: ArchiveByteStream, encryptionContext context: ArchiveEncryptionContext,
        flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveByteStream? {
        guard let target = try? encryptedStream.opened() else { return nil }
        return wrapped(aeaEncryptionStream(target, context.object, flags.rawValue, Int32(threadCount)))
    }

    public static func encryptionStream(
        appendingTo encryptedStream: ArchiveByteStream, encryptionContext context: ArchiveEncryptionContext,
        flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveByteStream? {
        guard let target = try? encryptedStream.opened() else { return nil }
        return wrapped(aeaAppendingStream(target, context.object, flags.rawValue, Int32(threadCount)))
    }

    public static func decryptionStream(
        readingFrom encryptedStream: ArchiveByteStream, encryptionContext context: ArchiveEncryptionContext,
        flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveByteStream? {
        guard let source = try? encryptedStream.opened() else { return nil }
        return wrapped(aeaDecryptionStream(source, context.object, flags.rawValue, Int32(threadCount)))
    }

    public static func randomAccessDecryptionStream(
        readingFrom encryptedStream: ArchiveByteStream, encryptionContext context: ArchiveEncryptionContext,
        allocationLimit: Int = Int.max, flags: ArchiveFlags = [], threadCount: Int = 0
    ) -> ArchiveByteStream? {
        guard let source = try? encryptedStream.opened() else { return nil }
        return wrapped(aeaRandomAccessStream(
            source, context.object, allocationLimit, flags.rawValue, Int32(threadCount)))
    }

    public func close(updatingContext context: ArchiveEncryptionContext) throws {
        guard let stream = object else { return }
        object = nil
        if aeaClose(stream, context.object) != 0 { throw ArchiveError.ioError }
    }
}
