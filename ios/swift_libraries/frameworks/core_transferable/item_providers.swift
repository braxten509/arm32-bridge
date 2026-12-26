// Values that travel, offered through and read from an item provider.
//
// Used by games and by our SwiftUI for dragging, pasting and sharing.
// Uses `forms.swift` for the ways a value travels, and `NSItemProvider` for handing them over.
//
// Main parts, in order: offering a value, and reading one.

import Foundation
import UniformTypeIdentifiers

/// Carries what a provider's old-style blocks can't say is safe to send.
private struct Carried<Value>: @unchecked Sendable {
    let value: Value
}

extension NSItemProvider {
    public func register<T: Transferable>(_ transferable: @autoclosure @escaping @Sendable () -> T) {
        let item = transferable()
        if suggestedName == nil { suggestedName = item.suggestedFilename }
        for form in transferForms(for: T.self) where form.isExported && form.fits(item) {
            let visibility = NSItemProviderRepresentationVisibility(rawValue: form.visibility.rawValue) ?? .all
            if form.exportFile != nil {
                offerFile(item, form, visibility)
            } else {
                registerDataRepresentation(for: form.type, visibility: visibility) { done in
                    let done = Carried(value: done)
                    Task {
                        do { done.value(try await form.data(from: item), nil) } catch { done.value(nil, error) }
                    }
                    return nil
                }
            }
        }
    }

    private func offerFile<T: Transferable>(
        _ item: T, _ form: TransferForm<T>, _ visibility: NSItemProviderRepresentationVisibility
    ) {
        registerFileRepresentation(for: form.type, visibility: visibility, openInPlace: form.opensInPlace) { done in
            let done = Carried(value: done)
            Task {
                do {
                    guard let sent = try await form.exportFile?(item) else { return }
                    done.value(sent.file, sent.allowAccessingOriginalFile, nil)
                } catch {
                    done.value(nil, false, error)
                }
            }
            return nil
        }
    }

    // MARK: Reading

    public func loadTransferable<T: Transferable>(
        type transferableType: T.Type, completionHandler: @escaping @Sendable (Result<T, any Error>) -> Void
    ) -> Progress {
        let forms = transferForms(for: T.self).filter(\.isImported)
        let form = forms.first { hasItemConformingToTypeIdentifier($0.type.identifier) }
        guard let form else {
            completionHandler(.failure(TransferableSupportError.importNotSupported))
            return Progress(totalUnitCount: 1)
        }
        guard form.importFile != nil else {
            return loadDataRepresentation(for: form.type) { data, error in
                guard let data else {
                    completionHandler(.failure(error ?? TransferableSupportError.importFailed))
                    return
                }
                Task { completionHandler(await outcome { try await form.item(from: data) }) }
            }
        }
        return loadFileRepresentation(for: form.type, openInPlace: form.opensInPlace) { file, isOriginal, error in
            guard let file else {
                completionHandler(.failure(error ?? TransferableSupportError.importFailed))
                return
            }
            // The file is gone when this block ends, unless it is the original one.
            let kept = isOriginal ? nil : keptCopy(of: file)
            let received = ReceivedTransferredFile(file: kept ?? file, isOriginalFile: isOriginal)
            Task {
                completionHandler(await outcome { try await form.item(from: received) })
                if let kept { try? FileManager.default.removeItem(at: kept.deletingLastPathComponent()) }
            }
        }
    }
}

private func outcome<T>(_ work: () async throws -> T) async -> Result<T, any Error> {
    do { return .success(try await work()) } catch { return .failure(error) }
}

private func keptCopy(of file: URL) -> URL? {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
    let place = folder.appendingPathComponent(file.lastPathComponent)
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    // A link costs nothing; another disk needs a real copy.
    if (try? FileManager.default.linkItem(at: file, to: place)) != nil { return place }
    return (try? FileManager.default.copyItem(at: file, to: place)) != nil ? place : nil
}
