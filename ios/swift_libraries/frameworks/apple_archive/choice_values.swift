// Names the archive's flags, hashes, compression kinds, entry kinds and filter answers.
//
// Used by headers, streams and filters.
// Uses the Compression library's numbers for compression kinds.
//
// Main parts, in order: flags, hashes, compression, and the header's choice types.

import Compression

public struct ArchiveFlags: Hashable, OptionSet {
    public var rawValue: UInt64
    public init() { rawValue = 0 }
    public init(rawValue: UInt64) { self.rawValue = rawValue }

    // The low two bits hold how much to say.
    public static var ignoreOperationNotPermitted: Self { Self(rawValue: 1 << 2) }
    public static var archiveDeduplicateData: Self { Self(rawValue: 1 << 3) }
    public static var replaceAttributes: Self { Self(rawValue: 1 << 4) }
    public static var extractNoAutoDeduplicate: Self { Self(rawValue: 1 << 5) }
    public static var extractNoAutoSparse: Self { Self(rawValue: 1 << 6) }
    public static func verbosity(level: Int) -> Self { Self(rawValue: UInt64(min(max(level, 0), 3))) }
}

public struct ArchiveHash: Equatable, Hashable, RawRepresentable, CustomStringConvertible {
    public var rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }

    public static let crc32 = ArchiveHash(rawValue: 1)
    public static let sha1 = ArchiveHash(rawValue: 2)
    public static let sha256 = ArchiveHash(rawValue: 3)
    public static let sha384 = ArchiveHash(rawValue: 4)
    public static let sha512 = ArchiveHash(rawValue: 5)

    public var size: Int {
        let sizes = [0, 4, 20, 32, 48, 64]
        return rawValue < sizes.count ? sizes[Int(rawValue)] : 0
    }

    public static let maxSize = 64

    public var description: String {
        let names = ["none", "crc32", "sha1", "sha256", "sha384", "sha512"]
        return rawValue < names.count ? names[Int(rawValue)] : "unknown"
    }
}

public struct ArchiveCompression: Equatable, Hashable, RawRepresentable, CustomStringConvertible {
    public typealias RawValue = UInt32
    public var rawValue: RawValue
    public init(rawValue: UInt32) { self.rawValue = rawValue }
    public init(algo: Algorithm) { rawValue = algo.rawValue.rawValue }

    public static let none = ArchiveCompression(rawValue: 0)
    public static let lz4 = ArchiveCompression(rawValue: 0x100)
    public static let zlib = ArchiveCompression(rawValue: 0x205)
    public static let lzma = ArchiveCompression(rawValue: 0x306)
    public static let lzfse = ArchiveCompression(rawValue: 0x801)
    public static let lzbitmap = ArchiveCompression(rawValue: 0x702)
    public static let lzraven = ArchiveCompression(rawValue: 0x900)

    public var description: String {
        switch self {
        case .none: return "none"
        case .lz4: return "lz4"
        case .zlib: return "zlib"
        case .lzma: return "lzma"
        case .lzfse: return "lzfse"
        case .lzbitmap: return "lzbitmap"
        case .lzraven: return "lzraven"
        default: return "unknown"
        }
    }
}

private func name(_ value: Int, in names: [String]) -> String {
    names.indices.contains(value) ? names[value] : "unknown"
}

extension ArchiveHeader {
    public struct EntryType: Equatable, Hashable, RawRepresentable, CustomStringConvertible {
        public var rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }
        private init(_ letter: Unicode.Scalar) { rawValue = letter.value }

        public static let regularFile = EntryType("F")
        public static let directory = EntryType("D")
        public static let link = EntryType("L")
        public static let fifo = EntryType("P")
        public static let characterSpecial = EntryType("C")
        public static let blockSpecial = EntryType("B")
        public static let socket = EntryType("S")
        public static let whiteout = EntryType("W")
        public static let door = EntryType("R")
        public static let port = EntryType("T")
        public static let metadata = EntryType("M")

        public var description: String { Unicode.Scalar(rawValue).map { String($0) } ?? "unknown" }
    }

    public struct EntryMessage: Equatable, Hashable, RawRepresentable, CustomStringConvertible {
        public var rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }

        public static let searchPruneDirectory = EntryMessage(rawValue: 1)
        public static let searchExclude = EntryMessage(rawValue: 2)
        public static let searchFail = EntryMessage(rawValue: 3)
        public static let extractBegin = EntryMessage(rawValue: 4)
        public static let extractEnd = EntryMessage(rawValue: 5)
        public static let extractFail = EntryMessage(rawValue: 6)
        public static let extractAttributes = EntryMessage(rawValue: 7)
        public static let extractXAT = EntryMessage(rawValue: 8)
        public static let extractACL = EntryMessage(rawValue: 9)
        public static let convertExclude = EntryMessage(rawValue: 10)
        public static let encodeScanning = EntryMessage(rawValue: 11)
        public static let encodeWriting = EntryMessage(rawValue: 12)
        public static let decodeReading = EntryMessage(rawValue: 13)
        public static let processExclude = EntryMessage(rawValue: 14)

        public var description: String {
            name(Int(rawValue), in: [
                "unknown", "searchPruneDirectory", "searchExclude", "searchFail", "extractBegin", "extractEnd",
                "extractFail", "extractAttributes", "extractXAT", "extractACL", "convertExclude",
                "encodeScanning", "encodeWriting", "decodeReading", "processExclude",
            ])
        }
    }

    public struct EntryMessageStatus: Equatable, Hashable, RawRepresentable, CustomStringConvertible {
        public var rawValue: Int32
        public init(rawValue: Int32) { self.rawValue = rawValue }

        public static let ok = EntryMessageStatus(rawValue: 0)
        public static let skip = EntryMessageStatus(rawValue: 1)
        public static let cancel = EntryMessageStatus(rawValue: -1)

        public var description: String {
            switch self {
            case .ok: return "ok"
            case .skip: return "skip"
            case .cancel: return "cancel"
            default: return "unknown"
            }
        }
    }

    public struct FieldType: Equatable, Hashable, RawRepresentable, CustomStringConvertible {
        public var rawValue: UInt32
        public init(rawValue: UInt32) { self.rawValue = rawValue }

        public static let flag = FieldType(rawValue: 0)
        public static let uint = FieldType(rawValue: 1)
        public static let string = FieldType(rawValue: 2)
        public static let hash = FieldType(rawValue: 3)
        public static let timespec = FieldType(rawValue: 4)
        public static let blob = FieldType(rawValue: 5)

        public var description: String {
            name(Int(rawValue), in: ["flag", "uint", "string", "hash", "timespec", "blob"])
        }
    }
}
