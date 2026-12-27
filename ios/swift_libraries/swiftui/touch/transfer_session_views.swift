// Connects typed drag payloads and drop handlers to the transfer view.
//
// Used by views that share transferable values.
// Uses the environment to pass container choices to draggable children.
//
// Main parts, in order: settings, payloads, and view modifiers.

import CoreTransferable
import Dispatch
import Foundation
import UIKit

struct DragConfigurationSetting: EnvironmentKey { static let defaultValue = DragConfiguration() }
struct DropConfigurationSetting: EnvironmentKey {
    static let defaultValue: ((DropSession) -> DropConfiguration)? = nil
}
struct DragUpdateSetting: EnvironmentKey { static let defaultValue: ((DragSession) -> Void)? = nil }
struct DropUpdateSetting: EnvironmentKey { static let defaultValue: ((DropSession) -> Void)? = nil }

private struct TransferContainer {
    let namespace: Namespace.ID?
    let providers: ([AnyHashable]) -> [(AnyHashable, NSItemProvider)]
}

private struct TransferContainers: EnvironmentKey { static let defaultValue: [TransferContainer] = [] }
private struct TransferSelection {
    let namespace: Namespace.ID?
    let ids: () -> [AnyHashable]
}
private struct TransferSelections: EnvironmentKey { static let defaultValue: [TransferSelection] = [] }

private func transferProvider<Item: Transferable>(_ item: Item) -> NSItemProvider {
    let provider = NSItemProvider()
    provider.register(item)
    return provider
}

private func containerProviders(
    _ item: AnyHashable, _ namespace: Namespace.ID?, _ environment: EnvironmentValues
) -> [(AnyHashable, NSItemProvider)] {
    guard let container = environment[TransferContainers.self].first(where: { $0.namespace == namespace }) else {
        return []
    }
    let selection = environment[TransferSelections.self].first { $0.namespace == namespace }?.ids() ?? []
    let ids = selection.contains(item) ? selection : [item]
    return container.providers(ids)
}

extension View {
    nonisolated public func dragConfiguration(_ configuration: DragConfiguration) -> some View {
        return environment(\.[setting: SettingKind<DragConfigurationSetting>()], configuration)
    }

    nonisolated public func dropConfiguration(_ configuration: @escaping (DropSession) -> DropConfiguration)
        -> some View
    {
        return environment(\.[setting: SettingKind<DropConfigurationSetting>()], configuration)
    }

    nonisolated public func onDragSessionUpdated(_ onUpdate: @escaping (DragSession) -> Void) -> some View {
        return environment(\.[setting: SettingKind<DragUpdateSetting>()], onUpdate)
    }

    nonisolated public func onDropSessionUpdated(_ onUpdate: @escaping (DropSession) -> Void) -> some View {
        return environment(\.[setting: SettingKind<DropUpdateSetting>()], onUpdate)
    }

    nonisolated public func dragContainerSelection<ItemID: Hashable & Sendable>(
        _ selection: @autoclosure @escaping () -> [ItemID], containerNamespace: Namespace.ID? = nil
    ) -> some View {
        return transformEnvironment(\.[setting: SettingKind<TransferSelections>()]) {
            $0.insert(TransferSelection(namespace: containerNamespace, ids: { selection().map(AnyHashable.init) }),
                      at: 0)
        }
    }

    private nonisolated func source<Item: Transferable, ItemID: Hashable>(
        _ identify: KeyPath<Item, ItemID>, _ namespace: Namespace.ID?,
        _ payload: @escaping () -> Item?, preview: (() -> UIView)? = nil
    ) -> some View {
        return modifier(TransferModifier(preview: preview, dragSource: { environment in
            guard let item = payload() else { return [] }
            let id = AnyHashable(item[keyPath: identify])
            let group = containerProviders(id, namespace, environment)
            return group.isEmpty ? [(id, transferProvider(item))] : group
        }))
    }

    nonisolated public func draggable<ItemID: Hashable & Sendable>(
        containerItemID: ItemID, containerNamespace: Namespace.ID? = nil
    ) -> some View {
        return modifier(TransferModifier(dragSource: {
            containerProviders(AnyHashable(containerItemID), containerNamespace, $0)
        }))
    }

    nonisolated public func dropDestination<Item: Transferable>(
        for type: Item.Type = Item.self, isEnabled: Bool = true, action: @escaping ([Item], DropSession) -> Void
    ) -> some View {
        let receive: ([NSItemProvider], DropSession, @escaping () -> Void) -> Void = { providers, session, finished in
            var remaining = providers.count
            var values = [Item?](repeating: nil, count: remaining)
            for (index, provider) in providers.enumerated() {
                _ = provider.loadTransferable(type: type) { result in
                    DispatchQueue.main.async {
                        values[index] = try? result.get()
                        remaining -= 1
                        if remaining == 0 {
                            let items = values.compactMap { $0 }
                            if !items.isEmpty { action(items, session) }
                            finished()
                        }
                    }
                }
            }
        }
        return modifier(TransferModifier(receiveItems: isEnabled ? receive : nil))
    }
}

extension View {
    nonisolated public func dragContainer<Item: Transferable & Identifiable, Data: Collection>(
        for itemType: Item.Type = Item.self, in namespace: Namespace.ID? = nil,
        _ payload: @escaping ([Item.ID]) -> Data
    ) -> some View where Item == Data.Element, Item.ID: Sendable {
        return dragContainer(for: itemType, itemID: \.id, in: namespace, payload)
    }

    nonisolated public func dragContainer<Item: Transferable & Identifiable, Data: Collection>(
        for itemType: Item.Type = Item.self, in namespace: Namespace.ID? = nil,
        _ payload: @escaping (Item.ID) -> Data
    ) -> some View where Item == Data.Element, Item.ID: Sendable {
        return dragContainer(for: itemType, itemID: \.id, in: namespace, payload)
    }

    nonisolated public func dragContainer<ItemID: Hashable & Sendable, Item: Transferable, Data: Collection>(
        for itemType: Item.Type = Item.self, itemID: KeyPath<Item, ItemID>, in namespace: Namespace.ID? = nil,
        _ payload: @escaping ([ItemID]) -> Data
    ) -> some View where Item == Data.Element {
        return transformEnvironment(\.[setting: SettingKind<TransferContainers>()]) { containers in
            containers.insert(TransferContainer(namespace: namespace, providers: { ids in
                let matching = ids.compactMap { $0.base as? ItemID }
                guard !matching.isEmpty else { return [] }
                return payload(matching).map { (AnyHashable($0[keyPath: itemID]), transferProvider($0)) }
            }), at: 0)
        }
    }

    nonisolated public func dragContainer<ItemID: Hashable & Sendable, Item: Transferable, Data: Collection>(
        for itemType: Item.Type = Item.self, itemID: KeyPath<Item, ItemID>, in namespace: Namespace.ID? = nil,
        _ payload: @escaping (ItemID) -> Data
    ) -> some View where Item == Data.Element {
        return dragContainer(for: itemType, itemID: itemID, in: namespace) { (ids: [ItemID]) in
            ids.flatMap { payload($0) }
        }
    }

    nonisolated public func draggable<Item: Transferable & Identifiable>(_ item: @autoclosure @escaping () -> Item)
        -> some View where Item.ID: Sendable
    {
        return source(\.id, nil, { item() })
    }

    nonisolated public func draggable<Item: Transferable & Identifiable>(
        _ item: @autoclosure @escaping () -> Item, containerNamespace: Namespace.ID
    ) -> some View where Item.ID: Sendable {
        return source(\.id, containerNamespace, { item() })
    }

    nonisolated public func draggable<Item: Transferable & Identifiable>(
        _ itemType: Item.Type = Item.self, containerNamespace: Namespace.ID? = nil, _ item: @escaping () -> Item?
    ) -> some View where Item.ID: Sendable {
        return source(\.id, containerNamespace, item)
    }

    nonisolated public func draggable<Item: Transferable & Identifiable>(
        _ itemType: Item.Type = Item.self, item: @autoclosure @escaping () -> Item?,
        containerNamespace: Namespace.ID? = nil
    ) -> some View where Item.ID: Sendable {
        return source(\.id, containerNamespace, item)
    }

    nonisolated public func draggable<Item: Transferable, ItemID: Hashable & Sendable>(
        _ itemType: Item.Type = Item.self, id: KeyPath<Item, ItemID>, containerNamespace: Namespace.ID? = nil,
        _ payload: @escaping () -> Item?
    ) -> some View {
        return source(id, containerNamespace, payload)
    }

    nonisolated public func draggable<Item: Transferable, ItemID: Hashable & Sendable>(
        _ itemType: Item.Type = Item.self, id: KeyPath<Item, ItemID>, item: @autoclosure @escaping () -> Item?,
        containerNamespace: Namespace.ID? = nil
    ) -> some View {
        return source(id, containerNamespace, item)
    }

    nonisolated public func draggable<Item: Transferable & Identifiable, Preview: View>(
        _ item: @autoclosure @escaping () -> Item, @ViewBuilder preview: () -> Preview
    ) -> some View where Item.ID: Sendable {
        let content = preview()
        return source(\.id, nil, { item() }, preview: { onMain { _UIHostingView(rootView: content) } })
    }

    nonisolated public func draggable<Item: Transferable & Identifiable, Preview: View>(
        _ item: @autoclosure @escaping () -> Item, containerNamespace: Namespace.ID, @ViewBuilder preview: () -> Preview
    ) -> some View where Item.ID: Sendable {
        let content = preview()
        return source(\.id, containerNamespace, { item() }, preview: { onMain { _UIHostingView(rootView: content) } })
    }
}
