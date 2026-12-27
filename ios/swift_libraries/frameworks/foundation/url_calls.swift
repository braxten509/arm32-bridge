// The newer calls of `URL`: its parts with or without encoding, joining paths, and the usual folders.
//
// Used by: programs, `URL.FormatStyle`, `URLResource`. Uses: `NSURL`, `URLComponents`, `URLComponentAllowedMask`.
// Main parts, in order: `DirectoryHint`, making an address from a file path, the parts, joining, query items, folders.

extension URL {
    /// What is known about a path: whether it names a folder.
    public enum DirectoryHint : Sendable {
        case isDirectory
        case notDirectory
        case checkFileSystem
        case inferFromPath

        /// Whether `path` names a folder. `written` tells whether the path as given ended with a slash.
        fileprivate func names(folder path: String, written: Bool) -> Bool {
            switch self {
            case .isDirectory: true
            case .notDirectory: false
            case .inferFromPath: written
            case .checkFileSystem: URL.isFolder(path)
            }
        }
    }

    /// Whether a folder lies at a path. A link to a folder doesn't count.
    fileprivate static func isFolder(_ path: String) -> Bool {
        var found = stat()
        return !path.isEmpty && lstat(path, &found) == 0 && found.st_mode & S_IFMT == S_IFDIR
    }

    private init(_ made: NSURL) { self = URL._unconditionallyBridgeFromObjectiveC(made) }

    /// Makes a file address from a path. A path that doesn't start with a slash starts at `base`, or at the current
    /// folder.
    public init(filePath path: String, directoryHint: DirectoryHint = .inferFromPath, relativeTo base: URL? = nil) {
        var path = (path as NSString).decomposedStringWithCanonicalMapping.compressingSlashes
        let isAbsolute = path.utf8.first == UInt8(ascii: "/")
        let base = isAbsolute ? nil : base ?? URL.currentDirectory()
        let written = path.utf8.last == UInt8(ascii: "/")
        if path.isEmpty {
            self.init(string: "./", relativeTo: base)!
            return
        }
        let whole = isAbsolute ? path : URL(string: ".", relativeTo: base)!.absoluteURL.path + "/" + path
        let isFolder = directoryHint.names(folder: whole, written: written)
        while path.utf8.count > 1, path.utf8.last == UInt8(ascii: "/") { path.removeLast() }
        if isFolder, path != "/" { path += "/" }
        var encoded = path.encoded(for: .path)
        if isAbsolute {
            self.init(string: "file://" + encoded)!
        } else {
            if let colon = encoded.firstIndex(of: ":"), !encoded[..<colon].contains("/") { encoded = "./" + encoded }
            self.init(string: encoded, relativeTo: base)!
        }
    }

    /// Makes an address from text. With `encodingInvalidCharacters`, characters an address can't hold are encoded
    /// first.
    public init?(string: __shared String, encodingInvalidCharacters: Bool) {
        guard let made = NSURL(string: string, encodingInvalidCharacters: encodingInvalidCharacters) else { return nil }
        self.init(made)
    }

    // MARK: Parts

    private var wholeParts: URLComponents? { URLComponents(url: self, resolvingAgainstBaseURL: true) }

    /// The name of the server.
    public func host(percentEncoded: Bool = true) -> String? {
        guard let parts = wholeParts, var host = parts.percentEncodedHost else { return nil }
        if host.isEmpty, parts.percentEncodedUser == nil, parts.percentEncodedPassword == nil, parts.port == nil {
            return nil
        }
        if host.hasPrefix("["), host.hasSuffix("]") { host = String(host.dropFirst().dropLast()) }
        return percentEncoded ? host : host.removingPercentEncoding
    }

    public func user(percentEncoded: Bool = true) -> String? { wholeParts?.percentEncodedUser?.shown(percentEncoded) }

    public func password(percentEncoded: Bool = true) -> String? {
        wholeParts?.percentEncodedPassword?.shown(percentEncoded)
    }

    /// The path, or nothing for an address like `mailto:` whose rest isn't a path.
    public func path(percentEncoded: Bool = true) -> String {
        guard let parts = wholeParts else { return "" }
        let path = parts.percentEncodedPath
        if parts.scheme != nil, path.utf8.first != UInt8(ascii: "/") { return "" }
        return path.shown(percentEncoded) ?? ""
    }

    public func query(percentEncoded: Bool = true) -> String? { wholeParts?.percentEncodedQuery?.shown(percentEncoded) }

    public func fragment(percentEncoded: Bool = true) -> String? {
        wholeParts?.percentEncodedFragment?.shown(percentEncoded)
    }

    // MARK: Joining

    /// The address with a path added at its end.
    public func appending<S>(path: S, directoryHint: DirectoryHint = .inferFromPath) -> URL where S : StringProtocol {
        joined(String(path), directoryHint, asComponent: false)
    }

    public mutating func append<S>(path: S, directoryHint: DirectoryHint = .inferFromPath) where S : StringProtocol {
        self = appending(path: path, directoryHint: directoryHint)
    }

    /// The address with one name added at its end. In a web address, a slash in the name is encoded.
    public func appending<S>(
        component: S, directoryHint: DirectoryHint = .inferFromPath
    ) -> URL where S : StringProtocol {
        joined(String(component), directoryHint, asComponent: true)
    }

    public mutating func append<S>(
        component: S, directoryHint: DirectoryHint = .inferFromPath
    ) where S : StringProtocol {
        self = appending(component: component, directoryHint: directoryHint)
    }

    /// The address with several names added at its end.
    public func appending<S>(
        components: S..., directoryHint: DirectoryHint = .inferFromPath
    ) -> URL where S : StringProtocol {
        joined(components, directoryHint)
    }

    public mutating func append<S>(
        components: S..., directoryHint: DirectoryHint = .inferFromPath
    ) where S : StringProtocol {
        self = joined(components, directoryHint)
    }

    private func joined<S>(_ names: [S], _ hint: DirectoryHint) -> URL where S : StringProtocol {
        var made = self
        for (index, name) in names.enumerated() {
            made = made.appending(component: name, directoryHint: index == names.count - 1 ? hint : .isDirectory)
        }
        return made
    }

    private func joined(_ added: String, _ hint: DirectoryHint, asComponent: Bool) -> URL {
        guard var parts = URLComponents(string: relativeString) else { return self }
        let slash = UInt8(ascii: "/")
        var added = added
        let written = added.utf8.last == slash
        var path = parts.percentEncodedPath
        if path.isEmpty, parts.scheme == nil, parts.percentEncodedHost == nil { path = "." }
        if isFileURL {
            added = (added as NSString).decomposedStringWithCanonicalMapping
            while added.utf8.last == slash { added.removeLast() }
        }
        let isBare = path.isEmpty && parts.scheme != nil && parts.percentEncodedHost == nil
        let start = added.utf8.first ?? (written ? slash : nil)
        if !isBare, path.utf8.last != slash, isFileURL || asComponent || start != slash { path += "/" }
        path += added.encoded(for: .path, slashes: asComponent && !isFileURL)
        let isFolder: Bool
        if !isFileURL {
            isFolder = hint == .isDirectory || (hint != .notDirectory && written)
        } else if hint == .checkFileSystem {
            isFolder = asComponent && written || URL.isFolder((URL(string: path, relativeTo: baseURL) ?? self).path)
        } else {
            isFolder = hint.names(folder: "", written: written)
        }
        if isFolder { path += "/" }
        parts.percentEncodedPath = path
        return parts.url(relativeTo: baseURL) ?? self
    }

    /// The address with named values added to its query.
    public func appending(queryItems: [URLQueryItem]) -> URL {
        guard var parts = wholeParts else { return self }
        parts.queryItems = (parts.queryItems ?? []) + queryItems
        return parts.url ?? self
    }

    public mutating func append(queryItems: [URLQueryItem]) { self = appending(queryItems: queryItems) }

    // MARK: Folders

    public static func currentDirectory() -> URL {
        let path = FileManager.default.currentDirectoryPath
        return URL(string: "file://" + (path.hasSuffix("/") ? path : path + "/").encoded(for: .path))!
    }

    public static var homeDirectory: URL { URL(filePath: NSHomeDirectory(), directoryHint: .isDirectory) }

    public static func homeDirectory(forUser user: String) -> URL? {
        NSHomeDirectoryForUser(user).map { URL(filePath: $0, directoryHint: .isDirectory) }
    }

    public static var temporaryDirectory: URL { URL(filePath: NSTemporaryDirectory(), directoryHint: .isDirectory) }
    public static var cachesDirectory: URL { folder(.cachesDirectory) }
    public static var applicationDirectory: URL { folder(.applicationDirectory, .localDomainMask) }
    public static var libraryDirectory: URL { folder(.libraryDirectory) }
    public static var userDirectory: URL { folder(.userDirectory, .localDomainMask) }
    public static var documentsDirectory: URL { folder(.documentDirectory) }
    public static var desktopDirectory: URL { folder(.desktopDirectory) }
    public static var applicationSupportDirectory: URL { folder(.applicationSupportDirectory) }
    public static var downloadsDirectory: URL { folder(.downloadsDirectory) }
    public static var moviesDirectory: URL { folder(.moviesDirectory) }
    public static var musicDirectory: URL { folder(.musicDirectory) }
    public static var picturesDirectory: URL { folder(.picturesDirectory) }
    public static var sharedPublicDirectory: URL { folder(.sharedPublicDirectory) }
    public static var trashDirectory: URL { folder(.trashDirectory) }

    private static func folder(
        _ kind: FileManager.SearchPathDirectory, _ place: FileManager.SearchPathDomainMask = .userDomainMask
    ) -> URL {
        URL(filePath: NSSearchPathForDirectoriesInDomains(kind, place, true)[0], directoryHint: .isDirectory)
    }

    /// The address of one of the usual folders, made first when asked for.
    public init(
        for directory: FileManager.SearchPathDirectory, in domain: FileManager.SearchPathDomainMask,
            appropriateFor url: URL? = nil,
        create shouldCreate: Bool = false
    ) throws {
        self = try FileManager.default.url(for: directory, in: domain, appropriateFor: url, create: shouldCreate)
    }
}

extension URLComponents {
    /// Reads an address. With `encodingInvalidCharacters`, characters an address can't hold are encoded first.
    public init?(string: __shared String, encodingInvalidCharacters: Bool) {
        guard let made = NSURLComponents(string: string, encodingInvalidCharacters: encodingInvalidCharacters) else {
            return nil
        }
        self = URLComponents._unconditionallyBridgeFromObjectiveC(made)
    }

    /// The server's name as it is written in the address.
    public var encodedHost: String? {
        get { _bridgeToObjectiveC().encodedHost }
        set {
            let parts = _bridgeToObjectiveC()
            parts.encodedHost = newValue
            self = URLComponents._unconditionallyBridgeFromObjectiveC(parts)
        }
    }
}

extension String {
    fileprivate func shown(_ percentEncoded: Bool) -> String? { percentEncoded ? self : removingPercentEncoding }

    /// The text with several slashes in a row written as one.
    fileprivate var compressingSlashes: String {
        contains("//") ? split(separator: "/", omittingEmptySubsequences: false).enumerated()
            .filter { $0.offset == 0 || !$0.element.isEmpty }.map { String($0.element) }.joined(separator: "/")
            + (hasSuffix("/") ? "/" : "") : self
    }

    /// The text with every byte an address part can't hold written as `%` and two digits.
    fileprivate func encoded(for part: URLComponentAllowedMask, slashes: Bool = false) -> String {
        var made: [UInt8] = []
        for byte in utf8 {
            if part.contains(byte), !(slashes && byte == UInt8(ascii: "/")) {
                made.append(byte)
            } else {
                made += [UInt8(ascii: "%"), hexToAscii(byte >> 4), hexToAscii(byte & 15)]
            }
        }
        return String(decoding: made, as: UTF8.self)
    }
}
