// Holds a file's extended attributes as a collection of names and bytes.
//
// Used by games that keep attributes when they archive or extract files.
// Uses the C extended attribute blob calls.
//
// Main parts, in order: one attribute, the blob, and collection access.

import System

extension ArchiveHeader {
    public class EntryXATBlob: _AAObjectWrapper<_AAEntryXATBlobTraits>, _AAEncodableProtocol {
        public struct ExtendedAttribute: CustomStringConvertible, Equatable, Hashable {
            let key: String
            let data: ContiguousArray<UInt8>

            public var description: String { "\(key): \(data.count) bytes" }

            public init(key: String, data: ContiguousArray<UInt8>) {
                self.key = key
                self.data = data
            }
        }

        public required init() {
            guard let blob = aaNewAttributes() else { fatalError("Could not make extended attributes") }
            super.init(object: blob, owned: true)
        }

        public init?(directory: FilePath, path: FilePath, flags: ArchiveFlags) {
            guard let blob = aaPathAttributes(directory.string, path.string, flags.rawValue) else { return nil }
            super.init(object: blob, owned: true)
        }

        public required init?(withAAEncodedData data: UnsafeBufferPointer<UInt8>) {
            guard let blob = aaDecodedAttributes(data.baseAddress, data.count) else { return nil }
            super.init(object: blob, owned: true)
        }

        init(attributes: OpaquePointer, owned: Bool) {
            super.init(object: attributes, owned: owned)
        }

        public func apply(directory: FilePath, path: FilePath, flags: ArchiveFlags = []) throws {
            if aaApplyAttributes(object, directory.string, path.string, flags.rawValue) < 0 {
                throw ArchiveError.ioError
            }
        }

        public func withAAEncodedData<R>(_ body: (UnsafeBufferPointer<UInt8>) throws -> R) rethrows -> R {
            try body(UnsafeBufferPointer(start: aaAttributesData(object), count: aaAttributesSize(object)))
        }

        private func readAttribute(_ index: UInt32) -> ExtendedAttribute {
            var keyLength = 0
            var size = 0
            _ = aaAttribute(object, index, 0, nil, &keyLength, 0, nil, &size)
            var key = [CChar](repeating: 0, count: keyLength + 1)
            var data = [UInt8](repeating: 0, count: size)
            _ = aaAttribute(object, index, key.count, &key, &keyLength, data.count, &data, &size)
            let name = key.prefix(keyLength).map { UInt8(bitPattern: $0) }
            return ExtendedAttribute(key: String(decoding: name, as: UTF8.self), data: ContiguousArray(data))
        }

        private func add(_ attribute: ExtendedAttribute) {
            attribute.data.withUnsafeBufferPointer {
                _ = aaAppendAttribute(object, attribute.key, $0.baseAddress, $0.count)
            }
        }

        // The C blob only appends, so any other change writes it anew.
        private func rewrite(_ attributes: [ExtendedAttribute]) {
            aaClearAttributes(object)
            for attribute in attributes { add(attribute) }
        }
    }
}

extension ArchiveHeader.EntryXATBlob: RandomAccessCollection, MutableCollection {
    public var startIndex: Int { 0 }
    public var endIndex: Int { Int(aaAttributeCount(object)) }

    public subscript(i: Int) -> ArchiveHeader.EntryXATBlob.ExtendedAttribute {
        get {
            precondition(indices.contains(i), "Extended attribute index out of range")
            return readAttribute(UInt32(i))
        }
        set {
            var attributes = Array(self)
            attributes[i] = newValue
            rewrite(attributes)
        }
    }

    public func removeAll() {
        aaClearAttributes(object)
    }

    public func remove(at i: Int) -> ArchiveHeader.EntryXATBlob.ExtendedAttribute {
        var attributes = Array(self)
        let removed = attributes.remove(at: i)
        rewrite(attributes)
        return removed
    }

    public func append(_ newElement: ArchiveHeader.EntryXATBlob.ExtendedAttribute) {
        add(newElement)
    }
}
