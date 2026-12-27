// Writes documents and transferable items for the file picker.
//
// Used by SwiftUI file exporter overloads.
// Uses file wrappers, item providers, and the shared export presentation.
//
// Main parts, in order: value, reference, and transferable exports.

import Foundation

#if canImport(UniformTypeIdentifiers)
    import UniformTypeIdentifiers

    extension View {
        nonisolated public func fileExporter<Document: FileDocument>(
            isPresented: Binding<Bool>, document: Document?, contentType: UTType,
            defaultFilename: String? = nil, onCompletion: @escaping (Result<URL, any Error>) -> Void
        ) -> some View {
            return fileExporter(
                isPresented: isPresented, document: document, contentTypes: [contentType],
                defaultFilename: defaultFilename, onCompletion: onCompletion)
        }

        nonisolated public func fileExporter<Document: FileDocument>(
            isPresented: Binding<Bool>, document: Document?, contentTypes: [UTType] = [],
            defaultFilename: String? = nil, onCompletion: @escaping (Result<URL, any Error>) -> Void,
            onCancellation: @escaping () -> Void = {}
        ) -> some View {
            let documents = document.map { [$0] } ?? []
            return exportValueDocuments(
                isPresented: isPresented, documents: documents, contentTypes: contentTypes,
                defaultFilename: defaultFilename, onCompletion: { onCompletion(firstPicked($0)) },
                onCancellation: onCancellation)
        }

        nonisolated public func fileExporter<Documents: Collection>(
            isPresented: Binding<Bool>, documents: Documents, contentType: UTType,
            onCompletion: @escaping (Result<[URL], any Error>) -> Void
        ) -> some View where Documents.Element: FileDocument {
            return fileExporter(
                isPresented: isPresented, documents: documents, contentTypes: [contentType],
                onCompletion: onCompletion)
        }

        nonisolated public func fileExporter<Documents: Collection>(
            isPresented: Binding<Bool>, documents: Documents, contentTypes: [UTType] = [],
            onCompletion: @escaping (Result<[URL], any Error>) -> Void, onCancellation: @escaping () -> Void = {}
        ) -> some View where Documents.Element: FileDocument {
            return exportValueDocuments(
                isPresented: isPresented, documents: Array(documents), contentTypes: contentTypes,
                defaultFilename: nil, onCompletion: onCompletion, onCancellation: onCancellation)
        }

        private nonisolated func exportValueDocuments<Document: FileDocument>(
            isPresented: Binding<Bool>, documents: [Document], contentTypes: [UTType], defaultFilename: String?,
            onCompletion: @escaping (Result<[URL], any Error>) -> Void, onCancellation: @escaping () -> Void
        ) -> some View {
            return exportFiles(presented: isPresented, count: documents.count, write: { directory in
                let type = contentTypes.first ?? Document.writableContentTypes.first ?? .data
                let configuration = FileDocumentWriteConfiguration(contentType: type, existingFile: nil)
                return try documents.enumerated().map { index, document in
                    let wrapper = try document.fileWrapper(configuration: configuration)
                    let destination = exportDestination(
                        directory, name: defaultFilename ?? wrapper.preferredFilename, index: index, type: type)
                    return try writeWrapped(wrapper, to: destination)
                }
            }, complete: onCompletion, cancel: onCancellation)
        }

        nonisolated public func fileExporter<Document: ReferenceFileDocument>(
            isPresented: Binding<Bool>, document: Document?, contentType: UTType,
            defaultFilename: String? = nil, onCompletion: @escaping (Result<URL, any Error>) -> Void
        ) -> some View {
            return fileExporter(
                isPresented: isPresented, document: document, contentTypes: [contentType],
                defaultFilename: defaultFilename, onCompletion: onCompletion)
        }

        nonisolated public func fileExporter<Document: ReferenceFileDocument>(
            isPresented: Binding<Bool>, document: Document?, contentTypes: [UTType] = [],
            defaultFilename: String? = nil, onCompletion: @escaping (Result<URL, any Error>) -> Void,
            onCancellation: @escaping () -> Void = {}
        ) -> some View {
            let documents = document.map { [$0] } ?? []
            return exportReferenceDocuments(
                isPresented: isPresented, documents: documents, contentTypes: contentTypes,
                defaultFilename: defaultFilename, onCompletion: { onCompletion(firstPicked($0)) },
                onCancellation: onCancellation)
        }

        nonisolated public func fileExporter<Documents: Collection>(
            isPresented: Binding<Bool>, documents: Documents, contentType: UTType,
            onCompletion: @escaping (Result<[URL], any Error>) -> Void
        ) -> some View where Documents.Element: ReferenceFileDocument {
            return fileExporter(
                isPresented: isPresented, documents: documents, contentTypes: [contentType],
                onCompletion: onCompletion)
        }

        nonisolated public func fileExporter<Documents: Collection>(
            isPresented: Binding<Bool>, documents: Documents, contentTypes: [UTType] = [],
            onCompletion: @escaping (Result<[URL], any Error>) -> Void, onCancellation: @escaping () -> Void = {}
        ) -> some View where Documents.Element: ReferenceFileDocument {
            return exportReferenceDocuments(
                isPresented: isPresented, documents: Array(documents), contentTypes: contentTypes,
                defaultFilename: nil, onCompletion: onCompletion, onCancellation: onCancellation)
        }

        private nonisolated func exportReferenceDocuments<Document: ReferenceFileDocument>(
            isPresented: Binding<Bool>, documents: [Document], contentTypes: [UTType], defaultFilename: String?,
            onCompletion: @escaping (Result<[URL], any Error>) -> Void, onCancellation: @escaping () -> Void
        ) -> some View {
            return exportFiles(presented: isPresented, count: documents.count, write: { directory in
                let type = contentTypes.first ?? Document.writableContentTypes.first ?? .data
                let configuration = FileDocumentWriteConfiguration(contentType: type, existingFile: nil)
                return try documents.enumerated().map { index, document in
                    let snapshot = try document.snapshot(contentType: type)
                    let wrapper = try document.fileWrapper(snapshot: snapshot, configuration: configuration)
                    let destination = exportDestination(
                        directory, name: defaultFilename ?? wrapper.preferredFilename, index: index, type: type)
                    return try writeWrapped(wrapper, to: destination)
                }
            }, complete: onCompletion, cancel: onCancellation)
        }
    }

    #if canImport(CoreTransferable)
        import CoreTransferable

        extension View {
            nonisolated public func fileExporter<T: Transferable>(
                isPresented: Binding<Bool>, item: T?, contentTypes: [UTType] = [], defaultFilename: String? = nil,
                onCompletion: @escaping (Result<URL, any Error>) -> Void, onCancellation: @escaping () -> Void = {}
            ) -> some View {
                let items = item.map { [$0] } ?? []
                return exportTransferItems(
                    isPresented: isPresented, items: items, contentTypes: contentTypes,
                    defaultFilename: defaultFilename,
                    onCompletion: { onCompletion(firstPicked($0)) }, onCancellation: onCancellation)
            }

            nonisolated public func fileExporter<Items: Collection, Item: Transferable>(
                isPresented: Binding<Bool>, items: Items, contentTypes: [UTType] = [],
                onCompletion: @escaping (Result<[URL], any Error>) -> Void, onCancellation: @escaping () -> Void = {}
            ) -> some View where Item == Items.Element {
                return exportTransferItems(
                    isPresented: isPresented, items: Array(items), contentTypes: contentTypes, defaultFilename: nil,
                    onCompletion: onCompletion, onCancellation: onCancellation)
            }

            private nonisolated func exportTransferItems<Item: Transferable>(
                isPresented: Binding<Bool>, items: [Item], contentTypes: [UTType], defaultFilename: String?,
                onCompletion: @escaping (Result<[URL], any Error>) -> Void, onCancellation: @escaping () -> Void
            ) -> some View {
                return exportFiles(presented: isPresented, count: items.count, write: { directory in
                    var written: [URL] = []
                    for (index, item) in items.enumerated() {
                        try Task.checkCancellation()
                        let destination = exportDestination(
                            directory, name: defaultFilename, index: index, type: contentTypes.first ?? .data)
                        let file = try await exportTransfer(item, to: destination, types: contentTypes)
                        written.append(file)
                    }
                    return written
                }, complete: onCompletion, cancel: onCancellation)
            }
        }
    #endif
#endif
