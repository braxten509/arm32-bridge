// Shares the document being displayed by a navigation screen.
//
// Used by view modifiers that attach a file to a document title.
// Uses the hosting controller and UIKit's document information.
//
// Main parts, in order: document attributes and the view modifier.

import Foundation
import UIKit

#if canImport(CoreTransferable)
    import CoreTransferable
#endif

private nonisolated struct NavigationDocument: ViewModifier {
    let url: URL
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let node = inputs.node
        let url = modifier.value.url
        node.updates.afterwards { [weak node] in
            guard let node, !node.isGone else { return }
            onMain {
                guard let controller = RunningApp.current?.presenter else { return }
                let activity = NSUserActivity(activityType: "com.apple.document")
                activity.title = url.lastPathComponent
                activity.addUserInfoEntries(from: ["NSUserActivityDocumentURL": url])
                controller.userActivity = activity
                node.atEnd { [weak controller] in
                    onMain {
                        if controller?.userActivity === activity { controller?.userActivity = nil }
                    }
                }
            }
        }
        return body(_Graph(), inputs)
    }
}

extension View {
    nonisolated public func navigationDocument(_ url: URL) -> some View {
        return modifier(NavigationDocument(url: url))
    }

    #if canImport(CoreTransferable)
        nonisolated public func navigationDocument<Document: Transferable>(_ document: Document) -> some View {
            return modifier(TransferDocument(document: document))
        }
    #endif
}

#if canImport(CoreTransferable)
    private nonisolated struct TransferDocument<Document: Transferable>: ViewModifier {
        let document: Document
        typealias Body = Never

        static func _makeView(
            modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
        ) -> _ViewOutputs {
            let node = inputs.node
            let document = modifier.value.document
            node.updates.afterwards { [weak node] in
                guard let node, !node.isGone else { return }
                onMain {
                    guard let controller = RunningApp.current?.presenter else { return }
                    let provider = NSItemProvider()
                    provider.register(document)
                    let configuration = UIActivityItemsConfiguration(itemProviders: [provider])
                    controller.activityItemsConfiguration = configuration
                    node.atEnd { [weak controller] in
                        onMain {
                            if controller?.activityItemsConfiguration === configuration {
                                controller?.activityItemsConfiguration = nil
                            }
                        }
                    }
                }
            }
            return body(_Graph(), inputs)
        }
    }
#endif
