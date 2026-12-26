// The four ways to write a value out: as coded data, data, a file, or another type that travels.
//
// Used by games' types and by the ready-made ones.
// Uses `forms.swift`'s list.
//
// Main parts, in order: coded, data, files, and proxies.

import Combine
import Foundation
import UniformTypeIdentifiers

@preconcurrency
public struct CodableRepresentation<Item, Encoder, Decoder>: TransferRepresentation, Sendable
where
    Item: Transferable, Item: Decodable, Item: Encodable, Encoder: TopLevelEncoder, Encoder: Sendable,
    Decoder: TopLevelDecoder, Decoder: Sendable, Encoder.Output == Data, Decoder.Input == Data
{
    public typealias Body = Never
    let contentType: UTType
    let encoder: Encoder
    let decoder: Decoder

    public init(for itemType: Item.Type = Item.self, contentType: UTType)
    where Encoder == JSONEncoder, Decoder == JSONDecoder {
        self.init(for: itemType, contentType: contentType, encoder: JSONEncoder(), decoder: JSONDecoder())
    }

    public init(for itemType: Item.Type = Item.self, contentType: UTType, encoder: Encoder, decoder: Decoder) {
        self.contentType = contentType
        self.encoder = encoder
        self.decoder = decoder
    }
}

extension CodableRepresentation: TransferFormSource {
    var anyForms: Any {
        var form = TransferForm<Item>(type: contentType)
        form.exportData = { [encoder] in try encoder.encode($0) }
        form.importData = { [decoder] in try decoder.decode(Item.self, from: $0) }
        return [form]
    }
}

public struct DataRepresentation<Item: Transferable>: TransferRepresentation {
    public typealias Body = Never
    let form: TransferForm<Item>

    public init(
        contentType: UTType, exporting: @escaping @Sendable (Item) async throws -> Data,
        importing: @escaping @Sendable (Data) async throws -> Item
    ) {
        form = TransferForm(type: contentType, exportData: exporting, importData: importing)
    }

    public init(exportedContentType: UTType, exporting: @escaping @Sendable (Item) async throws -> Data) {
        form = TransferForm(type: exportedContentType, exportData: exporting)
    }

    public init(importedContentType: UTType, importing: @escaping @Sendable (Data) async throws -> Item) {
        form = TransferForm(type: importedContentType, importData: importing)
    }
}

extension DataRepresentation: TransferFormSource {
    var anyForms: Any { return [form] }
}

// MARK: Files

public struct SentTransferredFile: Sendable {
    public let file: URL
    public let allowAccessingOriginalFile: Bool

    public init(_ file: URL, allowAccessingOriginalFile: Bool = false) {
        self.file = file
        self.allowAccessingOriginalFile = allowAccessingOriginalFile
    }
}

public struct ReceivedTransferredFile: Sendable {
    public let file: URL
    public let isOriginalFile: Bool
}

public struct FileRepresentation<Item: Transferable>: TransferRepresentation {
    public typealias Body = Never
    let form: TransferForm<Item>

    public init(
        contentType: UTType, shouldAttemptToOpenInPlace: Bool = false,
        exporting: @escaping @Sendable (Item) async throws -> SentTransferredFile,
        importing: @escaping @Sendable (ReceivedTransferredFile) async throws -> Item
    ) {
        form = TransferForm(
            type: contentType, exportFile: exporting, importFile: importing, opensInPlace: shouldAttemptToOpenInPlace)
    }

    public init(
        exportedContentType: UTType, shouldAllowToOpenInPlace: Bool = false,
        exporting: @escaping @Sendable (Item) async throws -> SentTransferredFile
    ) {
        form = TransferForm(
            type: exportedContentType, exportFile: exporting, opensInPlace: shouldAllowToOpenInPlace)
    }

    public init(
        importedContentType: UTType, shouldAttemptToOpenInPlace: Bool = false,
        importing: @escaping @Sendable (ReceivedTransferredFile) async throws -> Item
    ) {
        form = TransferForm(
            type: importedContentType, importFile: importing, opensInPlace: shouldAttemptToOpenInPlace)
    }
}

extension FileRepresentation: TransferFormSource {
    var anyForms: Any { return [form] }
}

// MARK: Proxies

public struct ProxyRepresentation<Item: Transferable, ProxyRepresentation: Transferable>: TransferRepresentation {
    public typealias Body = Never
    /// The exporter, and the same one where it doesn't have to be waited for.
    let out: (@Sendable (Item) async throws -> ProxyRepresentation)?
    let plainOut: (@Sendable (Item) throws -> ProxyRepresentation)?
    let back: (@Sendable (ProxyRepresentation) async throws -> Item)?

    public init(importing: @escaping @Sendable (ProxyRepresentation) throws -> Item) {
        (out, plainOut, back) = (nil, nil, importing)
    }

    public init(importing: @escaping @Sendable (ProxyRepresentation) async throws -> Item) {
        (out, plainOut, back) = (nil, nil, importing)
    }

    public init(exporting: @escaping @Sendable (Item) throws -> ProxyRepresentation) {
        (out, plainOut, back) = (exporting, exporting, nil)
    }

    public init(exporting: @escaping @Sendable (Item) async throws -> ProxyRepresentation) {
        (out, plainOut, back) = (exporting, nil, nil)
    }

    public init(
        exporting: @escaping @Sendable (Item) throws -> ProxyRepresentation,
        importing: @escaping @Sendable (ProxyRepresentation) throws -> Item
    ) {
        (out, plainOut, back) = (exporting, exporting, importing)
    }

    public init(
        exporting: @escaping @Sendable (Item) async throws -> ProxyRepresentation,
        importing: @escaping @Sendable (ProxyRepresentation) async throws -> Item
    ) {
        (out, plainOut, back) = (exporting, nil, importing)
    }

    public init(
        exporting: @escaping @Sendable (Item) throws -> ProxyRepresentation,
        importing: @escaping @Sendable (ProxyRepresentation) async throws -> Item
    ) {
        (out, plainOut, back) = (exporting, exporting, importing)
    }
}

extension ProxyRepresentation: TransferFormSource {
    var anyForms: Any {
        return transferForms(for: ProxyRepresentation.self).map { $0.turned(out: out, plainOut: plainOut, back: back) }
    }
}
