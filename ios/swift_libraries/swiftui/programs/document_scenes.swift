// Opens files in the editor or viewer declared by an app.
//
// Used by apps whose first screen is a document group.
// Uses document pickers, file wrappers, and bindings for editable copies.
//
// Main parts, in order: document formats, configurations, and the document browser.

import Combine
import Foundation
import Observation
import UIKit

#if canImport(UniformTypeIdentifiers)
    import UniformTypeIdentifiers

    @preconcurrency
    public protocol FileDocument: Sendable {
        static var readableContentTypes: [UTType] { get }
        static var writableContentTypes: [UTType] { get }
        typealias ReadConfiguration = FileDocumentReadConfiguration
        typealias WriteConfiguration = FileDocumentWriteConfiguration
        init(configuration: ReadConfiguration) throws
        func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper
    }

    extension FileDocument {
        public static var writableContentTypes: [UTType] { return readableContentTypes }
    }

    @preconcurrency
    public protocol ReferenceFileDocument: ObservableObject, Sendable {
        associatedtype Snapshot
        static var readableContentTypes: [UTType] { get }
        static var writableContentTypes: [UTType] { get }
        typealias ReadConfiguration = FileDocumentReadConfiguration
        typealias WriteConfiguration = FileDocumentWriteConfiguration
        init(configuration: ReadConfiguration) throws
        func snapshot(contentType: UTType) throws -> Snapshot
        func fileWrapper(snapshot: Snapshot, configuration: WriteConfiguration) throws -> FileWrapper
    }

    extension ReferenceFileDocument {
        public static var writableContentTypes: [UTType] { return readableContentTypes }
    }

    public struct FileDocumentReadConfiguration {
        public let contentType: UTType
        public let file: FileWrapper
    }

    public struct FileDocumentWriteConfiguration {
        public let contentType: UTType
        public let existingFile: FileWrapper?
    }

    public struct FileDocumentConfiguration<Document: FileDocument> {
        @Binding public var document: Document
        public var fileURL: URL?
        public var isEditable: Bool
        public var creationSource: DocumentCreationSource? = nil
    }

    @MainActor @preconcurrency
    public struct ReferenceFileDocumentConfiguration<Document: ReferenceFileDocument> {
        @ObservedObject public var document: Document
        public var fileURL: URL?
        public var isEditable: Bool
    }

    nonisolated public struct DocumentGroup<Document, Content: View>: Scene {
        private let root: AnyView

        nonisolated public var body: some Scene { return WindowGroup { root } }

        /// For libraries over SwiftUI with documents of their own, as SwiftData has.
        nonisolated public init(_browser: AnyView) { root = _browser }
    }

    extension DocumentGroup where Document: FileDocument {
        @preconcurrency
        nonisolated public init(
            newDocument: @autoclosure @escaping @Sendable () -> Document,
            @ViewBuilder editor: @escaping (FileDocumentConfiguration<Document>) -> Content
        ) {
            root = AnyView(DocumentBrowser(
                types: Document.readableContentTypes, create: newDocument,
                read: { try Document(configuration: $0) },
                content: { document, url, editable in
                    editor(FileDocumentConfiguration(document: document, fileURL: url, isEditable: editable))
                },
                save: { document, configuration in
                    try document.fileWrapper(configuration: configuration)
                }))
        }

        nonisolated public init(
            viewing documentType: Document.Type,
            @ViewBuilder viewer: @escaping (FileDocumentConfiguration<Document>) -> Content
        ) {
            root = AnyView(DocumentBrowser(
                types: Document.readableContentTypes, create: nil,
                read: { try Document(configuration: $0) },
                content: { document, url, editable in
                    viewer(FileDocumentConfiguration(document: document, fileURL: url, isEditable: editable))
                }, save: nil))
        }
    }

    extension DocumentGroup where Document: ReferenceFileDocument {
        @preconcurrency
        nonisolated public init(
            newDocument: @escaping @Sendable () -> Document,
            @ViewBuilder editor: @escaping (ReferenceFileDocumentConfiguration<Document>) -> Content
        ) {
            root = AnyView(DocumentBrowser(
                types: Document.readableContentTypes, create: newDocument,
                read: { try Document(configuration: $0) },
                content: { document, url, editable in
                    editor(
                        ReferenceFileDocumentConfiguration(
                            document: document.wrappedValue, fileURL: url,
                            isEditable: editable))
                },
                save: { document, configuration in
                    let snapshot = try document.snapshot(contentType: configuration.contentType)
                    return try document.fileWrapper(snapshot: snapshot, configuration: configuration)
                }))
        }

        nonisolated public init(
            viewing documentType: Document.Type,
            @ViewBuilder viewer: @escaping (ReferenceFileDocumentConfiguration<Document>) -> Content
        ) {
            root = AnyView(DocumentBrowser(
                types: Document.readableContentTypes, create: nil,
                read: { try Document(configuration: $0) },
                content: { document, url, editable in
                    viewer(
                        ReferenceFileDocumentConfiguration(
                            document: document.wrappedValue, fileURL: url,
                            isEditable: editable))
                }, save: nil))
        }
    }

    extension DocumentGroup where Document: Observable, Document: ReadableDocument, Document.Reader.Source == URL {
        nonisolated public init(
            @ViewBuilder viewer: @escaping (Document) -> Content,
            makeReadableDocument: @escaping @MainActor (URLDocumentConfiguration, DocumentCreationContext) async throws
                -> Document
        ) {
            root = AnyView(AsyncDocumentBrowser(
                allowCreating: false, makeDocument: makeReadableDocument, content: viewer, save: nil))
        }
    }

    #if compiler(>=6.4)
        extension DocumentGroup where Document: Observable, Document: SwiftUI.Document,
            Document.Reader.Source == URL, Document.Writer.Destination == URL
        {
            nonisolated public init(
                allowCreating: Bool = true, @ViewBuilder editor: @escaping (Document) -> Content,
                makeDocument: @escaping @MainActor (URLDocumentConfiguration, DocumentCreationContext) async throws
                    -> Document
            ) {
                root = AnyView(AsyncDocumentBrowser(
                    allowCreating: allowCreating, makeDocument: makeDocument, content: editor, save: writeURLDocument))
            }
        }
    #endif

    private final class OpenDocument<Content> {
        let value: KeptValue<Content>
        let url: URL?
        let type: UTType
        let accessGranted: Bool

        init(_ value: Content, url: URL?, type: UTType) {
            self.value = KeptValue(value)
            self.url = url
            self.type = type
            accessGranted = url?.startAccessingSecurityScopedResource() ?? false
        }

        deinit { if accessGranted { url?.stopAccessingSecurityScopedResource() } }
    }

    private nonisolated struct DocumentBrowser<Document, Content: View>: View {
        let types: [UTType]
        let create: (() -> Document)?
        let read: (FileDocumentReadConfiguration) throws -> Document
        let content: (Binding<Document>, URL?, Bool) -> Content
        let save: ((Document, FileDocumentWriteConfiguration) throws -> FileWrapper)?

        @State private var opened: OpenDocument<Document>?

        init(
            types: [UTType], create: (() -> Document)?,
            read: @escaping (FileDocumentReadConfiguration) throws -> Document,
            content: @escaping (Binding<Document>, URL?, Bool) -> Content,
            save: ((Document, FileDocumentWriteConfiguration) throws -> FileWrapper)?
        ) {
            self.types = types
            self.create = create
            self.read = read
            self.content = content
            self.save = save
        }

        var body: some View {
            if let opened {
                content(Binding(location: opened.value, value: opened.value.read()), opened.url, save != nil)
                    .onOpenURL { open($0) }
                    .onChange(of: opened.url) { _ in write(opened) }
                    .onDisappear { write(opened) }
            } else if let launch = onMain({ RunningApp.current?.documentLaunchDesign.read() }) {
                DocumentLaunchScreen(design: launch, types: types) { url in
                    EmptyView().onAppear { open(url) }
                }
                .environment(\.[setting: SettingKind<CreateFromLaunchKey>()], creationAction)
            } else {
                DocumentPicker(
                    types: types, open: { open($0) },
                    create: create.map { make in
                        return { opened = OpenDocument(make(), url: nil, type: types.first ?? .data) }
                    }
                )
                .onOpenURL { open($0) }
            }
        }

        private var creationAction: ((UTType?, DocumentCreationSource?, URL?) -> Void)? {
            guard let create else { return nil }
            return { type, _, file in
                if let file { open(file) }
                else { opened = OpenDocument(create(), url: nil, type: type ?? types.first ?? .data) }
            }
        }

        private func open(_ url: URL) {
            if let opened { write(opened) }
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            do {
                let file = try FileWrapper(url: url, options: .immediate)
                let kind = UTType(filenameExtension: url.pathExtension) ?? types.first ?? .data
                let document = try read(FileDocumentReadConfiguration(contentType: kind, file: file))
                opened = OpenDocument(document, url: url, type: kind)
            } catch {
                showDocumentError(error)
            }
        }

        private func write(_ document: OpenDocument<Document>) {
            guard let save, let url = document.url else { return }
            do {
                let existing = try? FileWrapper(url: url, options: .immediate)
                let wrapper = try save(
                    document.value.quietly,
                    FileDocumentWriteConfiguration(contentType: document.type, existingFile: existing))
                try wrapper.write(to: url, options: .atomic, originalContentsURL: url)
            } catch {
                showDocumentError(error)
            }
        }
    }

    private func showDocumentError(_ error: Error) {
        onMain {
            let alert = UIAlertController(title: nil, message: error.localizedDescription, preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: NSLocalizedString("OK", comment: ""), style: .default))
            RunningApp.current?.presenter?.present(alert, animated: true)
        }
    }

    private struct DocumentPicker: UIViewControllerRepresentable {
        let types: [UTType]
        let open: (URL) -> Void
        let create: (() -> Void)?

        func makeCoordinator() -> PickerDelegate { return PickerDelegate(open: open, create: create) }

        func makeUIViewController(context: Context) -> UIDocumentBrowserViewController {
            let browser = UIDocumentBrowserViewController(forOpening: types)
            browser.allowsDocumentCreation = create != nil
            browser.delegate = context.coordinator
            return browser
        }

        func updateUIViewController(_ browser: UIDocumentBrowserViewController, context: Context) {
            context.coordinator.open = open
            context.coordinator.create = create
        }
    }

    private final class PickerDelegate: NSObject, UIDocumentBrowserViewControllerDelegate {
        var open: (URL) -> Void
        var create: (() -> Void)?

        init(open: @escaping (URL) -> Void, create: (() -> Void)?) {
            self.open = open
            self.create = create
        }

        func documentBrowser(_ controller: UIDocumentBrowserViewController, didPickDocumentsAt documentURLs: [URL]) {
            if let document = documentURLs.first { open(document) }
        }

        func documentBrowser(
            _ controller: UIDocumentBrowserViewController,
            didRequestDocumentCreationWithHandler importHandler:
                @escaping (URL?, UIDocumentBrowserViewController.ImportMode) -> Void
        ) {
            importHandler(nil, .none)
            create?()
        }
    }
#endif
