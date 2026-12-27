// Runs the document creation action supplied by a document group.
//
// Used by app-defined actions on document launch screens.
// Uses an optional new document file prepared by the app.
//
// Main parts, in order: button, default label, and initializers.

import Foundation

#if canImport(UniformTypeIdentifiers)
    import UniformTypeIdentifiers

    nonisolated public struct NewDocumentButton<Label: View>: View {
        let label: Label
        let type: UTType?
        let source: DocumentCreationSource?
        let prepare: () async throws -> URL?

        init(
            label: Label,
            type: UTType?,
            source: DocumentCreationSource?,
            prepare: @escaping () async throws -> URL? = { nil }
        ) {
            self.label = label
            self.type = type
            self.source = source
            self.prepare = prepare
        }

        nonisolated public var body: some View {
            return DocumentCreationButton(label: label, type: type, source: source, prepare: prepare)
        }
    }

    @MainActor @preconcurrency
    public struct DefaultNewDocumentButtonLabel: View {
        public var body: some View { return Label("New Document", systemImage: "plus") }
    }

    private nonisolated struct DocumentCreationButton<Label: View>: View {
        let label: Label
        let type: UTType?
        let source: DocumentCreationSource?
        let prepare: () async throws -> URL?

        @Environment(\.[setting: SettingKind<CreateFromLaunchKey>()]) private var create
        @State private var preparing = false
        @State private var errorMessage: String?

        var body: some View {
            return Button(action: start) { label }
                .disabled(preparing || create == nil)
                .alert(Text("Could Not Create Document"), isPresented: Binding(
                    get: { errorMessage != nil }, set: { if !$0 { errorMessage = nil } })
                ) {
                    Button("OK") { errorMessage = nil }
                } message: {
                    Text(verbatim: errorMessage ?? "")
                }
        }

        @MainActor private func start() {
            guard let create, !preparing else { return }
            preparing = true
            Task { @MainActor in
                defer { preparing = false }
                do { create(type, source, try await prepare()) }
                catch { errorMessage = error.localizedDescription }
            }
        }
    }

    private func prepareDocumentFile(_ wrapper: FileWrapper, type: UTType) throws -> URL {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let destination = exportDestination(directory, name: wrapper.preferredFilename, index: 0, type: type)
        return try writeWrapped(wrapper, to: destination)
    }

    extension NewDocumentButton where Label == Text {
        nonisolated public init(
            _ label: Text? = nil,
            contentType: UTType? = nil
        )
        {
            self.init(
                label: label ?? Text("New Document"), type: contentType, source: nil)
        }

        nonisolated public init(
            _ title: LocalizedStringKey,
            contentType: UTType? = nil
        )
        {
            self.init(
                label: Text(title), type: contentType, source: nil)
        }

        nonisolated public init(
            _ title: some StringProtocol,
            contentType: UTType? = nil
        )
        {
            self.init(
                label: Text(verbatim: String(title)), type: contentType, source: nil)
        }

        nonisolated public init(
            _ label: Text? = nil,
            contentType: UTType,
            prepareDocumentURL: @escaping () async throws -> URL? = { nil }
        )
        {
            self.init(
                label: label ?? Text("New Document"), type: contentType, source: nil, prepare: prepareDocumentURL)
        }

        nonisolated public init(
            _ title: LocalizedStringKey,
            contentType: UTType,
            prepareDocumentURL: @escaping () async throws -> URL? = { nil }
        )
        {
            self.init(
                label: Text(title), type: contentType, source: nil, prepare: prepareDocumentURL)
        }

        nonisolated public init(
            _ title: some StringProtocol,
            contentType: UTType,
            prepareDocumentURL: @escaping () async throws -> URL? = { nil }
        )
        {
            self.init(
                label: Text(verbatim: String(title)), type: contentType, source: nil, prepare: prepareDocumentURL)
        }

        nonisolated public init(
            _ label: Text? = nil,
            contentType: UTType? = nil,
            source: DocumentCreationSource
        )
        {
            self.init(
                label: label ?? Text("New Document"), type: contentType, source: source)
        }

        nonisolated public init(
            _ title: LocalizedStringKey,
            contentType: UTType? = nil,
            source: DocumentCreationSource
        )
        {
            self.init(
                label: Text(title), type: contentType, source: source)
        }

        nonisolated public init(
            _ title: LocalizedStringResource,
            contentType: UTType? = nil,
            source: DocumentCreationSource
        )
        {
            self.init(
                label: Text(verbatim: String(localized: title)), type: contentType, source: source)
        }

        nonisolated public init(
            _ title: some StringProtocol,
            contentType: UTType? = nil,
            source: DocumentCreationSource
        )
        {
            self.init(
                label: Text(verbatim: String(title)), type: contentType, source: source)
        }

        nonisolated public init(
            _ label: Text? = nil,
            contentType: UTType,
            source: DocumentCreationSource,
            _ prepareDocumentURL: @escaping () async throws -> URL? = { nil }
        )
        {
            self.init(
                label: label ?? Text("New Document"), type: contentType, source: source, prepare: prepareDocumentURL)
        }

        nonisolated public init(
            _ title: LocalizedStringKey,
            contentType: UTType,
            source: DocumentCreationSource,
            prepareDocumentURL: @escaping () async throws -> URL? = { nil }
        )
        {
            self.init(
                label: Text(title), type: contentType, source: source, prepare: prepareDocumentURL)
        }

        nonisolated public init(
            _ title: LocalizedStringResource,
            contentType: UTType,
            source: DocumentCreationSource,
            prepareDocumentURL: @escaping () async throws -> URL? = { nil }
        )
        {
            self.init(
                label: Text(verbatim: String(localized: title)), type: contentType, source: source,
                prepare: prepareDocumentURL
            )
        }

        nonisolated public init(
            _ title: some StringProtocol,
            contentType: UTType,
            source: DocumentCreationSource,
            prepareDocumentURL: @escaping () async throws -> URL? = { nil }
        )
        {
            self.init(
                label: Text(verbatim: String(title)), type: contentType, source: source, prepare: prepareDocumentURL)
        }

        nonisolated public init<D>(
            _ label: Text? = nil,
            for documentType: D.Type = D.self,
            contentType: UTType? = nil,
            prepareDocument: @escaping () async throws -> D? = { nil }
        )
            where D : FileDocument
        {
            self.init(label: label ?? Text("New Document"), type: contentType, source: nil) {
                guard let document = try await prepareDocument() else { return nil }
                let type = contentType ?? D.writableContentTypes.first ?? .data
                let settings = FileDocumentWriteConfiguration(contentType: type, existingFile: nil)
                let wrapper = try document.fileWrapper(configuration: settings)
                return try prepareDocumentFile(wrapper, type: type)
            }
        }

        nonisolated public init<D>(
            _ label: Text? = nil,
            for documentType: D.Type = D.self,
            contentType: UTType? = nil,
            prepareDocument: @escaping () async throws -> D? = { nil }
        )
            where D : ReferenceFileDocument
        {
            self.init(label: label ?? Text("New Document"), type: contentType, source: nil) {
                guard let document = try await prepareDocument() else { return nil }
                let type = contentType ?? D.writableContentTypes.first ?? .data
                let settings = FileDocumentWriteConfiguration(contentType: type, existingFile: nil)
                let snapshot = try document.snapshot(contentType: type)
                let wrapper = try document.fileWrapper(snapshot: snapshot, configuration: settings)
                return try prepareDocumentFile(wrapper, type: type)
            }
        }

        nonisolated public init<D>(
            _ title: LocalizedStringKey,
            for documentType: D.Type = D.self,
            contentType: UTType? = nil,
            prepareDocument: @escaping () async throws -> D? = { nil }
        )
            where D : FileDocument
        {
            self.init(label: Text(title), type: contentType, source: nil) {
                guard let document = try await prepareDocument() else { return nil }
                let type = contentType ?? D.writableContentTypes.first ?? .data
                let settings = FileDocumentWriteConfiguration(contentType: type, existingFile: nil)
                let wrapper = try document.fileWrapper(configuration: settings)
                return try prepareDocumentFile(wrapper, type: type)
            }
        }

        nonisolated public init<D>(
            _ title: LocalizedStringKey,
            for documentType: D.Type = D.self,
            contentType: UTType? = nil,
            prepareDocument: @escaping () async throws -> D? = { nil }
        )
            where D : ReferenceFileDocument
        {
            self.init(label: Text(title), type: contentType, source: nil) {
                guard let document = try await prepareDocument() else { return nil }
                let type = contentType ?? D.writableContentTypes.first ?? .data
                let settings = FileDocumentWriteConfiguration(contentType: type, existingFile: nil)
                let snapshot = try document.snapshot(contentType: type)
                let wrapper = try document.fileWrapper(snapshot: snapshot, configuration: settings)
                return try prepareDocumentFile(wrapper, type: type)
            }
        }

        nonisolated public init<D>(
            _ title: some StringProtocol,
            for documentType: D.Type = D.self,
            contentType: UTType? = nil,
            prepareDocument: @escaping () async throws -> D? = { nil }
        )
            where D : FileDocument
        {
            self.init(label: Text(verbatim: String(title)), type: contentType, source: nil) {
                guard let document = try await prepareDocument() else { return nil }
                let type = contentType ?? D.writableContentTypes.first ?? .data
                let settings = FileDocumentWriteConfiguration(contentType: type, existingFile: nil)
                let wrapper = try document.fileWrapper(configuration: settings)
                return try prepareDocumentFile(wrapper, type: type)
            }
        }

        nonisolated public init<D>(
            _ title: some StringProtocol,
            for documentType: D.Type = D.self,
            contentType: UTType? = nil,
            prepareDocument: @escaping () async throws -> D? = { nil }
        )
            where D : ReferenceFileDocument
        {
            self.init(label: Text(verbatim: String(title)), type: contentType, source: nil) {
                guard let document = try await prepareDocument() else { return nil }
                let type = contentType ?? D.writableContentTypes.first ?? .data
                let settings = FileDocumentWriteConfiguration(contentType: type, existingFile: nil)
                let snapshot = try document.snapshot(contentType: type)
                let wrapper = try document.fileWrapper(snapshot: snapshot, configuration: settings)
                return try prepareDocumentFile(wrapper, type: type)
            }
        }
    }
#endif
