// Fills a header from a file on disk, with the fields a key set asks for.
//
// Used by games that build archives one entry at a time.
// Uses the file's status, its link target, and CommonCrypto for content hashes.
//
// Main parts, in order: the initializer, file fields, and content hashes.

import CommonCrypto
import Darwin
import System

extension ArchiveHeader {
    public convenience init?(keySet: FieldKeySet, directory: FilePath, path: FilePath, flags: ArchiveFlags) {
        let full = directory.string.isEmpty ? path.string : directory.string + "/" + path.string
        var status = stat()
        guard lstat(full, &status) == 0, let header = aaNewHeader() else { return nil }
        self.init(header: header, owned: true)
        for key in Array(keySet) {
            appendField(key, of: status, at: full, storedAs: path.string, in: directory.string, flags: flags)
        }
    }

    private func appendField(
        _ key: FieldKey, of status: stat, at full: String, storedAs path: String, in directory: String,
        flags: ArchiveFlags
    ) {
        let mode = status.st_mode & S_IFMT
        let regular = mode == S_IFREG
        switch key.description {
        case "TYP":
            let kinds: [mode_t: EntryType] = [
                S_IFREG: .regularFile, S_IFDIR: .directory, S_IFLNK: .link, S_IFIFO: .fifo,
                S_IFCHR: .characterSpecial, S_IFBLK: .blockSpecial, S_IFSOCK: .socket,
            ]
            if let kind = kinds[mode] { append(.uint(key: key, value: UInt64(kind.rawValue))) }
        case "PAT":
            append(.string(key: key, value: path))
        case "LNK":
            guard mode == S_IFLNK else { return }
            let capacity = Int(PATH_MAX)
            var target = [CChar](repeating: 0, count: capacity)
            let length = readlink(full, &target, capacity)
            guard length >= 0 else { return }
            let bytes = target.prefix(length).map { UInt8(bitPattern: $0) }
            append(.string(key: key, value: String(decoding: bytes, as: UTF8.self)))
        case "DEV":
            if mode == S_IFCHR || mode == S_IFBLK {
                append(.uint(key: key, value: UInt64(truncatingIfNeeded: status.st_rdev)))
            }
        case "UID":
            append(.uint(key: key, value: UInt64(status.st_uid)))
        case "GID":
            append(.uint(key: key, value: UInt64(status.st_gid)))
        case "MOD":
            append(.uint(key: key, value: UInt64(status.st_mode & 0o7777)))
        case "FLG":
            append(.uint(key: key, value: UInt64(status.st_flags)))
        case "MTM":
            append(.timespec(key: key, value: status.st_mtimespec))
        case "CTM":
            append(.timespec(key: key, value: status.st_ctimespec))
        case "BTM":
            append(.timespec(key: key, value: status.st_birthtimespec))
        case "SIZ":
            if regular { append(.uint(key: key, value: UInt64(status.st_size))) }
        case "DAT":
            if regular { append(.blob(key: key, size: UInt64(status.st_size))) }
        case "XAT":
            guard let attributes = aaPathAttributes(directory, path, flags.rawValue) else { return }
            if aaAttributeCount(attributes) > 0 {
                append(.blob(key: key, size: UInt64(aaAttributesSize(attributes))))
            }
            aaDestroyAttributes(attributes)
        default:
            appendHash(key, of: regular ? full : nil)
        }
    }

    private func appendHash(_ key: FieldKey, of file: String?) {
        let functions: [String: ArchiveHash] = [
            "CKS": .crc32, "SH1": .sha1, "SH2": .sha256, "SH3": .sha384, "SH5": .sha512,
        ]
        guard let function = functions[key.description], let file, let bytes = fileBytes(file) else { return }
        var digest = [UInt8](repeating: 0, count: function.size)
        let count = CC_LONG(truncatingIfNeeded: bytes.count)
        bytes.withUnsafeBytes { source in
            switch function {
            case .sha1: _ = CC_SHA1(source.baseAddress, count, &digest)
            case .sha256: _ = CC_SHA256(source.baseAddress, count, &digest)
            case .sha384: _ = CC_SHA384(source.baseAddress, count, &digest)
            case .sha512: _ = CC_SHA512(source.baseAddress, count, &digest)
            default: digest = withUnsafeBytes(of: fileChecksum(source).littleEndian) { Array($0) }
            }
        }
        append(.hash(key: key, hashFunction: function, value: ContiguousArray(digest)))
    }

    private func fileBytes(_ path: String) -> [UInt8]? {
        let descriptor = open(path, O_RDONLY)
        guard descriptor >= 0 else { return nil }
        defer { close(descriptor) }
        var bytes: [UInt8] = []
        let capacity = 1 << 16
        var chunk = [UInt8](repeating: 0, count: capacity)
        while true {
            let count = read(descriptor, &chunk, capacity)
            if count < 0 { return nil }
            if count == 0 { return bytes }
            bytes.append(contentsOf: chunk.prefix(count))
        }
    }

    // The POSIX `cksum` value, which covers the bytes and then their count.
    private func fileChecksum(_ bytes: UnsafeRawBufferPointer) -> UInt32 {
        var sum: UInt32 = 0
        func add(_ byte: UInt8) {
            sum ^= UInt32(byte) << 24
            for _ in 0..<8 { sum = sum & 0x8000_0000 != 0 ? (sum << 1) ^ 0x04C1_1DB7 : sum << 1 }
        }
        for byte in bytes { add(byte) }
        var length = bytes.count
        while length > 0 {
            add(UInt8(truncatingIfNeeded: length))
            length >>= 8
        }
        return ~sum
    }
}
