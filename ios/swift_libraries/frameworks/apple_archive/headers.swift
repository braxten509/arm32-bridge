// Holds one archive entry's header as a collection of typed fields.
//
// Used by games that read or write Apple archives.
// Uses the C header calls.
//
// Main parts, in order: the header, typed fields, collection access, and field name views.

import Darwin
import System

public class ArchiveHeader: _AAObjectWrapper<_AAHeaderTraits>, _AAEncodableProtocol {
    public required init() {
        guard let header = aaNewHeader() else { fatalError("Could not make an archive header") }
        super.init(object: header, owned: true)
    }

    public init(copying s: ArchiveHeader) {
        guard let header = aaCloneHeader(s.object) else { fatalError("Could not copy an archive header") }
        super.init(object: header, owned: true)
    }

    public required init?(withAAEncodedData data: UnsafeBufferPointer<UInt8>) {
        guard let header = aaDecodedHeader(data.count, data.baseAddress) else { return nil }
        super.init(object: header, owned: true)
    }

    // A header lent by the C side, or one it handed over.
    init(header: OpaquePointer, owned: Bool) {
        super.init(object: header, owned: owned)
    }

    public func withAAEncodedData<R>(_ body: (UnsafeBufferPointer<UInt8>) throws -> R) rethrows -> R {
        try body(UnsafeBufferPointer(start: aaEncodedData(object), count: aaEncodedSize(object)))
    }

    public func field(forKey key: FieldKey) -> Field? {
        let index = aaKeyIndex(object, key.code)
        return index < 0 ? nil : self[Int(index)]
    }
}

extension ArchiveHeader {
    public enum Field {
        case flag(key: FieldKey)
        case uint(key: FieldKey, value: UInt64)
        case string(key: FieldKey, value: String)
        case hash(key: FieldKey, hashFunction: ArchiveHash, value: ContiguousArray<UInt8>)
        case timespec(key: FieldKey, value: timespec)
        case blob(key: FieldKey, size: UInt64, offset: UInt64 = 0)

        public var type: FieldType {
            switch self {
            case .flag: return .flag
            case .uint: return .uint
            case .string: return .string
            case .hash: return .hash
            case .timespec: return .timespec
            case .blob: return .blob
            }
        }

        public var key: FieldKey {
            switch self {
            case .flag(let key), .uint(let key, _), .string(let key, _): return key
            case .hash(let key, _, _), .timespec(let key, _), .blob(let key, _, _): return key
            }
        }
    }

    private func readField(_ index: UInt32) -> Field {
        let key = FieldKey(code: aaFieldKey(object, index))
        switch FieldType(rawValue: UInt32(bitPattern: aaFieldType(object, index))) {
        case .uint:
            var value: UInt64 = 0
            _ = aaNumber(object, index, &value)
            return .uint(key: key, value: value)
        case .string:
            var length = 0
            _ = aaString(object, index, 0, nil, &length)
            var bytes = [CChar](repeating: 0, count: length + 1)
            _ = aaString(object, index, bytes.count, &bytes, &length)
            let text = bytes.prefix(length).map { UInt8(bitPattern: $0) }
            return .string(key: key, value: String(decoding: text, as: UTF8.self))
        case .hash:
            var function: UInt32 = 0
            var bytes = [UInt8](repeating: 0, count: ArchiveHash.maxSize)
            _ = aaHash(object, index, bytes.count, &function, &bytes)
            let hash = ArchiveHash(rawValue: function)
            return .hash(key: key, hashFunction: hash, value: ContiguousArray(bytes.prefix(hash.size)))
        case .timespec:
            var value = Darwin.timespec()
            _ = withUnsafeMutableBytes(of: &value) { aaTimespec(object, index, $0.baseAddress!) }
            return .timespec(key: key, value: value)
        case .blob:
            var size: UInt64 = 0
            var offset: UInt64 = 0
            _ = aaBlob(object, index, &size, &offset)
            return .blob(key: key, size: size, offset: offset)
        default:
            return .flag(key: key)
        }
    }

    // The C side appends for UInt32.max; any other position must hold a field.
    private func writeField(_ field: Field, at index: UInt32) {
        switch field {
        case .flag(let key):
            aaSetFlag(object, index, key.code)
        case .uint(let key, let value):
            aaSetNumber(object, index, key.code, value)
        case .string(let key, let value):
            aaSetString(object, index, key.code, value, value.utf8.count)
        case .hash(let key, let function, let value):
            precondition(value.count == function.size, "Hash value has the wrong length")
            value.withUnsafeBufferPointer {
                _ = aaSetHash(object, index, key.code, function.rawValue, $0.baseAddress!)
            }
        case .timespec(let key, let value):
            withUnsafeBytes(of: value) {
                _ = aaSetTimespec(object, index, key.code, $0.baseAddress!)
            }
        case .blob(let key, let size, _):
            aaSetBlob(object, index, key.code, size)
        }
    }
}

extension ArchiveHeader: RandomAccessCollection, MutableCollection {
    public var startIndex: Int { 0 }
    public var endIndex: Int { Int(aaFieldCount(object)) }

    public subscript(i: Int) -> Field {
        get {
            precondition(indices.contains(i), "Header field index out of range")
            return readField(UInt32(i))
        }
        set {
            precondition(indices.contains(i), "Header field index out of range")
            writeField(newValue, at: UInt32(i))
        }
    }

    public func removeAll() {
        aaClearHeader(object)
    }

    public func remove(at i: Int) -> Field {
        let field = self[i]
        aaRemoveField(object, UInt32(i))
        return field
    }

    public func append(_ newElement: Field) {
        writeField(newElement, at: UInt32.max)
    }
}

extension ArchiveHeader {
    public struct _FieldTypes: RandomAccessCollection {
        public let base: ArchiveHeader
        public var startIndex: Int { 0 }
        public var endIndex: Int { base.endIndex }
        public subscript(i: Int) -> FieldType { base[i].type }
    }

    public struct _FieldKeys: RandomAccessCollection {
        public let base: ArchiveHeader
        public var startIndex: Int { 0 }
        public var endIndex: Int { base.endIndex }
        public subscript(i: Int) -> FieldKey { base[i].key }

        public func _customIndexOfEquatableElement(_ element: FieldKey) -> Int?? {
            let index = aaKeyIndex(base.object, element.code)
            return .some(index < 0 ? nil : Int(index))
        }
    }

    public var fieldType: _FieldTypes { _FieldTypes(base: self) }
    public var fieldKey: _FieldKeys { _FieldKeys(base: self) }

    public var entryType: EntryType? {
        guard case .uint(_, let value)? = field(forKey: FieldKey("TYP")) else { return nil }
        return EntryType(rawValue: UInt32(truncatingIfNeeded: value))
    }

    public var entryPath: FilePath? {
        guard case .string(_, let value)? = field(forKey: FieldKey("PAT")) else { return nil }
        return FilePath(value)
    }
}
