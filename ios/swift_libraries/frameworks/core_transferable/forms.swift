// The ways a value can travel, as one flat list each kind of representation fills.
//
// Used by the representations, the ready-made calls and item providers.
// Uses nothing but the content types.
//
// Main parts, in order: one form, the list of a type, picking forms, sending, receiving, and errors.

import Foundation
import UniformTypeIdentifiers

/// One way for a value to travel. What it can't do is nil.
struct TransferForm<Item>: Sendable {
    var type: UTType
    var exportData: (@Sendable (Item) async throws -> Data)?
    var exportFile: (@Sendable (Item) async throws -> SentTransferredFile)?
    var importData: (@Sendable (Data) async throws -> Item)?
    var importFile: (@Sendable (ReceivedTransferredFile) async throws -> Item)?
    /// Export-only proxies are listed for importing too.
    var isListedForImport = false
    var visibility = TransferRepresentationVisibility.all
    var fileName: (@Sendable (Item) -> String?)?
    var condition: (@Sendable (Item) -> Bool)?
    var opensInPlace = false

    var isExported: Bool { return exportData != nil || exportFile != nil }
    var isImported: Bool { return importData != nil || importFile != nil }

    func fits(_ item: Item) -> Bool {
        return condition?(item) ?? true
    }

    /// The same form for a type that turns itself into this one and back.
    func turned<Other>(
        out: (@Sendable (Other) async throws -> Item)?, plainOut: (@Sendable (Other) throws -> Item)?,
        back: (@Sendable (Item) async throws -> Other)?
    ) -> TransferForm<Other> {
        var made = TransferForm<Other>(type: type)
        made.visibility = visibility
        made.opensInPlace = opensInPlace
        made.isListedForImport = isImported || isListedForImport
        if let out {
            if let exportData { made.exportData = { try await exportData(try await out($0)) } }
            if let exportFile { made.exportFile = { try await exportFile(try await out($0)) } }
        }
        if let back {
            if let importData { made.importData = { try await back(try await importData($0)) } }
            if let importFile { made.importFile = { try await back(try await importFile($0)) } }
        }
        if let plainOut {
            if let fileName { made.fileName = { (try? plainOut($0)).flatMap(fileName) } }
            if let condition { made.condition = { (try? plainOut($0)).map(condition) ?? false } }
        }
        return made
    }
}

// MARK: The list

/// What fills the list; everything else is asked for its body.
protocol TransferFormSource {
    /// A list of `TransferForm<Item>`.
    var anyForms: Any { get }
}

func transferForms<R: TransferRepresentation>(of representation: R) -> [TransferForm<R.Item>] {
    let forms: Any
    if let source = representation as? any TransferFormSource {
        forms = source.anyForms
    } else {
        forms = transferForms(of: representation.body)
    }
    return forms as? [TransferForm<R.Item>] ?? []
}

func transferForms<T: Transferable>(for type: T.Type) -> [TransferForm<T>] {
    if type == Never.self { return [] }
    return transferForms(of: T.transferRepresentation) as Any as? [TransferForm<T>] ?? []
}

/// Each content type once, in order.
func uniqueTypes<Item>(_ forms: [TransferForm<Item>]) -> [UTType] {
    var seen = Set<UTType>()
    return forms.map(\.type).filter { seen.insert($0).inserted }
}

// MARK: Sending

enum TransferableSupportError: Error {
    case importNotSupported, importFailed, exportFailed
}

/// The form a value travels in: exactly the type asked for, or the first one.
func sendingForm<T: Transferable>(_ item: T, _ type: UTType?) -> TransferForm<T>? {
    return transferForms(for: T.self).first { candidate in
        candidate.isExported && (type == nil || candidate.type == type) && candidate.fits(item)
    }
}

extension TransferForm {
    func data(from item: Item) async throws -> Data {
        if let exportData { return try await exportData(item) }
        guard let exportFile else { throw TransferableSupportError.exportFailed }
        return try Data(contentsOf: try await exportFile(item).file)
    }

    /// Puts the value into a folder and says where.
    func write(_ item: Item, into folder: URL) async throws -> URL {
        if let exportFile {
            let sent = try await exportFile(item).file
            let place = folder.appendingPathComponent(fileName?(item) ?? sent.lastPathComponent)
            if place.standardizedFileURL != sent.standardizedFileURL {
                try? FileManager.default.removeItem(at: place)
                try FileManager.default.copyItem(at: sent, to: place)
            }
            return place
        }
        let place = folder.appendingPathComponent(fileName?(item) ?? newFileName(for: type))
        try await data(from: item).write(to: place)
        return place
    }

    func item(from data: Data) async throws -> Item {
        if let importData { return try await importData(data) }
        guard let importFile else { throw TransferableSupportError.importFailed }
        return try await withShortFolder { folder in
            let place = folder.appendingPathComponent(newFileName(for: type))
            try data.write(to: place)
            return try await importFile(ReceivedTransferredFile(file: place, isOriginalFile: false))
        }
    }

    func item(from file: ReceivedTransferredFile) async throws -> Item {
        if let importFile { return try await importFile(file) }
        return try await item(from: try Data(contentsOf: file.file))
    }
}

/// A new name with the usual ending of the type, or of the one it belongs to.
func newFileName(for type: UTType) -> String {
    let root = URL(fileURLWithPath: "/")
    return root.appendingPathComponent(UUID().uuidString, conformingTo: type).lastPathComponent
}

/// Runs work with a folder of its own that is gone afterwards.
func withShortFolder<Result>(_ work: (URL) async throws -> Result) async throws -> Result {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    return try await work(folder)
}
