// Converts two ordered snapshots to view updates and keeps updates in order.
//
// Used by the collection and table diffable data sources.
// Uses Swift collection differences and UIKit index paths.
//
// Main parts, in order: batch changes, pending updates, and index helpers.

import Foundation

struct DiffableChanges {
    var removedSections = IndexSet()
    var addedSections = IndexSet()
    var reloadedSections = IndexSet()
    var removedItems: [IndexPath] = []
    var addedItems: [IndexPath] = []
    var reloadedItems: [IndexPath] = []
    var reconfiguredItems: [IndexPath] = []

    init<Section, Item>(
        from old: NSDiffableDataSourceSnapshot<Section, Item>, to new: NSDiffableDataSourceSnapshot<Section, Item>
    ) where Section: Hashable & Sendable, Item: Hashable & Sendable {
        let sectionDifference = new.sectionIdentifiers.difference(from: old.sectionIdentifiers)
        for change in sectionDifference {
            switch change {
            case .remove(let offset, _, _): removedSections.insert(offset)
            case .insert(let offset, _, _): addedSections.insert(offset)
            }
        }

        let reloadSections = Set(new.reloadedSectionIdentifiers)
        let reloadItems = Set(new.reloadedItemIdentifiers)
        let reconfigureItems = Set(new.reconfiguredItemIdentifiers)
        let oldIndices = Dictionary(uniqueKeysWithValues: old.sectionIdentifiers.enumerated().map { ($1, $0) })
        for (newIndex, section) in new.sectionIdentifiers.enumerated() {
            guard let oldIndex = oldIndices[section],
                !removedSections.contains(oldIndex), !addedSections.contains(newIndex)
            else { continue }
            let previousItems = old.itemIdentifiers(inSection: section)
            let nextItems = new.itemIdentifiers(inSection: section)
            var inserted = Set<Int>()
            for change in nextItems.difference(from: previousItems) {
                switch change {
                case .remove(let offset, _, _):
                    removedItems.append(IndexPath(item: offset, section: oldIndex))
                case .insert(let offset, _, _):
                    inserted.insert(offset)
                    addedItems.append(IndexPath(item: offset, section: newIndex))
                }
            }

            if reloadSections.contains(section) {
                reloadedSections.insert(newIndex)
            } else {
                for (index, item) in nextItems.enumerated() where !inserted.contains(index) {
                    let path = IndexPath(item: index, section: newIndex)
                    if reloadItems.contains(item) {
                        reloadedItems.append(path)
                    } else if reconfigureItems.contains(item) {
                        reconfiguredItems.append(path)
                    }
                }
            }
        }
    }
}

@MainActor final class DiffableUpdates<Snapshot> {
    private typealias Update = (_ finished: @escaping () -> Void) -> Void
    private var pending: [Update] = []
    private var applying = false

    func append(_ snapshot: Snapshot, apply: @escaping (Snapshot, @escaping () -> Void) -> Void) {
        pending.append { finished in apply(snapshot, finished) }
        runNext()
    }

    private func runNext() {
        guard !applying, !pending.isEmpty else { return }
        applying = true
        let update = pending.removeFirst()
        update { [self] in
            applying = false
            runNext()
        }
    }
}

extension Array {
    subscript(whenPresent index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}

extension NSDiffableDataSourceSnapshot {
    mutating func place(_ item: ItemIdentifierType, in section: SectionIdentifierType, at index: Int) {
        let neighbors = itemIdentifiers(inSection: section).filter { $0 != item }
        if let next = neighbors[whenPresent: index] {
            moveItem(item, beforeItem: next)
        } else if let last = neighbors.last {
            moveItem(item, afterItem: last)
        } else if sectionIdentifier(containingItem: item) != section {
            deleteItems([item])
            appendItems([item], toSection: section)
        }
    }
}
