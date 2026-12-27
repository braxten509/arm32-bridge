// Presents transferable items through the system share sheet.
//
// Used by SwiftUI ShareLink buttons.
// Uses item providers and UIKit's activity controller.
//
// Main parts, in order: share previews, share links, and activity item sources.

import Foundation
import UIKit

#if canImport(CoreTransferable)
    import CoreTransferable
    #if canImport(LinkPresentation)
        import LinkPresentation
    #endif

    public struct SharePreview<Image: Transferable, Icon: Transferable> {
        let title: Text
        let image: Image?
        let icon: Icon?

        init(previewTitle: Text, image: Image?, icon: Icon?) {
            self.title = previewTitle
            self.image = image
            self.icon = icon
        }
    }

    nonisolated public struct DefaultShareLinkLabel: View {
        let title: Text?

        nonisolated public var body: some View {
            return Label {
                title ?? Text("Share")
            } icon: {
                Image(systemName: "square.and.arrow.up")
            }
        }
    }

    nonisolated public struct ShareLink<Data, PreviewImage, PreviewIcon, Label>: View where
        Data: RandomAccessCollection, Data.Element: Transferable,
        PreviewImage: Transferable, PreviewIcon: Transferable, Label: View
    {
        private let items: Data
        private let subject: Text?
        private let message: Text?
        private let preview: ((Data.Element) -> SharePreview<PreviewImage, PreviewIcon>)?
        private let label: Label

        init(
            payload: Data, subject: Text?, message: Text?,
            previews: ((Data.Element) -> SharePreview<PreviewImage, PreviewIcon>)?, label: Label
        ) {
            items = payload
            self.subject = subject
            self.message = message
            preview = previews
            self.label = label
        }

        nonisolated public var body: some View {
            return ShareButton(items: items, subject: subject, message: message, preview: preview, label: label)
        }
    }

    private nonisolated struct ShareButton<Data, PreviewImage, PreviewIcon, Label>: View where
        Data: RandomAccessCollection, Data.Element: Transferable,
        PreviewImage: Transferable, PreviewIcon: Transferable, Label: View
    {
        let items: Data
        let subject: Text?
        let message: Text?
        let preview: ((Data.Element) -> SharePreview<PreviewImage, PreviewIcon>)?
        let label: Label

        @State private var isPresented = false

        var body: some View {
            let shown = $isPresented
            return Button(action: { isPresented = true }) { label }
                .disabled(items.isEmpty)
                .modifier(SharePresentation<Data, PreviewImage, PreviewIcon>(
                    items: items, subject: subject, message: message, preview: preview, isPresented: shown))
        }
    }

    private nonisolated struct SharePresentation<Data, PreviewImage, PreviewIcon>: ViewModifier where
        Data: RandomAccessCollection, Data.Element: Transferable,
        PreviewImage: Transferable, PreviewIcon: Transferable
    {
        let items: Data
        let subject: Text?
        let message: Text?
        let preview: ((Data.Element) -> SharePreview<PreviewImage, PreviewIcon>)?
        let isPresented: Binding<Bool>
        typealias Body = Never

        static func _makeView(
            modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
        ) -> _ViewOutputs {
            let value = modifier.value
            let environment = inputs.environment
            let delivered = DeliveredPresentation {
                guard value.isPresented.wrappedValue, !value.items.isEmpty else { return nil }
                return PresentationRequest(
                    identity: true, clear: { value.isPresented.wrappedValue = false }, build: { delivery, owner in
                        let subject = value.subject?._resolveText(in: environment) ?? ""
                        var shareItems: [Any] = value.items.map { item in
                            let source = ShareActivityItem(value: item, subject: subject)
                            #if canImport(LinkPresentation)
                                if let preview = value.preview?(item) {
                                    let metadata = LPLinkMetadata()
                                    metadata.title = preview.title._resolveText(in: environment)
                                    metadata.originalURL = item as? URL
                                    if let image = preview.image { metadata.imageProvider = shareProvider(image) }
                                    if let icon = preview.icon { metadata.iconProvider = shareProvider(icon) }
                                    source.metadata = metadata
                                }
                            #endif
                            return source
                        }
                        if let message = value.message?._resolveText(in: environment) { shareItems.append(message) }
                        let controller = UIActivityViewController(activityItems: shareItems, applicationActivities: nil)
                        controller.completionWithItemsHandler = { [weak delivery] _, _, _, _ in
                            onMain { delivery?.dismiss() }
                        }
                        if let popover = controller.popoverPresentationController {
                            let spot = delivery.attachment
                            popover.sourceView = owner.view
                            popover.sourceRect = owner.view.convert(spot.onScreen(spot.visible), from: nil)
                        }
                        return controller
                    })
            }
            return DeliveredPresentation._makeView(modifier: _GraphValue(delivered), inputs: inputs, body: body)
        }
    }

    private func shareProvider<Item: Transferable>(_ value: Item) -> NSItemProvider {
        let provider = NSItemProvider()
        provider.register(value)
        return provider
    }

    @MainActor
    private final class ShareActivityItem: NSObject, UIActivityItemSource {
        let item: Any
        let subject: String
        #if canImport(LinkPresentation)
            var metadata: LPLinkMetadata?
        #endif

        init<Item: Transferable>(value: Item, subject: String) {
            if let url = value as? URL { item = url }
            else if let text = value as? String { item = text }
            else { item = shareProvider(value) }
            self.subject = subject
        }

        func activityViewControllerPlaceholderItem(_ activityViewController: UIActivityViewController) -> Any {
            return item
        }

        func activityViewController(
            _ activityViewController: UIActivityViewController,
            itemForActivityType activityType: UIActivity.ActivityType?
        ) -> Any? { return item }

        func activityViewController(
            _ activityViewController: UIActivityViewController,
            subjectForActivityType activityType: UIActivity.ActivityType?
        ) -> String { return subject }

        #if canImport(LinkPresentation)
            func activityViewControllerLinkMetadata(
                _ activityViewController: UIActivityViewController
            ) -> LPLinkMetadata? {
                return metadata
            }
        #endif
    }
#endif
