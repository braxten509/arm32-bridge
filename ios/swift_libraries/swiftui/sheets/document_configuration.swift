// Defines the data passed to app-supplied document readers and writers.
//
// Used by editable document groups and file exporters.
// Uses file URLs, file wrappers, and Foundation progress.
//
// Main parts, in order: document creation, configuration, and reading and writing.

import Foundation
import Observation

#if canImport(UniformTypeIdentifiers)
    import UniformTypeIdentifiers

    public struct DocumentCreationSource: Hashable, Sendable {
        let id: String
        public init(id: String) { self.id = id }
    }

    public struct DocumentCreationContext: Hashable, Sendable, CustomStringConvertible {
        public let creationSource: DocumentCreationSource?
        public var description: String { return creationSource?.id ?? "" }
    }

    public struct DocumentConfiguration {
        public let isEditable: Bool
        public let fileURL: URL?
    }

    public struct DocumentReadConfiguration: Hashable, Sendable, CustomStringConvertible {
        public let contentType: UTType
        public var description: String { return contentType.identifier }
    }

    public struct DocumentWriteConfiguration: Sendable, CustomStringConvertible {
        public let contentType: UTType
        public var description: String { return contentType.identifier }
    }

    @MainActor @Observable
    public final class URLDocumentConfiguration: Hashable, CustomStringConvertible, Sendable {
        public var fileURL: URL?
        public var lastContentModificationDate: Date?
        public let creationSource: DocumentCreationSource?

        init(fileURL: URL?, creationSource: DocumentCreationSource?) {
            self.fileURL = fileURL
            self.creationSource = creationSource
            lastContentModificationDate = try? fileURL?.resourceValues(forKeys: [.contentModificationDateKey])
                .contentModificationDate
        }

        public func makeFileCoordinator() -> sending NSFileCoordinator { return NSFileCoordinator() }

        nonisolated public static func == (left: URLDocumentConfiguration, right: URLDocumentConfiguration) -> Bool {
            return left === right
        }

        nonisolated public func hash(into hasher: inout Hasher) { hasher.combine(ObjectIdentifier(self)) }
        nonisolated public var description: String { return String(describing: ObjectIdentifier(self)) }
    }

    public protocol DocumentBaseBox<Document>: AnyObject {
        associatedtype Document
        var base: Document? { get set }
    }

    public protocol DocumentReader<Snapshot> {
        associatedtype Snapshot
        associatedtype Source = URL

        #if compiler(>=6.4)
            @concurrent func read(from source: sending Source, progress: consuming Subprogress) async throws
                -> sending Snapshot
        #endif
    }

    public protocol DocumentWriter<Snapshot> {
        associatedtype Snapshot
        associatedtype Destination = URL

        #if compiler(>=6.4)
            @concurrent func write(
                snapshot: sending Snapshot, to destination: sending Destination,
                previous: sending Snapshot?, progress: consuming Subprogress
            ) async throws
        #endif
    }

    public protocol ReadableDocument: AnyObject {
        associatedtype Reader: DocumentReader
        typealias ReadConfiguration = DocumentReadConfiguration
        static var readableContentTypes: [UTType] { get }
        func reader(configuration: sending ReadConfiguration) -> sending Reader
        @MainActor func apply(snapshot: sending Reader.Snapshot, previous: sending Reader.Snapshot?) async throws
    }

    public protocol WritableDocument: AnyObject {
        associatedtype Writer: DocumentWriter
        typealias WriteConfiguration = DocumentWriteConfiguration
        static var writableContentTypes: [UTType] { get }
        func writer(configuration: sending WriteConfiguration) -> sending Writer
        @MainActor func snapshot(contentType: UTType) async throws -> sending Writer.Snapshot
    }

    public protocol Document: ReadableDocument, WritableDocument {}

    extension ReadableDocument where Self: WritableDocument {
        public static var writableContentTypes: [UTType] { return readableContentTypes }
    }

    public struct FileWrapperDocumentReader<Snapshot>: DocumentReader {
        public typealias Source = URL
        public typealias ReadConfiguration = DocumentReadConfiguration
        private let makeSnapshot: (FileWrapper) async throws -> sending Snapshot

        public init(
            _ configuration: sending ReadConfiguration,
            makeSnapshot: @escaping (FileWrapper) async throws -> sending Snapshot
        ) {
            self.makeSnapshot = makeSnapshot
        }

        #if compiler(>=6.4)
            @concurrent public func read(
                from source: sending URL, progress: consuming Subprogress
            ) async throws -> sending Snapshot {
                let work = progress.start(totalCount: 2)
                try Task.checkCancellation()
                let file = try FileWrapper(url: source, options: .immediate)
                work.complete(count: 1)
                let snapshot = try await makeSnapshot(file)
                work.complete(count: 1)
                return snapshot
            }
        #endif
    }

    public struct FileWrapperDocumentWriter<Snapshot>: DocumentWriter {
        public typealias Destination = URL
        public typealias WriteConfiguration = DocumentWriteConfiguration
        private let makeFileWrapper: (Snapshot, FileWrapper?) async throws -> FileWrapper

        public init(
            _ configuration: sending WriteConfiguration,
            makeFileWrapper: @escaping (Snapshot, FileWrapper?) async throws -> FileWrapper
        ) {
            self.makeFileWrapper = makeFileWrapper
        }

        #if compiler(>=6.4)
            @concurrent public func write(
                snapshot: sending Snapshot, to destination: sending URL, previous: sending Snapshot?,
                progress: consuming Subprogress
            ) async throws {
                let work = progress.start(totalCount: 2)
                try Task.checkCancellation()
                let old = try? FileWrapper(url: destination, options: .immediate)
                let wrapper = try await makeFileWrapper(snapshot, old)
                work.complete(count: 1)
                try Task.checkCancellation()
                try wrapper.write(
                    to: destination, options: .atomic, originalContentsURL: old == nil ? nil : destination
                )
                work.complete(count: 1)
            }
        #endif
    }
#endif
