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
    case cancel, forbidden, copy, move, delete, alias
}

public struct DropProposal: Sendable {
    public let operation: DropOperation
    public let operationOutsideApplication: DropOperation?

    public init(operation: DropOperation) {
        self.operation = operation
        operationOutsideApplication = nil
    }

    public init(withinApplication: DropOperation, outsideApplication: DropOperation) {
        operation = withinApplication
        operationOutsideApplication = outsideApplication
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

struct DropHandler {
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
    var dragSource: (() -> [(AnyHashable, NSItemProvider)])?
    var dragOptions = DragConfiguration()
    var dragUpdate: ((DragSession) -> Void)?
    var dropOptions: ((DropSession) -> DropConfiguration)?
    var dropUpdate: ((DropSession) -> Void)?
    var receiveItems: (([NSItemProvider], DropSession, @escaping () -> Void) -> Void)?
    private var dropResults: [ObjectIdentifier: (operation: DropOperation, limit: Int?)] = [:]
    private var acceptedDrops: Set<ObjectIdentifier> = []
    private var hasDrag = false
    private var hasDrop = false

    func configure() {
        if (provider != nil || dragSource != nil) && !hasDrag {
            dragInteraction.isEnabled = true
            addInteraction(dragInteraction)
            hasDrag = true
        }
        if (drop != nil || receiveItems != nil) && !hasDrop {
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
        if let dragSource {
            let payload = dragSource()
            session.localContext = payload.map { $0.0 }
            if !payload.isEmpty { reportDrag(session, .initial) }
            return payload.map { UIDragItem(itemProvider: $0.1) }
        }
        guard let provider = provider?() else { return [] }
        return [UIDragItem(itemProvider: provider)]
    }

    func dragInteraction(
        _ interaction: UIDragInteraction, previewForLifting item: UIDragItem, session: UIDragSession
    ) -> UITargetedDragPreview? {
        guard let preview = preview?() else { return nil }
        if preview.bounds.size == .zero {
            let measured = preview.sizeThatFits(bounds.size)
            preview.frame = CGRect(origin: .zero, size: measured == .zero ? bounds.size : measured)
            preview.layoutIfNeeded()
        }
        let center = CGPoint(x: bounds.size.width / 2, y: bounds.size.height / 2)
        return UITargetedDragPreview(
            view: preview, parameters: UIDragPreviewParameters(),
            target: UIDragPreviewTarget(container: self, center: center))
    }

    private func reportDrag(_ session: UIDragSession, _ phase: DragSession.Phase) {
        let ids = session.localContext as? [AnyHashable] ?? []
        dragUpdate?(DragSession(id: .init(identity: ObjectIdentifier(session)), phase: phase,
                                draggedItemIndex: 0, location: session.location(in: self), itemIDs: ids))
    }

    func dragInteraction(_ interaction: UIDragInteraction, sessionWillBegin session: UIDragSession) {
        reportDrag(session, .active)
    }

    func dragInteraction(_ interaction: UIDragInteraction, sessionDidMove session: UIDragSession) {
        reportDrag(session, .active)
    }

    func dragInteraction(
        _ interaction: UIDragInteraction, session: UIDragSession, willEndWith operation: UIDropOperation
    ) {
        reportDrag(session, .ending(DropOperation(operation)))
    }

    func dragInteraction(
        _ interaction: UIDragInteraction, session: UIDragSession, didEndWith operation: UIDropOperation
    ) {
        reportDrag(session, .ended(DropOperation(operation)))
        reportDrag(session, .dataTransferCompleted)
    }

    func dragInteraction(_ interaction: UIDragInteraction, sessionAllowsMoveOperation session: UIDragSession) -> Bool {
        return dragOptions.operationsWithinApp.allowMove || dragOptions.operationsOutsideApp.allowMove
    }

    func dragInteraction(
        _ interaction: UIDragInteraction, sessionIsRestrictedToDraggingApplication session: UIDragSession
    ) -> Bool {
        let options = dragOptions.operationsOutsideApp
        return !options.allowCopy && !options.allowMove && !options.allowAlias && !options.allowDelete
    }

    private func dropSession(_ session: UIDropSession, _ phase: DropSession.Phase) -> DropSession {
        let local = session.localDragSession.map { drag in
            DropSession.LocalSession(itemIDs: drag.localContext as? [AnyHashable] ?? [])
        }
        let location = session.location(in: self)
        return DropSession(id: .init(identity: ObjectIdentifier(session)), phase: phase, localSession: local,
                           itemsCount: session.items.count, suggestedOperations: session.allowsMoveOperation
                               ? [.copy, .move] : [.copy], size: bounds.size, location: location,
                           reorderPlace: reorderPlace(under: self, at: location))
    }

    private func info(_ session: UIDropSession) -> DropInfo {
        return DropInfo(location: session.location(in: self), providers: session.items.map { $0.itemProvider })
    }

    func dropInteraction(_ interaction: UIDropInteraction, canHandle session: UIDropSession) -> Bool {
        return receiveItems != nil ? !session.items.isEmpty : (drop?.accepts(info(session)) ?? false)
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidEnter session: UIDropSession) {
        drop?.targeted(info(session), true)
        dropUpdate?(dropSession(session, .entering))
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidExit session: UIDropSession) {
        drop?.targeted(info(session), false)
        dropUpdate?(dropSession(session, .exiting))
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidEnd session: UIDropSession) {
        drop?.targeted(info(session), false)
        let identity = ObjectIdentifier(session)
        let result = dropResults.removeValue(forKey: identity)
        let operation = acceptedDrops.remove(identity) != nil ? (result?.operation ?? .copy) : .cancel
        dropUpdate?(dropSession(session, .ended(operation)))
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidUpdate session: UIDropSession) -> UIDropProposal {
        let phase = dropSession(session, .active)
        dropUpdate?(phase)
        let configured = dropOptions?(phase)
        let proposal = drop?.proposal(info(session))
        let legacyOperation = phase.localSession == nil ? proposal?.operationOutsideApplication : nil
        let operation = configured?.operation ?? legacyOperation ?? proposal?.operation ?? .copy
        dropResults[ObjectIdentifier(session)] = (operation, configured?.acceptedItemCount)
        switch operation {
        case .cancel: return UIDropProposal(operation: .cancel)
        case .forbidden: return UIDropProposal(operation: .forbidden)
        case .copy, .alias: return UIDropProposal(operation: .copy)
        case .delete: return UIDropProposal(operation: .forbidden)
        case .move: return UIDropProposal(operation: session.localDragSession == nil ? .copy : .move)
        }
    }

    func dropInteraction(_ interaction: UIDropInteraction, performDrop session: UIDropSession) {
        if let receiveItems {
            let identity = ObjectIdentifier(session)
            let result = dropResults[identity]
            let operation = result?.operation ?? .copy
            let providers = info(session).providers
            let accepted = Array(providers.prefix(max(0, result?.limit ?? providers.count)))
            guard !accepted.isEmpty else { return }
            acceptedDrops.insert(identity)
            let completed = dropSession(session, .dataTransferCompleted)
            receiveItems(accepted, dropSession(session, .ended(operation))) { [dropUpdate] in
                dropUpdate?(completed)
            }
        } else {
            _ = drop?.receive(info(session))
        }
    }
}

struct TransferModifier: ViewModifier {
    var provider: (() -> NSItemProvider?)?
    var preview: (() -> UIView)?
    var drop: DropHandler?
    var copy: (() -> [NSItemProvider])?
    var paste: (([NSItemProvider]) -> Void)?
    var dragSource: ((EnvironmentValues) -> [(AnyHashable, NSItemProvider)])?
    var receiveItems: (([NSItemProvider], DropSession, @escaping () -> Void) -> Void)?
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
                    let environment = inputs.environment
                    view.dragSource = value.dragSource.map { source in { source(environment) } }
                    view.dragOptions = environment[DragConfigurationSetting.self]
                    view.dragUpdate = environment[DragUpdateSetting.self]
                    view.dropOptions = environment[DropConfigurationSetting.self]
                    view.dropUpdate = environment[DropUpdateSetting.self]
                    view.receiveItems = value.receiveItems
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
