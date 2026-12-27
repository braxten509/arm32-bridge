// Opens, exports, and moves files with the system document picker.
//
// Used by SwiftUI file presentation modifiers.
// Uses UIKit document pickers and temporary copies for exports.
//
// Main parts, in order: picker delivery, importing, moving, and exporting.

import Foundation
import UIKit
#if canImport(UniformTypeIdentifiers)
    import UniformTypeIdentifiers
    #if canImport(CoreTransferable)
        import CoreTransferable
    #endif

    private enum FilePickerProblem: LocalizedError {
        case noFile, unavailableRepresentation

        var errorDescription: String? {
            switch self {
            case .noFile: return NSLocalizedString("No file was selected.", comment: "")
            case .unavailableRepresentation: return NSLocalizedString("The file could not be exported.", comment: "")
            }
        }
    }

    @MainActor
    private final class PickerCallbacks: NSObject, UIDocumentPickerDelegate {
        weak var delivery: PresentationDelivery?
        let complete: (Result<[URL], any Error>) -> Void
        let cancel: () -> Void
        var cleanup: URL?

        init(
            delivery: PresentationDelivery, complete: @escaping (Result<[URL], any Error>) -> Void,
            cancel: @escaping () -> Void
        ) {
            self.delivery = delivery
            self.complete = complete
            self.cancel = cancel
        }

        deinit {
            if let cleanup { try? FileManager.default.removeItem(at: cleanup) }
        }

        func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
            delivery?.selected { complete(.success(urls)) }
        }

        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
            delivery?.selected(cancel)
        }
    }

    private nonisolated struct FilePickerModifier: ViewModifier {
        let isPresented: Binding<Bool>
        let identities: () -> AnyHashable?
        let makePicker: @MainActor (PickerCallbacks) -> UIViewController
        let complete: (Result<[URL], any Error>) -> Void
        let cancel: () -> Void
        typealias Body = Never

        static func _makeView(
            modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
        ) -> _ViewOutputs {
            let value = modifier.value
            let environment = inputs.environment
            let delivered = DeliveredPresentation {
                guard value.isPresented.wrappedValue, let identity = value.identities() else { return nil }
                return PresentationRequest(
                    identity: identity, clear: { value.isPresented.wrappedValue = false },
                    build: { delivery, _ in
                        let callbacks = PickerCallbacks(
                            delivery: delivery, complete: value.complete, cancel: value.cancel
                        )
                        delivery.keptDelegate = callbacks
                        let controller = value.makePicker(callbacks)
                        if let picker = controller as? UIDocumentPickerViewController {
                            picker.delegate = callbacks
                            picker.directoryURL = environment[FileDialogDirectoryKey.self]
                        }
                        return controller
                    })
            }
            return DeliveredPresentation._makeView(modifier: _GraphValue(delivered), inputs: inputs, body: body)
        }
    }

    func firstPicked(_ result: Result<[URL], any Error>) -> Result<URL, any Error> {
        return result.flatMap { urls in
            guard let first = urls.first else { return .failure(FilePickerProblem.noFile) }
            return .success(first)
        }
    }

    extension View {
        nonisolated public func fileImporter(
            isPresented: Binding<Bool>, allowedContentTypes: [UTType],
            onCompletion: @escaping (Result<URL, any Error>) -> Void
        ) -> some View {
            return fileImporter(
                isPresented: isPresented, allowedContentTypes: allowedContentTypes, allowsMultipleSelection: false,
                onCompletion: { onCompletion(firstPicked($0)) })
        }

        nonisolated public func fileImporter(
            isPresented: Binding<Bool>, allowedContentTypes: [UTType], allowsMultipleSelection: Bool,
            onCompletion: @escaping (Result<[URL], any Error>) -> Void
        ) -> some View {
            return fileImporter(
                isPresented: isPresented, allowedContentTypes: allowedContentTypes,
                allowsMultipleSelection: allowsMultipleSelection, onCompletion: onCompletion, onCancellation: {})
        }

        nonisolated public func fileImporter(
            isPresented: Binding<Bool>, allowedContentTypes: [UTType], allowsMultipleSelection: Bool,
            onCompletion: @escaping (Result<[URL], any Error>) -> Void, onCancellation: @escaping () -> Void
        ) -> some View {
            return modifier(FilePickerModifier(
                isPresented: isPresented, identities: { true },
                makePicker: { _ in
                    let picker = UIDocumentPickerViewController(forOpeningContentTypes: allowedContentTypes)
                    picker.allowsMultipleSelection = allowsMultipleSelection
                    return picker
                },
                complete: onCompletion, cancel: onCancellation))
        }

        nonisolated public func fileMover(
            isPresented: Binding<Bool>, file: URL?, onCompletion: @escaping (Result<URL, any Error>) -> Void
        ) -> some View {
            return fileMover(isPresented: isPresented, file: file, onCompletion: onCompletion, onCancellation: {})
        }

        nonisolated public func fileMover(
            isPresented: Binding<Bool>, file: URL?, onCompletion: @escaping (Result<URL, any Error>) -> Void,
            onCancellation: @escaping () -> Void
        ) -> some View {
            return fileMover(
                isPresented: isPresented, files: file.map { [$0] } ?? [],
                onCompletion: { onCompletion(firstPicked($0)) }, onCancellation: onCancellation)
        }

        nonisolated public func fileMover<Files: Collection>(
            isPresented: Binding<Bool>, files: Files, onCompletion: @escaping (Result<[URL], any Error>) -> Void
        ) -> some View where Files.Element == URL {
            return fileMover(isPresented: isPresented, files: files, onCompletion: onCompletion, onCancellation: {})
        }

        nonisolated public func fileMover<Files: Collection>(
            isPresented: Binding<Bool>, files: Files, onCompletion: @escaping (Result<[URL], any Error>) -> Void,
            onCancellation: @escaping () -> Void
        ) -> some View where Files.Element == URL {
            let urls = Array(files)
            return modifier(FilePickerModifier(
                isPresented: isPresented, identities: { urls.isEmpty ? nil : AnyHashable(urls) },
                makePicker: { _ in UIDocumentPickerViewController(forExporting: urls, asCopy: false) },
                complete: onCompletion, cancel: onCancellation))
        }
    }

    @MainActor
    private final class PreparingExport: UIViewController {
        var prepare: (() async throws -> [URL])?
        var callbacks: PickerCallbacks?
        private var task: Task<Void, Never>?

        override func viewDidLoad() {
            super.viewDidLoad()
            view.backgroundColor = .systemBackground
            let progress = UIActivityIndicatorView(style: .medium)
            progress.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(progress)
            NSLayoutConstraint.activate([
                progress.centerXAnchor.constraint(equalTo: view.centerXAnchor),
                progress.centerYAnchor.constraint(equalTo: view.centerYAnchor)
            ])
            progress.startAnimating()
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            guard task == nil, let prepare, let callbacks else { return }
            task = Task { [weak self] in
                do {
                    let urls = try await prepare()
                    try Task.checkCancellation()
                    guard let self, self.presentingViewController != nil else { return }
                    let picker = UIDocumentPickerViewController(forExporting: urls, asCopy: true)
                    picker.delegate = callbacks
                    picker.modalPresentationStyle = .fullScreen
                    self.present(picker, animated: false)
                } catch is CancellationError {
                    return
                } catch {
                    callbacks.delivery?.selected { callbacks.complete(.failure(error)) }
                }
            }
        }

        override func viewDidDisappear(_ animated: Bool) {
            super.viewDidDisappear(animated)
            if isBeingDismissed { task?.cancel() }
        }
    }

    extension View {
        nonisolated func exportFiles(
            presented: Binding<Bool>, count: Int,
            write: @escaping @MainActor (URL) async throws -> [URL],
            complete: @escaping (Result<[URL], any Error>) -> Void, cancel: @escaping () -> Void
        ) -> some View {
            return modifier(FilePickerModifier(
                isPresented: presented, identities: { count > 0 ? AnyHashable(count) : nil },
                makePicker: { callbacks in
                    let controller = PreparingExport()
                    let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
                    callbacks.cleanup = directory
                    controller.callbacks = callbacks
                    controller.prepare = {
                        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
                        return try await write(directory)
                    }
                    return controller
                }, complete: complete, cancel: cancel))
        }
    }

    func exportDestination(_ directory: URL, name: String?, index: Int, type: UTType) -> URL {
        let fallback = NSLocalizedString("Untitled", comment: "")
        let label = name.map { URL(fileURLWithPath: $0).lastPathComponent } ?? fallback
        var destination = directory.appendingPathComponent(index == 0 ? label : "\(label) \(index + 1)")
        if destination.pathExtension.isEmpty, let suffix = type.preferredFilenameExtension {
            destination.appendPathExtension(suffix)
        }
        return destination
    }

    func writeWrapped(_ wrapper: FileWrapper, to destination: URL) throws -> URL {
        try wrapper.write(to: destination, options: .atomic, originalContentsURL: nil)
        return destination
    }

    #if canImport(CoreTransferable)
        func exportTransfer<T: Transferable>(_ value: T, to destination: URL, types: [UTType]) async throws -> URL {
            let provider = NSItemProvider()
            provider.register(value)
            let registered = provider.registeredTypeIdentifiers
            guard let identifier = registered.first(where: { identifier in
                guard !types.isEmpty else { return true }
                return UTType(identifier).map { type in types.contains { type.conforms(to: $0) } } ?? false
            }) else { throw FilePickerProblem.unavailableRepresentation }
            let output = destination.pathExtension.isEmpty
                ? UTType(identifier)?.preferredFilenameExtension.map { destination.appendingPathExtension($0) }
                    ?? destination
                : destination
            return try await withCheckedThrowingContinuation { continuation in
                provider.loadFileRepresentation(forTypeIdentifier: identifier) { url, error in
                    do {
                        if let error { throw error }
                        guard let url else { throw FilePickerProblem.unavailableRepresentation }
                        try FileManager.default.copyItem(at: url, to: output)
                        continuation.resume(returning: output)
                    } catch {
                        continuation.resume(throwing: error)
                    }
                }
            }
        }
    #endif
#endif
