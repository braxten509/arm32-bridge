// Passes each stream message to the game's filter with the matching Swift value.
//
// Used by the archive streams that take a filter.
// Uses the C message callback.
//
// Main parts, in order: entry attributes, filter data, the filter box, and the C callback.

import Darwin
import System

extension ArchiveHeader {
    // Attributes about to be applied to an extracted file, lent by the C side as header fields.
    public class EntryAttributes {
        private let header: ArchiveHeader

        init(header: ArchiveHeader) { self.header = header }

        private func number(_ name: String) -> UInt32? {
            guard case .uint(_, let value)? = header.field(forKey: FieldKey(name)) else { return nil }
            return UInt32(truncatingIfNeeded: value)
        }

        private func time(_ name: String) -> timespec? {
            guard case .timespec(_, let value)? = header.field(forKey: FieldKey(name)) else { return nil }
            return value
        }

        private func replace(_ name: String, with field: Field?) {
            let index = header.fieldKey.firstIndex(of: FieldKey(name))
            switch (index, field) {
            case (let index?, let field?): header[index] = field
            case (let index?, nil): _ = header.remove(at: index)
            case (nil, let field?): header.append(field)
            case (nil, nil): break
            }
        }

        private func setNumber(_ name: String, _ value: UInt32?) {
            replace(name, with: value.map { .uint(key: FieldKey(name), value: UInt64($0)) })
        }

        private func setTime(_ name: String, _ value: timespec?) {
            replace(name, with: value.map { .timespec(key: FieldKey(name), value: $0) })
        }

        public var uid: UInt32? {
            get { number("UID") }
            set { setNumber("UID", newValue) }
        }

        public var gid: UInt32? {
            get { number("GID") }
            set { setNumber("GID", newValue) }
        }

        public var flg: UInt32? {
            get { number("FLG") }
            set { setNumber("FLG", newValue) }
        }

        public var mod: UInt32? {
            get { number("MOD") }
            set { setNumber("MOD", newValue) }
        }

        public var mtm: timespec? {
            get { time("MTM") }
            set { setTime("MTM", newValue) }
        }

        public var ctm: timespec? {
            get { time("CTM") }
            set { setTime("CTM", newValue) }
        }

        public var btm: timespec? {
            get { time("BTM") }
            set { setTime("BTM", newValue) }
        }
    }

    public enum EntryFilterData {
        case header(ArchiveHeader)
        case entryAttributes(EntryAttributes)
        case entryXAT(EntryXATBlob)
    }

    public typealias EntryFilter = (EntryMessage, FilePath, EntryFilterData?) -> EntryMessageStatus

    public class _EntryFilterWrapper {
        let filter: EntryFilter

        init(_ filter: @escaping EntryFilter) { self.filter = filter }

        // The pointer the C side gets; the stream keeps the object alive.
        var context: UnsafeMutableRawPointer { Unmanaged.passUnretained(self).toOpaque() }
    }
}

let entryFilterCallback: MessageCallback = { context, message, path, data in
    guard let context else { return 0 }
    let wrapper = Unmanaged<ArchiveHeader._EntryFilterWrapper>.fromOpaque(context).takeUnretainedValue()
    let kind = ArchiveHeader.EntryMessage(rawValue: message)
    var value: ArchiveHeader.EntryFilterData?
    if let data {
        let object = OpaquePointer(data)
        switch kind {
        case .extractAttributes:
            value = .entryAttributes(.init(header: ArchiveHeader(header: object, owned: false)))
        case .extractXAT:
            value = .entryXAT(ArchiveHeader.EntryXATBlob(attributes: object, owned: false))
        case .extractACL:
            break
        default:
            value = .header(ArchiveHeader(header: object, owned: false))
        }
    }
    return wrapper.filter(kind, FilePath(path.map { String(cString: $0) } ?? ""), value).rawValue
}
