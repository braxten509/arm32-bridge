// A diffable data source for a collection view.
//
// Used by games that update lists by item identifier.
// Uses UIKit batch updates and Swift snapshots.
//
// Main parts, in order: applying snapshots, reading positions, and serving views.

import Foundation

@preconcurrency @MainActor open class UICollectionViewDiffableDataSource<SectionIdentifierType, ItemIdentifierType>:
    NSObject, UICollectionViewDataSource
where SectionIdentifierType: Hashable & Sendable, ItemIdentifierType: Hashable & Sendable {
    public typealias CellProvider = (
        _ collectionView: UICollectionView, _ indexPath: IndexPath, _ itemIdentifier: ItemIdentifierType
    ) -> UICollectionViewCell?
    typealias Snapshot = NSDiffableDataSourceSnapshot<SectionIdentifierType, ItemIdentifierType>

    private weak var collectionView: UICollectionView?
    private let cellProvider: CellProvider
    private let updates = DiffableUpdates<Snapshot>()
    var current = Snapshot()

    public typealias SupplementaryViewProvider = (
        _ collectionView: UICollectionView, _ elementKind: String, _ indexPath: IndexPath
    ) -> UICollectionReusableView?

    @MainActor @preconcurrency public var supplementaryViewProvider: SupplementaryViewProvider?
    @MainActor @preconcurrency public var sectionSnapshotHandlers = SectionSnapshotHandlers<ItemIdentifierType>()
    @MainActor @preconcurrency public var reorderingHandlers = ReorderingHandlers()

    var sectionTrees: [SectionIdentifierType: NSDiffableDataSourceSectionSnapshot<ItemIdentifierType>] = [:]

    @MainActor @preconcurrency public init(collectionView: UICollectionView, cellProvider: @escaping CellProvider) {
        self.collectionView = collectionView
        self.cellProvider = cellProvider
        super.init()
        collectionView.dataSource = self
    }

    @MainActor @preconcurrency open func apply(
        _ snapshot: NSDiffableDataSourceSnapshot<SectionIdentifierType, ItemIdentifierType>,
        animatingDifferences: Bool = true, completion: (() -> Void)? = nil
    ) {
        enqueue(snapshot, animate: animatingDifferences, reload: false, completion: completion)
    }

    @MainActor @preconcurrency open func apply(
        _ snapshot: NSDiffableDataSourceSnapshot<SectionIdentifierType, ItemIdentifierType>,
        animatingDifferences: Bool = true
    ) async {
        await withCheckedContinuation { continuation in
            apply(snapshot, animatingDifferences: animatingDifferences) { continuation.resume() }
        }
    }

    @MainActor @preconcurrency open func applySnapshotUsingReloadData(
        _ snapshot: NSDiffableDataSourceSnapshot<SectionIdentifierType, ItemIdentifierType>,
        completion: (() -> Void)? = nil
    ) {
        enqueue(snapshot, animate: false, reload: true, completion: completion)
    }

    @MainActor @preconcurrency open func applySnapshotUsingReloadData(
        _ snapshot: NSDiffableDataSourceSnapshot<SectionIdentifierType, ItemIdentifierType>
    ) async {
        await withCheckedContinuation { continuation in
            applySnapshotUsingReloadData(snapshot) { continuation.resume() }
        }
    }

    private func enqueue(_ snapshot: Snapshot, animate: Bool, reload: Bool, completion: (() -> Void)?) {
        updates.append(snapshot) { [self] next, finished in
            install(next, animate: animate, reload: reload) {
                completion?()
                finished()
            }
        }
    }

    private func install(_ next: Snapshot, animate: Bool, reload: Bool, completion: @escaping () -> Void) {
        sectionTrees = sectionTrees.filter { section, tree in
            next.indexOfSection(section) != nil && next.itemIdentifiers(inSection: section) == tree.visibleItems
        }
        guard let collectionView else {
            current = next
            completion()
            return
        }
        let difference = DiffableChanges(from: current, to: next)
        if reload {
            current = next
            collectionView.reloadData()
            completion()
            return
        }

        let change = {
            collectionView.performBatchUpdates({
                self.current = next
                collectionView.deleteSections(difference.removedSections)
                collectionView.insertSections(difference.addedSections)
                collectionView.deleteItems(at: difference.removedItems)
                collectionView.insertItems(at: difference.addedItems)
            }, completion: { _ in
                collectionView.reloadSections(difference.reloadedSections)
                collectionView.reloadItems(at: difference.reloadedItems)
                collectionView.reconfigureItems(at: difference.reconfiguredItems)
                completion()
            })
        }
        if animate { change() } else { UIView.performWithoutAnimation(change) }
    }

    @MainActor @preconcurrency open func snapshot()
        -> NSDiffableDataSourceSnapshot<SectionIdentifierType, ItemIdentifierType> { current }

    @MainActor @preconcurrency open func sectionIdentifier(for index: Int) -> SectionIdentifierType? {
        current.sectionIdentifiers[whenPresent: index]
    }

    @MainActor @preconcurrency open func index(for sectionIdentifier: SectionIdentifierType) -> Int? {
        current.indexOfSection(sectionIdentifier)
    }

    @MainActor @preconcurrency open func itemIdentifier(for indexPath: IndexPath) -> ItemIdentifierType? {
        guard indexPath.count == 2, let section = sectionIdentifier(for: indexPath.section) else { return nil }
        return current.itemIdentifiers(inSection: section)[whenPresent: indexPath.item]
    }

    @MainActor @preconcurrency open func indexPath(for itemIdentifier: ItemIdentifierType) -> IndexPath? {
        guard let section = current.sectionIdentifier(containingItem: itemIdentifier),
            let sectionIndex = index(for: section),
            let itemIndex = current.itemIdentifiers(inSection: section).firstIndex(of: itemIdentifier)
        else { return nil }
        return IndexPath(item: itemIndex, section: sectionIndex)
    }

    @MainActor @preconcurrency @objc open func numberOfSections(in collectionView: UICollectionView) -> Int {
        current.numberOfSections
    }

    @MainActor @preconcurrency @objc open func collectionView(
        _ collectionView: UICollectionView, numberOfItemsInSection section: Int
    ) -> Int {
        guard let identifier = sectionIdentifier(for: section) else { return 0 }
        return current.numberOfItems(inSection: identifier)
    }

    @MainActor @preconcurrency @objc open func collectionView(
        _ collectionView: UICollectionView, cellForItemAt indexPath: IndexPath
    ) -> UICollectionViewCell {
        guard let identifier = itemIdentifier(for: indexPath),
            let cell = cellProvider(collectionView, indexPath, identifier)
        else { preconditionFailure("The cell provider must return a cell for each item.") }
        return cell
    }

    @MainActor @preconcurrency @objc open func collectionView(
        _ collectionView: UICollectionView, viewForSupplementaryElementOfKind kind: String, at indexPath: IndexPath
    ) -> UICollectionReusableView {
        guard let view = supplementaryViewProvider?(collectionView, kind, indexPath) else {
            preconditionFailure("The supplementary view provider must return a view for each requested kind.")
        }
        return view
    }

    @MainActor @preconcurrency @objc open func collectionView(
        _ collectionView: UICollectionView, canMoveItemAt indexPath: IndexPath
    ) -> Bool { itemIdentifier(for: indexPath).map { reorderingHandlers.canReorderItem?($0) ?? false } ?? false }

    @MainActor @preconcurrency @objc open func collectionView(
        _ collectionView: UICollectionView, moveItemAt sourceIndexPath: IndexPath, to destinationIndexPath: IndexPath
    ) {
        guard let item = itemIdentifier(for: sourceIndexPath),
            let section = sectionIdentifier(for: destinationIndexPath.section),
            sourceIndexPath != destinationIndexPath
        else { return }
        reorder(item, into: section, at: destinationIndexPath.item)
    }

    @MainActor @preconcurrency @objc open func indexTitles(for collectionView: UICollectionView) -> [String]? { nil }

    @MainActor @preconcurrency @objc open func collectionView(
        _ collectionView: UICollectionView, indexPathForIndexTitle title: String, at index: Int
    ) -> IndexPath { IndexPath(item: 0, section: index) }

    @MainActor @preconcurrency public func description() -> String {
        "<\(type(of: self)); \(current.numberOfSections) sections; \(current.numberOfItems) items>"
    }
}
