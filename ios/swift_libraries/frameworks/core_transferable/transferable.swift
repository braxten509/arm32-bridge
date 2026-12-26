// What every type that travels can be asked, and the ready-made types: text, data, links and styled text.
//
// Used by games and by our SwiftUI.
// Uses `forms.swift` for the ways, and `NSAttributedString` for styled text.
//
// Main parts, in order: content types, sending, receiving, and the ready-made types.

import Foundation
import UIKit
import UniformTypeIdentifiers

extension Transferable {
    public static func exportedContentTypes(visibility: TransferRepresentationVisibility = .all) -> [UTType] {
        return uniqueTypes(transferForms(for: Self.self).filter { $0.isExported && visibility.shows($0.visibility) })
    }

    public static func importedContentTypes() -> [UTType] {
        return uniqueTypes(transferForms(for: Self.self).filter { $0.isImported || $0.isListedForImport })
    }

    public func exportedContentTypes(_ visibility: TransferRepresentationVisibility = .all) -> [UTType] {
        let forms = transferForms(for: Self.self)
        return uniqueTypes(forms.filter { $0.isExported && visibility.shows($0.visibility) && $0.fits(self) })
    }

    public func importedContentTypes() -> [UTType] {
        return Self.importedContentTypes()
    }

    public var suggestedFilename: String? {
        for form in transferForms(for: Self.self) where form.isExported && form.fits(self) {
            if let name = form.fileName?(self) { return name }
        }
        return nil
    }

    // MARK: Sending

    public func exported(as contentType: UTType?) async throws -> Data {
        do {
            guard let form = sendingForm(self, contentType) else { throw TransferableSupportError.importFailed }
            return try await form.data(from: self)
        } catch {
            throw TransferableSupportError.importFailed
        }
    }

    public func export(to destinationDirectory: URL, contentType: UTType?) async throws -> URL {
        do {
            guard let form = sendingForm(self, contentType) else { throw TransferableSupportError.exportFailed }
            return try await form.write(self, into: destinationDirectory)
        } catch {
            throw TransferableSupportError.exportFailed
        }
    }

    public func withExportedFile<Result>(
        contentType: UTType?, fileHandler: (URL) async throws -> Result
    ) async throws -> Result {
        return try await withShortFolder { folder in
            try await fileHandler(try await export(to: folder, contentType: contentType))
        }
    }

    // MARK: Receiving

    public init(importing data: Data, contentType: UTType?) async throws {
        let forms = transferForms(for: Self.self)
        do {
            guard let form = forms.first(where: { $0.isImported && (contentType == nil || $0.type == contentType) })
            else { throw TransferableSupportError.importFailed }
            self = try await form.item(from: data)
        } catch {
            throw TransferableSupportError.importFailed
        }
    }

    public init(importing file: URL, contentType: UTType?) async throws {
        do {
            guard let form = transferForms(for: Self.self).first(where: { $0.isImported && $0.type == contentType })
            else { throw TransferableSupportError.importFailed }
            self = try await form.item(from: ReceivedTransferredFile(file: file, isOriginalFile: true))
        } catch {
            throw TransferableSupportError.importFailed
        }
    }
}

// MARK: The ready-made types

extension String: Transferable {
    public static var transferRepresentation: some TransferRepresentation {
        DataRepresentation<String>(contentType: .utf8PlainText) { text in
            Data(text.utf8)
        } importing: { data in
            guard let text = String(data: data, encoding: .utf8) else { throw TransferableSupportError.importFailed }
            return text
        }
    }
}

extension Data: Transferable {
    public static var transferRepresentation: some TransferRepresentation {
        DataRepresentation<Data>(contentType: .data) { $0 } importing: { $0 }
    }
}

extension URL: Transferable {
    public static var transferRepresentation: some TransferRepresentation {
        DataRepresentation<URL>(contentType: .url) { try $0.travelingData() } importing: { try URL(traveling: $0) }
        DataRepresentation<URL>(contentType: .fileURL) { try $0.travelingData() } importing: { try URL(traveling: $0) }
            .exportingCondition { $0.isFileURL }
    }

    /// A short list: the link, what it is relative to, and room for more facts.
    private func travelingData() throws -> Data {
        let list: [Any] = [relativeString, baseURL?.absoluteString ?? "", [String: Any]()]
        return try PropertyListSerialization.data(fromPropertyList: list, format: .binary, options: 0)
    }

    /// Reads such a list or plain text.
    private init(traveling data: Data) throws {
        let list = try? PropertyListSerialization.propertyList(from: data, options: [], format: nil) as? [Any]
        let base = (list?.dropFirst().first as? String).flatMap { $0.isEmpty ? nil : URL(string: $0) }
        guard let text = list?.first as? String ?? String(data: data, encoding: .utf8),
            let made = URL(string: text, relativeTo: base)
        else { throw TransferableSupportError.importFailed }
        self = made
    }
}

extension AttributedString: Transferable {
    public static var transferRepresentation: some TransferRepresentation {
        DataRepresentation<AttributedString>(contentType: .flatRTFD) { text in
            try text.written(as: .rtfd)
        } importing: { data in
            try AttributedString(reading: data, as: .rtfd)
        }
        DataRepresentation<AttributedString>(contentType: .rtf) { text in
            try text.written(as: .rtf)
        } importing: { data in
            try AttributedString(reading: data, as: .rtf)
        }
        DataRepresentation<AttributedString>(importedContentType: .html) { data in
            try AttributedString(reading: data, as: .html)
        }
        ProxyRepresentation<AttributedString, String> { text in
            String(text.characters)
        } importing: { text in
            AttributedString(text)
        }
    }

    private func written(as type: NSAttributedString.DocumentType) throws -> Data {
        let text = try NSAttributedString(self, including: \.uiKit)
        return try text.data(
            from: NSRange(location: 0, length: text.length), documentAttributes: [.documentType: type])
    }

    private init(reading data: Data, as type: NSAttributedString.DocumentType) throws {
        let text = try NSAttributedString(data: data, options: [.documentType: type], documentAttributes: nil)
        self = try AttributedString(text, including: \.uiKit)
    }
}
