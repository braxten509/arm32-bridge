// Collection view section trees and the changes reported when an item moves.
//
// Used by collection view data sources with expandable groups and interactive reordering.
// Uses section snapshots and the collection view's flat list of visible items.
//
// Main parts, in order: transaction values, event handlers, and section updates.

import Foundation

@preconcurrency public struct NSDiffableDataSourceSectionTransaction<SectionIdentifierType, ItemIdentifierType>:
    @unchecked Sendable
where SectionIdentifierType: Hashable & Sendable, ItemIdentifierType: Hashable & Sendable {
    public let sectionIdentifier: SectionIdentifierType
    public let initialSnapshot: NSDiffableDataSourceSectionSnapshot<ItemIdentifierType>
    public let finalSnapshot: NSDiffableDataSourceSectionSnapshot<ItemIdentifierType>

    public var difference: CollectionDifference<ItemIdentifierType> {
        finalSnapshot.items.difference(from: initialSnapshot.items).inferringMoves()
    }
}

@preconcurrency public struct NSDiffableDataSourceTransaction<SectionIdentifierType, ItemIdentifierType>:
    @unchecked Sendable
where SectionIdentifierType: Hashable & Sendable, ItemIdentifierType: Hashable & Sendable {
    public let initialSnapshot: NSDiffableDataSourceSnapshot<SectionIdentifierType, ItemIdentifierType>
    public let finalSnapshot: NSDiffableDataSourceSnapshot<SectionIdentifierType, ItemIdentifierType>
    public let sectionTransactions: [NSDiffableDataSourceSectionTransaction<SectionIdentifierType, ItemIdentifierType>]

    public var difference: CollectionDifference<ItemIdentifierType> {
        finalSnapshot.itemIdentifiers.difference(from: initialSnapshot.itemIdentifiers).inferringMoves()
    }
}

extension UICollectionViewDiffableDataSource {
    @preconcurrency public struct SectionSnapshotHandlers<ItemIdentifierType>
    where ItemIdentifierType: Hashable & Sendable {
        public var shouldExpandItem: ((ItemIdentifierType) -> Bool)?
        public var willExpandItem: ((ItemIdentifierType) -> Void)?
        public var shouldCollapseItem: ((ItemIdentifierType) -> Bool)?
        public var willCollapseItem: ((ItemIdentifierType) -> Void)?
        public var snapshotForExpandingParent: (
            (ItemIdentifierType, NSDiffableDataSourceSectionSnapshot<ItemIdentifierType>)
                -> NSDiffableDataSourceSectionSnapshot<ItemIdentifierType>
        )?

        public init() {}
    }

    public struct ReorderingHandlers {
        public var canReorderItem: ((ItemIdentifierType) -> Bool)?
        public var willReorder: ((NSDiffableDataSourceTransaction<SectionIdentifierType, ItemIdentifierType>) -> Void)?
        public var didReorder: ((NSDiffableDataSourceTransaction<SectionIdentifierType, ItemIdentifierType>) -> Void)?

        public init() {}
    }

    @MainActor @preconcurrency public func apply(
        _ snapshot: NSDiffableDataSourceSectionSnapshot<ItemIdentifierType>, to section: SectionIdentifierType,
        animatingDifferences: Bool = true, completion: (() -> Void)? = nil
    ) {
        let hiddenItems = Set(snapshot.items)
        var next = current
        if next.indexOfSection(section) == nil { next.appendSections([section]) }
        for otherSection in next.sectionIdentifiers where otherSection != section {
            let otherItems = sectionTrees[otherSection]?.items ?? next.itemIdentifiers(inSection: otherSection)
            precondition(!otherItems.contains(where: hiddenItems.contains), "Item identifiers must be unique.")
        }
        next.deleteItems(next.itemIdentifiers(inSection: section))
        next.appendItems(snapshot.visibleItems, toSection: section)
        sectionTrees[section] = snapshot
        apply(next, animatingDifferences: animatingDifferences, completion: completion)
    }

    @MainActor @preconcurrency public func apply(
        _ snapshot: NSDiffableDataSourceSectionSnapshot<ItemIdentifierType>, to section: SectionIdentifierType,
        animatingDifferences: Bool = true
    ) async {
        await withCheckedContinuation { continuation in
            apply(snapshot, to: section, animatingDifferences: animatingDifferences) { continuation.resume() }
        }
    }

    @MainActor @preconcurrency public func snapshot(
        for section: SectionIdentifierType
    ) -> NSDiffableDataSourceSectionSnapshot<ItemIdentifierType> {
        sectionTrees[section] ?? makeSection(from: current, section: section)
    }

    func setExpanded(_ isExpanded: Bool, for item: ItemIdentifierType) {
        guard let section = current.sectionIdentifier(containingItem: item) else { return }
        var tree = snapshot(for: section)
        guard tree.isExpanded(item) != isExpanded else { return }
        if isExpanded {
            guard sectionSnapshotHandlers.shouldExpandItem?(item) ?? true else { return }
            sectionSnapshotHandlers.willExpandItem?(item)
            if let buildTree = sectionSnapshotHandlers.snapshotForExpandingParent {
                tree.replace(childrenOf: item, using: buildTree(item, tree.snapshot(of: item)))
            }
            tree.expand([item])
        } else {
            guard sectionSnapshotHandlers.shouldCollapseItem?(item) ?? true else { return }
            sectionSnapshotHandlers.willCollapseItem?(item)
            tree.collapse([item])
        }
        apply(tree, to: section)
    }

    func reorder(_ item: ItemIdentifierType, into section: SectionIdentifierType, at index: Int) {
        guard let source = current.sectionIdentifier(containingItem: item) else { return }
        let initial = current
        var final = initial
        final.place(item, in: section, at: index)
        var sections: [NSDiffableDataSourceSectionTransaction<SectionIdentifierType, ItemIdentifierType>] = []
        for identifier in initial.sectionIdentifiers where identifier == source || identifier == section {
            let starting = snapshot(for: identifier)
            let ending = makeSection(from: final, section: identifier)
            sections.append(.init(sectionIdentifier: identifier, initialSnapshot: starting, finalSnapshot: ending))
        }
        let transaction = NSDiffableDataSourceTransaction(
            initialSnapshot: initial, finalSnapshot: final, sectionTransactions: sections)
        reorderingHandlers.willReorder?(transaction)
        for transaction in sections { sectionTrees[transaction.sectionIdentifier] = transaction.finalSnapshot }
        current = final
        reorderingHandlers.didReorder?(transaction)
    }

    private func makeSection(from snapshot: Snapshot, section: SectionIdentifierType)
        -> NSDiffableDataSourceSectionSnapshot<ItemIdentifierType> {
        var tree = NSDiffableDataSourceSectionSnapshot<ItemIdentifierType>()
        tree.append(snapshot.itemIdentifiers(inSection: section))
        return tree
    }
}

@available(*, unavailable)
extension UICollectionViewDiffableDataSource.ReorderingHandlers: Sendable {}

extension UICollectionViewDiffableDataSource: OutlineToggling {
    func toggleOutline(at indexPath: IndexPath) {
        guard let item = itemIdentifier(for: indexPath),
            let section = current.sectionIdentifier(containingItem: item)
        else { return }
        setExpanded(!snapshot(for: section).isExpanded(item), for: item)
    }
}
