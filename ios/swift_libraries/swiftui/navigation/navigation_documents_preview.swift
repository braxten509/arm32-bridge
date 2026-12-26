// Connects preview titles to the document shown by a navigation page.
//
// Used by document title controls and UIKit scene delegates.
// Uses the existing document modifier and the scene builder.
//
// Main parts, in order: UIKit scene delegates and document preview overloads.

import UIKit

public protocol UIHostingSceneDelegate: UISceneDelegate {
    associatedtype RootScene: Scene
    @SceneBuilder static var rootScene: RootScene { get }
}

#if canImport(CoreTransferable)
import CoreTransferable

extension View {
    nonisolated public func navigationDocument<Document: Transferable, Picture: Transferable, Icon: Transferable>(
        _ document: Document, preview: SharePreview<Picture, Icon>
    ) -> some View {
        return documentWithNavigationPreview(document, preview: preview)
    }

    nonisolated public func navigationDocument<Document: Transferable, Picture: Transferable>(
        _ document: Document, preview: SharePreview<Picture, Never>
    ) -> some View {
        return documentWithNavigationPreview(document, preview: preview)
    }

    nonisolated public func navigationDocument<Document: Transferable, Icon: Transferable>(
        _ document: Document, preview: SharePreview<Never, Icon>
    ) -> some View {
        return documentWithNavigationPreview(document, preview: preview)
    }

    nonisolated public func navigationDocument<Document: Transferable>(
        _ document: Document, preview: SharePreview<Never, Never>
    ) -> some View {
        return documentWithNavigationPreview(document, preview: preview)
    }

    nonisolated private func documentWithNavigationPreview<Document: Transferable>(
        _ document: Document, preview: Any
    ) -> some View {
        let content = Mirror(reflecting: preview).children
        let title = content.compactMap { $0.value as? Text }.first
        return navigationDocument(document).modifier(NavigationChromeModifier { chrome, environment in
            if chrome.title == nil, let title {
                chrome.title = title._resolveText(in: environment)
            }
        })
    }
}
#endif
