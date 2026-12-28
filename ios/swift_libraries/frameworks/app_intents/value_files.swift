// A file as a value of an intent: bytes or a place on disk, with a name and a kind.
//
// Used by intents and entities that take or give back files.
// Uses the uniform type identifiers layer. Nothing is converted: a file is only given as the kind it already is.
//
// Main parts, in order: the file and its errors, saving it, and handing it to the app.

import Foundation
import UniformTypeIdentifiers

public struct IntentFile: Sendable {
    public enum IntentFileError: Error, CustomNSError {
        case failedToLoadData
        case failedToLoadFile

        public static var errorDomain: String { "AppIntents.IntentFile.IntentFileError" }

        public var errorCode: Int { self == .failedToLoadData ? 0 : 1 }

        public var errorUserInfo: [String: Any] { [:] }
    }

    private enum Source: Equatable, Hashable, Sendable {
        case bytes(Data)
        case place(URL)
    }

    private let source: Source
    private let name: String
    private let kind: UTType?
    public var removedOnCompletion = false

    public init(data: Data, filename: String, type: UTType? = nil) {
        source = .bytes(data)
        name = filename
        kind = type ?? IntentFile.kind(of: filename)
    }

    public init(fileURL: URL, filename: String? = nil, type: UTType? = nil) {
        source = .place(fileURL)
        name = filename ?? fileURL.lastPathComponent
        kind = type ?? IntentFile.kind(of: filename ?? fileURL.lastPathComponent)
    }

    private static func kind(of name: String) -> UTType? {
        let ending = (name as NSString).pathExtension
        return ending.isEmpty ? nil : UTType(filenameExtension: ending)
    }

    public var data: Data {
        switch source {
        case .bytes(let data): data
        case .place(let url): (try? Data(contentsOf: url)) ?? Data()
        }
    }

    public var filename: String { name }

    public var fileURL: URL? {
        if case .place(let url) = source { return url }
        return nil
    }

    public var type: UTType? { kind }
}

extension IntentFile: Equatable, Hashable {
    public static func == (a: IntentFile, b: IntentFile) -> Bool {
        a.source == b.source && a.name == b.name && a.kind == b.kind
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(source)
        hasher.combine(name)
    }
}

extension IntentFile: DisplayRepresentable {
    public static var typeDisplayRepresentation: TypeDisplayRepresentation { "File" }

    public var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: LocalizedStringResource(stringLiteral: name))
    }
}

extension IntentFile: _IntentValue {
    public typealias ValueType = IntentFile
    public typealias UnwrappedType = IntentFile

    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<IntentFile>()
    }
}

extension IntentFile: Codable {
    private enum Key: String, CodingKey {
        case data, fileURL, filename, type, removedOnCompletion
    }

    public init(from decoder: any Decoder) throws {
        let box = try decoder.container(keyedBy: Key.self)
        let saved = try box.decodeIfPresent(String.self, forKey: .type).flatMap { UTType($0) }
        let name = try box.decode(String.self, forKey: .filename)
        if let url = try box.decodeIfPresent(URL.self, forKey: .fileURL) {
            self.init(fileURL: url, filename: name, type: saved)
        } else {
            self.init(data: try box.decode(Data.self, forKey: .data), filename: name, type: saved)
        }
        removedOnCompletion = try box.decodeIfPresent(Bool.self, forKey: .removedOnCompletion) ?? false
    }

    public func encode(to encoder: any Encoder) throws {
        var box = encoder.container(keyedBy: Key.self)
        switch source {
        case .bytes(let data): try box.encode(data, forKey: .data)
        case .place(let url): try box.encode(url, forKey: .fileURL)
        }
        try box.encode(name, forKey: .filename)
        try box.encodeIfPresent(kind?.identifier, forKey: .type)
        try box.encode(removedOnCompletion, forKey: .removedOnCompletion)
    }
}

extension IntentFile {
    private func require(_ contentType: UTType) throws {
        if let kind, !kind.conforms(to: contentType) { throw IntentFileError.failedToLoadFile }
    }

    /// Writes a copy into a folder of its own, so the name stays as it is.
    private func copy(into folder: URL?) throws -> URL {
        let parent = folder ?? FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: parent, withIntermediateDirectories: true)
        let target = parent.appendingPathComponent((name as NSString).lastPathComponent)
        switch source {
        case .bytes(let data): try data.write(to: target)
        case .place(let url): try FileManager.default.copyItem(at: url, to: target)
        }
        return target
    }

    public func file(
        contentType: UTType, destinationDirectory: URL? = nil
    ) async throws -> (fileURL: URL, openedInPlace: Bool) {
        try require(contentType)
        if destinationDirectory == nil, case .place(let url) = source { return (url, true) }
        return (try copy(into: destinationDirectory), false)
    }

    public func withFile<Result>(
        contentType: UTType, allowOpenInPlace: Bool = false,
        fileHandler: @escaping (_ fileURL: URL, _ openedInPlace: Bool) async throws -> Result
    ) async throws -> Result {
        try require(contentType)
        if allowOpenInPlace, case .place(let url) = source { return try await fileHandler(url, true) }
        let copied = try copy(into: nil)
        defer { try? FileManager.default.removeItem(at: copied.deletingLastPathComponent()) }
        return try await fileHandler(copied, false)
    }

    public func data(contentType: UTType) async throws -> Data {
        try require(contentType)
        if case .place(let url) = source { return try Data(contentsOf: url) }
        return data
    }

    public var availableContentTypes: [UTType] { kind.map { [$0] } ?? [] }
}
