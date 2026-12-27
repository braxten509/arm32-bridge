// Opens documents with app-supplied asynchronous readers and writers.
//
// Used by document groups with observable documents.
// Uses the common launch screen and a security-scoped file URL.
//
// Main parts, in order: open documents, document browsing, and writer-based export.

import Foundation
import UIKit

#if canImport(UniformTypeIdentifiers)
    import UniformTypeIdentifiers

    @MainActor
    private final class OpenURLDocument<Document> {
        let configuration: URLDocumentConfiguration
        let document: Document
        let scope: URL?

        init(configuration: URLDocumentConfiguration, document: Document, scope: URL?) {
            self.configuration = configuration
            self.document = document
            self.scope = scope
        }

        deinit { scope?.stopAccessingSecurityScopedResource() }
    }

    nonisolated struct AsyncDocumentBrowser<Document: ReadableDocument, Content: View>: View
        where Document.Reader.Source == URL
    {
        let allowCreating: Bool
        let makeDocument: @MainActor (URLDocumentConfiguration, DocumentCreationContext) async throws -> Document
        let content: (Document) -> Content
        let save: (@MainActor (Document, URL, UTType) async throws -> Void)?

        @State private var opened: OpenURLDocument<Document>?
        @State private var failure: String?
        @State private var operation: Task<Void, Never>?

        var body: some View {
            Group {
                if let opened {
                    content(opened.document)
                        .onDisappear { saveDocument(opened) }
                } else {
                    let design = onMain { RunningApp.current?.documentLaunchDesign.read() }
                        ?? DocumentLaunchDesign(
                            title: nil, actions: AnyView(DefaultDocumentGroupLaunchActions()),
                            background: AnyView(Rectangle().fill(BackgroundStyle())), behind: nil, inFront: nil)
                    DocumentLaunchScreen(design: design, types: Document.readableContentTypes) { url in
                        EmptyView().onAppear { open(url, type: nil, source: nil) }
                    }
                    .environment(\.[setting: SettingKind<CreateFromLaunchKey>()], creationAction)
                    .id(failure)
                }
            }
            .onOpenURL { open($0, type: nil, source: nil) }
            .alert(Text("Could Not Open Document"), isPresented: Binding(
                get: { failure != nil }, set: { if !$0 { failure = nil } })
            ) {
                Button("OK") { failure = nil }
            } message: {
                Text(verbatim: failure ?? "")
            }
        }

        private var creationAction: ((UTType?, DocumentCreationSource?, URL?) -> Void)? {
            guard allowCreating else { return nil }
            return { type, source, url in open(url, type: type, source: source) }
        }

        private func open(_ url: URL?, type: UTType?, source: DocumentCreationSource?) {
            operation?.cancel()
            operation = Task { @MainActor in
                let scope = url?.startAccessingSecurityScopedResource() == true ? url : nil
                var keepingScope = false
                defer { if !keepingScope { scope?.stopAccessingSecurityScopedResource() } }
                do {
                    let configuration = URLDocumentConfiguration(fileURL: url, creationSource: source)
                    let document = try await makeDocument(
                        configuration, DocumentCreationContext(creationSource: source))
                    #if compiler(>=6.4)
                        if let url {
                            let progress = Progress(totalUnitCount: 1)
                            let settings = DocumentReadConfiguration(contentType: kind(for: url, preferred: type))
                            let reader = document.reader(configuration: settings)
                            let snapshot = try await reader.read(
                                from: url, progress: progress.subprogress(assigningCount: 1)
                            )
                            try await document.apply(snapshot: snapshot, previous: nil)
                        }
                    #endif
                    try Task.checkCancellation()
                    opened = OpenURLDocument(configuration: configuration, document: document, scope: scope)
                    keepingScope = true
                } catch is CancellationError {
                    return
                } catch {
                    failure = error.localizedDescription
                }
            }
        }

        private func saveDocument(_ document: OpenURLDocument<Document>) {
            guard let save else { return }
            Task { @MainActor in
                guard let url = document.configuration.fileURL else { return }
                do { try await save(document.document, url, kind(for: url, preferred: nil)) }
                catch { failure = error.localizedDescription }
            }
        }

        private func kind(for url: URL, preferred: UTType?) -> UTType {
            return preferred ?? UTType(
                filenameExtension: url.pathExtension
            ) ?? Document.readableContentTypes.first ?? .data
        }
    }

    #if compiler(>=6.4)
        @MainActor
        func writeURLDocument<Document: WritableDocument>(_ document: Document, url: URL, type: UTType) async throws
            where Document.Writer.Destination == URL
        {
            let progress = Progress(totalUnitCount: 1)
            let writer = document.writer(configuration: DocumentWriteConfiguration(contentType: type))
            let snapshot = try await document.snapshot(contentType: type)
            try await writer.write(
                snapshot: snapshot, to: url, previous: nil, progress: progress.subprogress(assigningCount: 1))
        }

        extension View {
            nonisolated public func fileExporter<Document: WritableDocument>(
                isPresented: Binding<Bool>, document: Document?, contentType: UTType? = nil,
                defaultFilename: String? = nil, onCompletion: @escaping (Result<URL, any Error>) -> Void,
                onCancellation: (() -> Void)? = nil
            ) -> some View where Document.Writer.Destination == URL {
                let documents = document.map { [$0] } ?? []
                return exportURLDocuments(
                    isPresented: isPresented, documents: documents, contentTypes: contentType.map { [$0] } ?? [],
                    name: defaultFilename, onCompletion: { onCompletion(firstPicked($0)) }, cancel: onCancellation)
            }

            nonisolated public func fileExporter<Documents: Collection>(
                isPresented: Binding<Bool>, documents: Documents, contentTypes: [UTType] = [],
                onCompletion: @escaping (Result<[URL], any Error>) -> Void, onCancellation: (() -> Void)? = nil
            ) -> some View where Documents.Element: WritableDocument, Documents.Element.Writer.Destination == URL {
                return exportURLDocuments(
                    isPresented: isPresented, documents: Array(documents), contentTypes: contentTypes,
                    name: nil, onCompletion: onCompletion, cancel: onCancellation)
            }

            private nonisolated func exportURLDocuments<Document: WritableDocument>(
                isPresented: Binding<Bool>, documents: [Document], contentTypes: [UTType], name: String?,
                onCompletion: @escaping (Result<[URL], any Error>) -> Void, cancel: (() -> Void)?
            ) -> some View where Document.Writer.Destination == URL {
                return exportFiles(presented: isPresented, count: documents.count, write: { directory in
                    let type = contentTypes.first ?? Document.writableContentTypes.first ?? .data
                    var urls: [URL] = []
                    for (index, document) in documents.enumerated() {
                        try Task.checkCancellation()
                        let url = exportDestination(directory, name: name, index: index, type: type)
                        try await writeURLDocument(document, url: url, type: type)
                        urls.append(url)
                    }
                    return urls
                }, complete: onCompletion, cancel: cancel ?? {})
            }
        }
    #endif
#endif
