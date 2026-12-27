// Owns the C objects behind the archive classes and names the errors.
//
// Used by every archive class.
// Uses each object's C destroy call.
//
// Main parts, in order: errors, traits, wrappers, and encodable values.

@_exported import AppleArchive

public enum ArchiveError: Hashable, Error {
    case ioError
    case invalidValue
}

public protocol _AAObjectTraits {
    associatedtype AAType
    static func aaDestroy(_: AAType?)
}

public struct _AAHeaderTraits: _AAObjectTraits {
    public typealias AAType = OpaquePointer
    public static func aaDestroy(_ object: AAType?) {
        if let object { aaDestroyHeader(object) }
    }
}

public struct _AAFieldKeySetTraits: _AAObjectTraits {
    public typealias AAType = OpaquePointer
    public static func aaDestroy(_ object: AAType?) {
        if let object { aaDestroyKeySet(object) }
    }
}

public struct _AAEntryXATBlobTraits: _AAObjectTraits {
    public typealias AAType = OpaquePointer
    public static func aaDestroy(_ object: AAType?) {
        if let object { aaDestroyAttributes(object) }
    }
}

public struct _AAByteStreamTraits: _AAObjectTraits {
    public typealias AAType = OpaquePointer
    public static func aaDestroy(_ object: AAType?) {
        if let object { aaClose(object) }
    }
}

public struct _AAArchiveStreamTraits: _AAObjectTraits {
    public typealias AAType = OpaquePointer
    public static func aaDestroy(_ object: AAType?) {
        if let object { aaCloseArchive(object) }
    }
}

public class _AAObjectWrapper<T: _AAObjectTraits> {
    public typealias AAType = T.AAType
    let object: AAType
    private let owned: Bool

    public init(object aaObject: AAType, owned aaObjectOwned: Bool) {
        object = aaObject
        owned = aaObjectOwned
    }

    deinit {
        if owned { T.aaDestroy(object) }
    }
}

public class _AAOptionalObjectWrapper<T: _AAObjectTraits> {
    public typealias AAType = T.AAType
    var object: AAType?
    private let owned: Bool

    public init(object aaObject: AAType?, owned aaObjectOwned: Bool) {
        object = aaObject
        owned = aaObjectOwned
    }

    deinit {
        if owned { T.aaDestroy(object) }
    }
}

public class _AAOptionalObjectWrapperWithFilter<T: _AAObjectTraits> {
    public typealias AAType = T.AAType
    var object: AAType?
    private let owned: Bool
    // Kept so the C side's pointer to it stays good while the stream lives.
    let filter: ArchiveHeader._EntryFilterWrapper?

    public init(
        object aaObject: AAType?, owned aaObjectOwned: Bool,
        messageProc filter: ArchiveHeader._EntryFilterWrapper? = nil
    ) {
        object = aaObject
        owned = aaObjectOwned
        self.filter = filter
    }

    deinit {
        // The stream is closed here, before the filter it calls is let go.
        if owned { T.aaDestroy(object) }
    }
}

public protocol _AAEncodableProtocol {
    init?(withAAEncodedData data: UnsafeBufferPointer<UInt8>)
    func withAAEncodedData<R>(_ body: (UnsafeBufferPointer<UInt8>) throws -> R) rethrows -> R
}
