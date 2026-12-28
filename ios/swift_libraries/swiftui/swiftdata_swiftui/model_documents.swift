// Documents that are stores: a document group whose files hold an app's models.
//
// Used by apps whose first screen is such a document group.
// Uses UIKit's document browser and one container for the file that is open.
//
// Main parts, in order: the document type, the six ways to make the scene, the open file and the browser.

import Foundation
import SwiftData
import SwiftUI
import UIKit
import UniformTypeIdentifiers

/// Stands for the document of a scene whose files are stores.
public struct ModelDocument {}

@available(*, unavailable)
extension ModelDocument: Sendable {}

/// What the files of one scene hold and how they are opened.
struct DocumentKind {
    let type: UTType
    let models: [any PersistentModel.Type]
    let plan: (any SchemaMigrationPlan.Type)?
    let editable: Bool
    let prepare: (ModelContext) -> Void

    @MainActor func open(_ url: URL) throws -> ModelContext {
        var types = models
        if let plan, let newest = plan.schemas.last { types = newest.models }
        let schema = Schema(types)
        let settings = ModelConfiguration(schema: schema, url: url, allowsSave: editable)
        let container = try ModelContainer(for: schema, migrationPlan: plan, configurations: [settings])
        return container.mainContext
    }
}

extension DocumentGroup where Document == ModelDocument {
    nonisolated public init(
        editing contentType: UTType, migrationPlan: any SchemaMigrationPlan.Type,
        editor: @escaping () -> Content, prepareDocument: @escaping (ModelContext) -> Void = { _ in }
    ) {
        self.init(
            DocumentKind(type: contentType, models: [], plan: migrationPlan, editable: true, prepare: prepareDocument),
            content: editor)
    }

    nonisolated public init(
        viewing contentType: UTType, migrationPlan: any SchemaMigrationPlan.Type, viewer: @escaping () -> Content
    ) {
        self.init(
            DocumentKind(type: contentType, models: [], plan: migrationPlan, editable: false, prepare: { _ in }),
            content: viewer)
    }

    nonisolated public init(
        editing modelType: any PersistentModel.Type, contentType: UTType, editor: @escaping () -> Content,
        prepareDocument: @escaping (ModelContext) -> Void = { _ in }
    ) {
        self.init(editing: [modelType], contentType: contentType, editor: editor, prepareDocument: prepareDocument)
    }

    nonisolated public init(
        editing modelTypes: [any PersistentModel.Type], contentType: UTType, editor: @escaping () -> Content,
        prepareDocument: @escaping (ModelContext) -> Void = { _ in }
    ) {
        self.init(
            DocumentKind(type: contentType, models: modelTypes, plan: nil, editable: true, prepare: prepareDocument),
            content: editor)
    }

    nonisolated public init(
        viewing modelType: any PersistentModel.Type, contentType: UTType, viewer: @escaping () -> Content
    ) {
        self.init(viewing: [modelType], contentType: contentType, viewer: viewer)
    }

    nonisolated public init(
        viewing modelTypes: [any PersistentModel.Type], contentType: UTType, viewer: @escaping () -> Content
    ) {
        self.init(
            DocumentKind(type: contentType, models: modelTypes, plan: nil, editable: false, prepare: { _ in }),
            content: viewer)
    }

    private nonisolated init(_ kind: DocumentKind, content: @escaping () -> Content) {
        self.init(_browser: AnyView(ModelDocumentBrowser(kind: kind, content: content)))
    }
}

/// The file that is shown. Its security scope is held while it is.
private final class OpenStore {
    let context: ModelContext
    private let url: URL
    private let accessGranted: Bool

    @MainActor init(_ url: URL, _ kind: DocumentKind, isNew: Bool) throws {
        self.url = url
        accessGranted = url.startAccessingSecurityScopedResource()
        do {
            context = try kind.open(url)
        } catch {
            if accessGranted { url.stopAccessingSecurityScopedResource() }
            throw error
        }
        if isNew {
            kind.prepare(context)
            try context.save()
        }
    }

    func save() { try? context.save() }

    deinit { if accessGranted { url.stopAccessingSecurityScopedResource() } }
}

private nonisolated struct ModelDocumentBrowser<Content: View>: View {
    let kind: DocumentKind
    let content: () -> Content

    @State fileprivate var opened: OpenStore?

    @MainActor var body: some View {
        if let opened {
            content()
                .modelContext(opened.context)
                .onOpenURL { open($0, isNew: false) }
                .onDisappear { opened.save() }
        } else {
            StorePicker(
                type: kind.type, open: { open($0, isNew: false) },
                create: kind.editable ? { open(newFile(), isNew: true) } : nil
            )
            .onOpenURL { open($0, isNew: false) }
        }
    }

    /// A name no file in Documents has yet.
    private func newFile() -> URL {
        let folder = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        let ending = kind.type.preferredFilenameExtension ?? "store"
        var url = folder.appendingPathComponent("Untitled.\(ending)")
        var number = 2
        while FileManager.default.fileExists(atPath: url.path) {
            url = folder.appendingPathComponent("Untitled \(number).\(ending)")
            number += 1
        }
        return url
    }

    @MainActor private func open(_ url: URL, isNew: Bool) {
        do {
            opened?.save()
            opened = try OpenStore(url, kind, isNew: isNew)
        } catch {
            let alert = UIAlertController(title: nil, message: error.localizedDescription, preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: NSLocalizedString("OK", comment: ""), style: .default))
            var shown = UIApplication.shared.windows.first { $0.isKeyWindow }?.rootViewController
            while let above = shown?.presentedViewController { shown = above }
            shown?.present(alert, animated: true)
        }
    }
}

private struct StorePicker: UIViewControllerRepresentable {
    let type: UTType
    let open: (URL) -> Void
    let create: (() -> Void)?

    final class Picked: NSObject, UIDocumentBrowserViewControllerDelegate {
        var open: (URL) -> Void = { _ in }
        var create: (() -> Void)?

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

    func makeCoordinator() -> Picked { Picked() }

    func makeUIViewController(context: Context) -> UIDocumentBrowserViewController {
        let browser = UIDocumentBrowserViewController(forOpening: [type])
        browser.delegate = context.coordinator
        return browser
    }

    func updateUIViewController(_ browser: UIDocumentBrowserViewController, context: Context) {
        browser.allowsDocumentCreation = create != nil
        context.coordinator.open = open
        context.coordinator.create = create
    }
}
