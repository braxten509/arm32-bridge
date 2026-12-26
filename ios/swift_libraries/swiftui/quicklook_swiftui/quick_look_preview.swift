// Shows files over the screen with the system's own viewer.
//
// Used by programs that import both QuickLook and SwiftUI. Apple keeps it in a library of its own,
// `_QuickLook_SwiftUI`, and so do we. Uses our `SwiftUI` and QuickLook's viewer.
//
// Main parts, in order: the files handed to the viewer, showing and closing it, and the modifiers.
//
// The viewer is found by its name: importing QuickLook would bring in Apple's own SwiftUI.

import Foundation
import SwiftUI
import UIKit

@MainActor
private final class PreviewFiles: NSObject {
    var items: [URL] = []
    var closed: () -> Void = {}

    @objc(numberOfPreviewItemsInPreviewController:)
    func count(in viewer: UIViewController) -> Int { return items.count }

    @objc(previewController:previewItemAtIndex:)
    func item(in viewer: UIViewController, at index: Int) -> Any { return items[index] as NSURL }

    @objc(previewControllerDidDismiss:)
    func dismissed(_ viewer: UIViewController) { closed() }
}

/// An empty controller behind the view, over which the viewer comes up.
private struct PreviewPresenter: UIViewControllerRepresentable {
    let selection: Binding<URL?>
    let items: [URL]?

    @MainActor
    final class Coordinator {
        let files = PreviewFiles()
        weak var viewer: UIViewController?
    }

    func makeCoordinator() -> Coordinator { return Coordinator() }
    func makeUIViewController(context: Context) -> UIViewController { return UIViewController() }

    func updateUIViewController(_ controller: UIViewController, context: Context) {
        let coordinator = context.coordinator
        let shown = selection.wrappedValue
        let files = items ?? [shown].compactMap { $0 }
        guard let shown, let index = files.firstIndex(of: shown) else {
            coordinator.viewer?.dismiss(animated: true)
            coordinator.viewer = nil
            return
        }
        coordinator.files.closed = { [selection] in selection.wrappedValue = nil }
        if let viewer = coordinator.viewer {
            if coordinator.files.items != files {
                coordinator.files.items = files
                viewer.perform(NSSelectorFromString("reloadData"))
            }
            viewer.setValue(index, forKey: "currentPreviewItemIndex")
            return
        }
        guard let kind = NSClassFromString("QLPreviewController") as? UIViewController.Type else { return }
        let viewer = kind.init()
        coordinator.files.items = files
        coordinator.viewer = viewer
        viewer.setValue(coordinator.files, forKey: "dataSource")
        viewer.setValue(coordinator.files, forKey: "delegate")
        viewer.setValue(index, forKey: "currentPreviewItemIndex")
        // The controller may only now be on its way onto the screen itself.
        DispatchQueue.main.async { [weak controller] in controller?.present(viewer, animated: true) }
    }
}

extension View {
    nonisolated public func quickLookPreview(_ item: Binding<URL?>) -> some View {
        return background(PreviewPresenter(selection: item, items: nil))
    }

    nonisolated public func quickLookPreview<Items: RandomAccessCollection>(
        _ selection: Binding<URL?>, in items: Items
    ) -> some View where Items.Element == URL {
        return background(PreviewPresenter(selection: selection, items: Array(items)))
    }
}
