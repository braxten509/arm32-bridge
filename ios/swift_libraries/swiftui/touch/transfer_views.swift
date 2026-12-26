// Connects drag, drop, copy, and paste to UIKit item providers.
//
// Used by views that send or receive data.
// Uses UIKit drag and drop interactions around the view's layout group.
//
// Main parts, in order: drop values, the transfer view, and modifiers.

import CoreTransferable
import Dispatch
import Foundation
import UIKit
import UniformTypeIdentifiers

public enum DropOperation: Hashable, Sendable {
    case cancel, forbidden, copy, move
}

public struct DropProposal: Sendable {
    public let operation: DropOperation
    public let operationOutsideApplication: DropOperation?

    public init(operation: DropOperation) {
        self.operation = operation
        operationOutsideApplication = nil
    }
}

public struct DropInfo {
    public var location: CGPoint
    fileprivate let providers: [NSItemProvider]

    public func hasItemsConforming(to contentTypes: [UTType]) -> Bool {
        return !itemProviders(for: contentTypes).isEmpty
    }

    public func itemProviders(for contentTypes: [UTType]) -> [NSItemProvider] {
        return providers.filter { provider in
            contentTypes.contains { provider.hasItemConformingToTypeIdentifier($0.identifier) }
        }
    }

    public func hasItemsConforming(to types: [String]) -> Bool {
        return !itemProviders(for: types).isEmpty
    }

    public func itemProviders(for types: [String]) -> [NSItemProvider] {
        return providers.filter { provider in types.contains { provider.hasItemConformingToTypeIdentifier($0) } }
    }
}

@MainActor @preconcurrency
public protocol DropDelegate {
    func validateDrop(info: DropInfo) -> Bool
    func performDrop(info: DropInfo) -> Bool
    func dropEntered(info: DropInfo)
    func dropUpdated(info: DropInfo) -> DropProposal?
    func dropExited(info: DropInfo)
}

extension DropDelegate {
    public func validateDrop(info: DropInfo) -> Bool { return true }
    public func dropEntered(info: DropInfo) {}
    public func dropUpdated(info: DropInfo) -> DropProposal? { return nil }
    public func dropExited(info: DropInfo) {}
}

private struct DropHandler {
    var accepts: (DropInfo) -> Bool
    var targeted: (DropInfo, Bool) -> Void
    var proposal: (DropInfo) -> DropProposal?
    var receive: (DropInfo) -> Bool
}

private final class TransferPartsView: PartsView, UIDragInteractionDelegate, UIDropInteractionDelegate {
    var provider: (() -> NSItemProvider?)?
    var preview: (() -> UIView)?
    var drop: DropHandler?
    var copyProviders: (() -> [NSItemProvider])?
    var pasteProviders: (([NSItemProvider]) -> Void)?
    private lazy var dragInteraction = UIDragInteraction(delegate: self)
    private lazy var dropInteraction = UIDropInteraction(delegate: self)
    private var hasDrag = false
    private var hasDrop = false

    func configure() {
        if provider != nil && !hasDrag {
            dragInteraction.isEnabled = true
            addInteraction(dragInteraction)
            hasDrag = true
        }
        if drop != nil && !hasDrop {
            addInteraction(dropInteraction)
            hasDrop = true
        }
    }

    override var canBecomeFirstResponder: Bool { return copyProviders != nil || pasteProviders != nil }

    override func copy(_ sender: Any?) {
        if let copyProviders { UIPasteboard.general.itemProviders = copyProviders() } else { super.copy(sender) }
    }

    override func paste(_ sender: Any?) {
        if let pasteProviders { pasteProviders(UIPasteboard.general.itemProviders) } else { super.paste(sender) }
    }

    func dragInteraction(_ interaction: UIDragInteraction, itemsForBeginning session: UIDragSession) -> [UIDragItem] {
        guard let provider = provider?() else { return [] }
        return [UIDragItem(itemProvider: provider)]
    }

    func dragInteraction(
        _ interaction: UIDragInteraction, previewForLifting item: UIDragItem, session: UIDragSession
    ) -> UITargetedDragPreview? {
        guard let preview = preview?() else { return nil }
        if preview.bounds.size == .zero { preview.frame = bounds }
        let center = CGPoint(x: bounds.size.width / 2, y: bounds.size.height / 2)
        return UITargetedDragPreview(
            view: preview, parameters: UIDragPreviewParameters(),
            target: UIDragPreviewTarget(container: self, center: center))
    }

    private func info(_ session: UIDropSession) -> DropInfo {
        return DropInfo(location: session.location(in: self), providers: session.items.map { $0.itemProvider })
    }

    func dropInteraction(_ interaction: UIDropInteraction, canHandle session: UIDropSession) -> Bool {
        return drop?.accepts(info(session)) ?? false
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidEnter session: UIDropSession) {
        drop?.targeted(info(session), true)
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidExit session: UIDropSession) {
        drop?.targeted(info(session), false)
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidEnd session: UIDropSession) {
        drop?.targeted(info(session), false)
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidUpdate session: UIDropSession) -> UIDropProposal {
        switch drop?.proposal(info(session))?.operation ?? .copy {
        case .cancel: return UIDropProposal(operation: .cancel)
        case .forbidden: return UIDropProposal(operation: .forbidden)
        case .copy: return UIDropProposal(operation: .copy)
        case .move: return UIDropProposal(operation: session.localDragSession == nil ? .copy : .move)
        }
    }

    func dropInteraction(_ interaction: UIDropInteraction, performDrop session: UIDropSession) {
        _ = drop?.receive(info(session))
    }
}

private struct TransferModifier: ViewModifier {
    var provider: (() -> NSItemProvider?)?
    var preview: (() -> UIView)?
    var drop: DropHandler?
    var copy: (() -> [NSItemProvider])?
    var paste: (([NSItemProvider]) -> Void)?
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let value = modifier.value
            let view = node.kept["transfer group"] as? TransferPartsView ?? TransferPartsView()
            node.kept["transfer group"] = view
            return body(_Graph(), inputs).changing { item in
                grouped(item, inputs, "transfer group") { _ in
                    view.provider = value.provider
                    view.preview = value.preview
                    view.drop = value.drop
                    view.copyProviders = value.copy
                    view.pasteProviders = value.paste
                    view.configure()
                }
            }
        }
    }
}

extension View {
    nonisolated public func itemProvider(_ action: (() -> NSItemProvider?)?) -> some View {
        return modifier(TransferModifier(provider: action))
    }

    nonisolated public func onDrag(_ data: @escaping () -> NSItemProvider) -> some View {
        return itemProvider { data() }
    }

    nonisolated public func onDrag<Preview: View>(
        _ data: @escaping () -> NSItemProvider, @ViewBuilder preview: () -> Preview
    ) -> some View {
        let content = preview()
        return modifier(
            TransferModifier(
                provider: { data() },
                preview: {
                    onMain {
                        let controller = UIHostingController(rootView: content)
                        return controller.view
                    }
                }))
    }

    nonisolated public func onDrop(
        of supportedTypes: [String], isTargeted: Binding<Bool>?,
        perform action: @escaping ([NSItemProvider], CGPoint) -> Bool
    ) -> some View {
        return modifier(
            TransferModifier(
                drop: DropHandler(
                    accepts: { $0.hasItemsConforming(to: supportedTypes) },
                    targeted: { _, target in isTargeted?.wrappedValue = target },
                    proposal: { _ in nil },
                    receive: { action($0.itemProviders(for: supportedTypes), $0.location) }
                )))
    }

    nonisolated public func onDrop(
        of supportedTypes: [String], isTargeted: Binding<Bool>?,
        perform action: @escaping ([NSItemProvider]) -> Bool
    ) -> some View {
        return onDrop(of: supportedTypes, isTargeted: isTargeted) { providers, _ in action(providers) }
    }

    nonisolated public func onDrop(of supportedTypes: [String], delegate: any DropDelegate) -> some View {
        return modifier(
            TransferModifier(
                drop: DropHandler(
                    accepts: { info in
                        onMain { info.hasItemsConforming(to: supportedTypes) && delegate.validateDrop(info: info) }
                    },
                    targeted: { info, target in
                        onMain {
                            if target { delegate.dropEntered(info: info) } else { delegate.dropExited(info: info) }
                        }
                    },
                    proposal: { info in onMain { delegate.dropUpdated(info: info) } },
                    receive: { info in onMain { delegate.performDrop(info: info) } }
                )))
    }

    nonisolated public func onDrop(
        of supportedContentTypes: [UTType], isTargeted: Binding<Bool>?,
        perform action: @escaping ([NSItemProvider], CGPoint) -> Bool
    ) -> some View {
        return onDrop(of: supportedContentTypes.map { $0.identifier }, isTargeted: isTargeted, perform: action)
    }

    nonisolated public func onDrop(
        of supportedContentTypes: [UTType], isTargeted: Binding<Bool>?,
        perform action: @escaping ([NSItemProvider]) -> Bool
    ) -> some View {
        return onDrop(of: supportedContentTypes.map { $0.identifier }, isTargeted: isTargeted, perform: action)
    }

    nonisolated public func onDrop(of types: [UTType], delegate: any DropDelegate) -> some View {
        return onDrop(of: types.map { $0.identifier }, delegate: delegate)
    }

    nonisolated public func onCopyCommand(perform payloadAction: (() -> [NSItemProvider])?) -> some View {
        return modifier(TransferModifier(copy: payloadAction))
    }

    nonisolated public func onPasteCommand(
        of types: [String], perform payloadAction: @escaping ([NSItemProvider]) -> Void
    ) -> some View {
        return modifier(
            TransferModifier(paste: { providers in
                let supported = DropInfo(location: .zero, providers: providers).itemProviders(for: types)
                if !supported.isEmpty { payloadAction(supported) }
            }))
    }

    nonisolated public func onPasteCommand<Payload>(
        of types: [String], validator: @escaping ([NSItemProvider]) -> Payload?,
        perform payloadAction: @escaping (Payload) -> Void
    ) -> some View {
        return onPasteCommand(of: types) { providers in
            if let payload = validator(providers) { payloadAction(payload) }
        }
    }

    nonisolated public func onPasteCommand(
        of types: [UTType], perform payloadAction: @escaping ([NSItemProvider]) -> Void
    ) -> some View {
        return onPasteCommand(of: types.map { $0.identifier }, perform: payloadAction)
    }

    nonisolated public func onPasteCommand<Payload>(
        of types: [UTType], validator: @escaping ([NSItemProvider]) -> Payload?,
        perform payloadAction: @escaping (Payload) -> Void
    ) -> some View {
        return onPasteCommand(of: types.map { $0.identifier }, validator: validator, perform: payloadAction)
    }
}

private final class LoadedDrop<Item> {
    var values: [Item?]
    var remaining: Int

    init(count: Int) {
        values = Array(repeating: nil, count: count)
        remaining = count
    }
}

extension View {
    nonisolated public func draggable<Item: Transferable>(_ payload: @autoclosure @escaping () -> Item) -> some View {
        return onDrag {
            let provider = NSItemProvider()
            let item = payload()
            provider.register(item)
            return provider
        }
    }

    nonisolated public func draggable<Preview: View, Item: Transferable>(
        _ payload: @autoclosure @escaping () -> Item, @ViewBuilder preview: () -> Preview
    ) -> some View {
        return onDrag(
            {
                let provider = NSItemProvider()
                let item = payload()
                provider.register(item)
                return provider
            }, preview: preview)
    }

    nonisolated public func dropDestination<Item: Transferable>(
        for payloadType: Item.Type = Item.self, action: @escaping ([Item], CGPoint) -> Bool,
        isTargeted: @escaping (Bool) -> Void = { _ in }
    ) -> some View {
        return modifier(
            TransferModifier(
                drop: DropHandler(
                    accepts: { !$0.providers.isEmpty },
                    targeted: { _, target in isTargeted(target) },
                    proposal: { _ in nil },
                    receive: { info in
                        guard !info.providers.isEmpty else { return false }
                        let loaded = LoadedDrop<Item>(count: info.providers.count)
                        for (index, provider) in info.providers.enumerated() {
                            _ = provider.loadTransferable(type: payloadType) { result in
                                DispatchQueue.main.async {
                                    loaded.values[index] = try? result.get()
                                    loaded.remaining -= 1
                                    if loaded.remaining == 0 {
                                        let items = loaded.values.compactMap { $0 }
                                        if !items.isEmpty { _ = action(items, info.location) }
                                    }
                                }
                            }
                        }
                        return true
                    }
                )))
    }
}
