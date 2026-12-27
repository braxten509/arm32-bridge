// Moves marked rows between positions in a reorder container.
//
// Used by reorderable collections and their enclosing views.
// Uses UIKit drag sessions and the row values from DynamicViewContent.
//
// Main parts, in order: drop targets, row interactions, and reorder containers.

import Foundation
import UIKit

private struct ReorderLocation {
    let element: Any
    let collection: AnyHashable
}

private final class RowDrag {
    let location: ReorderLocation
    let container: ReorderContainerState

    init(_ location: ReorderLocation, _ container: ReorderContainerState) {
        self.location = location
        self.container = container
    }
}

private final class ReorderContainerState {
    var enabled = true
    var move: ([ReorderLocation], ReorderLocation, ReorderLocation?) -> Void = { _, _, _ in }
}

/// Where a drop at a point of this view would put rows: ahead of a row, or past the last one.
///
/// The row is the deepest one under the point; its lower half means ahead of the row that follows it.
@MainActor func reorderPlace(under view: UIView, at point: CGPoint) -> (before: Any?, collection: AnyHashable)? {
    for child in view.subviews.reversed() where !child.isHidden {
        if let found = reorderPlace(under: child, at: child.convert(point, from: view)) { return found }
    }
    guard view.bounds.contains(point) else { return nil }
    for interaction in view.interactions {
        guard let drop = interaction as? UIDropInteraction, let row = drop.delegate as? ReorderInteraction,
            row.container.enabled
        else { continue }
        let after = point.y > view.bounds.middle.y
        return (after ? row.following?.element : row.location.element, row.location.collection)
    }
    return nil
}

private struct ReorderContainerKey: EnvironmentKey {
    static let defaultValue: ReorderContainerState? = nil
}

@MainActor
private final class ReorderInteraction: NSObject, UIDragInteractionDelegate, UIDropInteractionDelegate {
    var location: ReorderLocation
    var following: ReorderLocation?
    var container: ReorderContainerState

    init(_ location: ReorderLocation, _ container: ReorderContainerState, for view: UIView) {
        self.location = location
        self.container = container
        super.init()
        let drag = UIDragInteraction(delegate: self)
        drag.isEnabled = true
        view.addInteraction(drag)
        view.addInteraction(UIDropInteraction(delegate: self))
    }

    func dragInteraction(_ interaction: UIDragInteraction, itemsForBeginning session: any UIDragSession)
        -> [UIDragItem]
    {
        guard container.enabled else { return [] }
        let item = UIDragItem(itemProvider: NSItemProvider(object: "" as NSString))
        item.localObject = RowDrag(location, container)
        return [item]
    }

    func dropInteraction(_ interaction: UIDropInteraction, canHandle session: any UIDropSession) -> Bool {
        return container.enabled && !sources(session).isEmpty
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidUpdate session: any UIDropSession)
        -> UIDropProposal
    {
        return UIDropProposal(operation: container.enabled && !sources(session).isEmpty ? .move : .forbidden)
    }

    func dropInteraction(_ interaction: UIDropInteraction, performDrop session: any UIDropSession) {
        guard container.enabled, let view = interaction.view else { return }
        let moving = sources(session)
        guard !moving.isEmpty else { return }
        let after = session.location(in: view).y > view.bounds.middle.y
        container.move(moving, location, after ? following : location)
    }

    private func sources(_ session: any UIDropSession) -> [ReorderLocation] {
        return session.items.compactMap { item in
            guard let drag = item.localObject as? RowDrag, drag.container === container else { return nil }
            return drag.location
        }
    }
}

private nonisolated struct ReorderableRows<Content: DynamicViewContent>: DynamicViewContent {
    let content: Content
    let collection: AnyHashable
    typealias Body = Never

    var data: Content.Data { return onMain { content.data } }

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        let made = make(value.content, 0, inputs)
        guard let container = inputs.environment[ReorderContainerKey.self],
            NSClassFromString("UIDragInteraction") != nil, NSClassFromString("UIDropInteraction") != nil
        else { return made }
        let elements = Array(value.data)
        return made.gathering { items in
            return items.enumerated().map { index, item in
                guard index < elements.count, !item.isLeaving else { return item }
                let location = ReorderLocation(element: elements[index], collection: value.collection)
                let key = item.identities.last ?? AnyHashable(index)
                return grouped(item, inputs, "reorder view \(key)") { view in
                    onMain {
                        let storageKey = "reorder drag \(key)"
                        let interaction: ReorderInteraction
                        if let kept = inputs.node.kept[storageKey] as? ReorderInteraction {
                            interaction = kept
                            interaction.location = location
                            interaction.container = container
                        } else {
                            interaction = ReorderInteraction(location, container, for: view)
                            inputs.node.kept[storageKey] = interaction
                        }
                        interaction.following = index + 1 < elements.count
                            ? ReorderLocation(element: elements[index + 1], collection: value.collection) : nil
                    }
                }
            }
        }
    }
}

extension DynamicViewContent {
    nonisolated public func reorderable() -> some DynamicViewContent<Self.Data> {
        return ReorderableRows(content: self, collection: AnyHashable(ReorderableSingleCollectionIdentifier()))
    }

    nonisolated public func reorderable(collectionID: some Hashable & Sendable) -> some DynamicViewContent<Self.Data> {
        return ReorderableRows(content: self, collection: AnyHashable(collectionID))
    }
}

private nonisolated struct RowReorderContainer<Item, ItemID: Hashable, CollectionID: Hashable>: ViewModifier {
    let identify: KeyPath<Item, ItemID>
    let isEnabled: Bool
    let move: (ReorderDifference<ItemID, CollectionID>) -> Void
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let node = inputs.node
        let state = node.kept["reordering"] as? ReorderContainerState ?? ReorderContainerState()
        node.kept["reordering"] = state
        let value = modifier.value
        state.enabled = value.isEnabled
        state.move = { sources, target, before in
            guard let collection = target.collection.base as? CollectionID else { return }
            let ids = sources.compactMap { ($0.element as? Item)?[keyPath: value.identify] }
            guard !ids.isEmpty else { return }
            let beforeID = (before?.element as? Item).map { $0[keyPath: value.identify] }
            if let beforeID, ids.contains(beforeID) { return }
            let position: ReorderDifference<ItemID, CollectionID>.Destination.Position
            position = beforeID.map { .before($0) } ?? .end
            let destination = ReorderDifference<ItemID, CollectionID>.Destination(
                position: position, collectionID: collection)
            value.move(ReorderDifference(sources: ids, destination: destination))
        }
        var inside = inputs
        inside.environment[ReorderContainerKey.self] = state
        return body(_Graph(), inside)
    }
}

extension View {
    nonisolated public func reorderContainer<Item: Identifiable>(
        for item: Item.Type, isEnabled: Bool = true,
        move: @escaping (ReorderDifference<Item.ID, ReorderableSingleCollectionIdentifier>) -> Void
    ) -> some View where Item.ID: Sendable {
        return reorderContainer(for: item, itemID: \.id, isEnabled: isEnabled, move: move)
    }

    nonisolated public func reorderContainer<Item: Identifiable, CollectionID: Hashable & Sendable>(
        for item: Item.Type, in collectionID: CollectionID.Type, isEnabled: Bool = true,
        move: @escaping (ReorderDifference<Item.ID, CollectionID>) -> Void
    ) -> some View where Item.ID: Sendable {
        return reorderContainer(for: item, itemID: \.id, in: collectionID, isEnabled: isEnabled, move: move)
    }

    nonisolated public func reorderContainer<Item, ItemID: Hashable & Sendable>(
        for item: Item.Type, itemID: KeyPath<Item, ItemID>, isEnabled: Bool = true,
        move: @escaping (ReorderDifference<ItemID, ReorderableSingleCollectionIdentifier>) -> Void
    ) -> some View {
        return reorderContainer(
            for: item, itemID: itemID, in: ReorderableSingleCollectionIdentifier.self,
            isEnabled: isEnabled, move: move)
    }

    nonisolated public func reorderContainer<Item, ItemID: Hashable & Sendable, CollectionID: Hashable & Sendable>(
        for item: Item.Type, itemID: KeyPath<Item, ItemID>, in collectionID: CollectionID.Type, isEnabled: Bool = true,
        move: @escaping (ReorderDifference<ItemID, CollectionID>) -> Void
    ) -> some View {
        return modifier(RowReorderContainer(identify: itemID, isEnabled: isEnabled, move: move))
    }
}
