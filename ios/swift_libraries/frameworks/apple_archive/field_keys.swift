// Names header fields and keeps ordered sets of those names.
//
// Used by headers and by streams that choose which fields to store.
// Uses the C field key set calls.
//
// Main parts, in order: field keys, key sets, set operations, and collection access.

extension ArchiveHeader {
    public struct FieldKey: Equatable, Hashable, CustomStringConvertible {
        // Three letters packed as the C key holds them.
        let code: UInt32

        init(code: UInt32) { self.code = code }

        public init(_ key: String) {
            var code: UInt32 = 0
            for (position, byte) in key.utf8.prefix(3).enumerated() {
                code |= UInt32(byte) << (8 * UInt32(position))
            }
            self.code = code
        }

        public var description: String {
            let bytes = (0..<3).map { UInt8(truncatingIfNeeded: code >> (8 * $0)) }.prefix { $0 != 0 }
            return String(decoding: bytes, as: UTF8.self)
        }
    }

    public final class FieldKeySet: _AAObjectWrapper<_AAFieldKeySetTraits> {
        public required init() {
            guard let keys = aaNewKeySet() else { fatalError("Could not make a field key set") }
            super.init(object: keys, owned: true)
        }

        public init?(_ s: String) {
            guard let keys = aaKeySet(s) else { return nil }
            super.init(object: keys, owned: true)
        }

        public init(copying s: FieldKeySet) {
            guard let keys = aaCloneKeySet(s.object) else { fatalError("Could not copy a field key set") }
            super.init(object: keys, owned: true)
        }

        public static var defaultForArchive: FieldKeySet {
            FieldKeySet("TYP,PAT,LNK,DEV,DAT,UID,GID,MOD,FLG,MTM,CTM,BTM,XAT,ACL") ?? FieldKeySet()
        }

        public static var defaultForManifest: FieldKeySet {
            FieldKeySet("TYP,PAT,LNK,DEV,UID,GID,MOD,FLG,MTM,SIZ,SH2") ?? FieldKeySet()
        }
    }
}

extension ArchiveHeader.FieldKeySet: CustomStringConvertible, RandomAccessCollection, SetAlgebra {
    public typealias Index = Int
    public typealias Element = ArchiveHeader.FieldKey

    public var startIndex: Int { 0 }
    public var endIndex: Int { Int(aaKeyCount(object)) }

    public subscript(i: Int) -> ArchiveHeader.FieldKey {
        precondition(indices.contains(i), "Field key index out of range")
        return ArchiveHeader.FieldKey(code: aaKey(object, UInt32(i)))
    }

    public var isEmpty: Bool { endIndex == 0 }

    public func contains(_ member: ArchiveHeader.FieldKey) -> Bool {
        indices.contains { self[$0] == member }
    }

    @discardableResult public func insert(
        _ newMember: __owned ArchiveHeader.FieldKey
    ) -> (inserted: Bool, memberAfterInsert: ArchiveHeader.FieldKey) {
        if contains(newMember) { return (false, newMember) }
        aaInsertKey(object, newMember.code)
        return (true, newMember)
    }

    @discardableResult public func remove(_ member: ArchiveHeader.FieldKey) -> ArchiveHeader.FieldKey? {
        guard contains(member) else { return nil }
        aaRemoveKey(object, member.code)
        return member
    }

    @discardableResult public func update(
        with newMember: __owned ArchiveHeader.FieldKey
    ) -> ArchiveHeader.FieldKey? {
        insert(newMember).inserted ? nil : newMember
    }

    public func formUnion(_ other: ArchiveHeader.FieldKeySet) {
        for key in Array(other) { insert(key) }
    }

    public func formIntersection(_ other: ArchiveHeader.FieldKeySet) {
        for key in Array(self) where !other.contains(key) { remove(key) }
    }

    public func formSymmetricDifference(_ other: __owned ArchiveHeader.FieldKeySet) {
        for key in Array(other) where remove(key) == nil { insert(key) }
    }

    public func union(_ other: ArchiveHeader.FieldKeySet) -> ArchiveHeader.FieldKeySet {
        let result = ArchiveHeader.FieldKeySet(copying: self)
        result.formUnion(other)
        return result
    }

    public func intersection(_ other: ArchiveHeader.FieldKeySet) -> ArchiveHeader.FieldKeySet {
        let result = ArchiveHeader.FieldKeySet(copying: self)
        result.formIntersection(other)
        return result
    }

    public func symmetricDifference(
        _ other: __owned ArchiveHeader.FieldKeySet
    ) -> ArchiveHeader.FieldKeySet {
        let result = ArchiveHeader.FieldKeySet(copying: self)
        result.formSymmetricDifference(other)
        return result
    }

    public static func == (lhs: ArchiveHeader.FieldKeySet, rhs: ArchiveHeader.FieldKeySet) -> Bool {
        lhs.count == rhs.count && lhs.allSatisfy { rhs.contains($0) }
    }

    public var description: String { map { $0.description }.joined(separator: ",") }
}
