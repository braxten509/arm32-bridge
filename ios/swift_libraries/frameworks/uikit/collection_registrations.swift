// Registers a reusable collection view item and sets it up after each dequeue.
//
// Used by collection view data sources.
// Uses UIKit's class and nib registration and reusable view queues.
//
// Main parts, in order: registration values and dequeue methods.

import Foundation
import ObjectiveC

@MainActor private var collectionRegistrationKey: UInt8 = 0

extension UICollectionView {
    public struct CellRegistration<Cell: UICollectionViewCell, Item> {
        public typealias Handler = (_ cell: Cell, _ indexPath: IndexPath, _ itemIdentifier: Item) -> Void

        fileprivate let identifier = UUID().uuidString
        fileprivate let nib: UINib?
        fileprivate let handler: Handler

        public init(handler: @escaping Handler) {
            nib = nil
            self.handler = handler
        }

        public init(cellNib: UINib, handler: @escaping Handler) {
            nib = cellNib
            self.handler = handler
        }
    }

    public struct SupplementaryRegistration<Supplementary: UICollectionReusableView> {
        public typealias Handler = (_ supplementaryView: Supplementary, _ elementKind: String, _ indexPath: IndexPath)
            -> Void

        fileprivate let identifier = UUID().uuidString
        fileprivate let elementKind: String
        fileprivate let nib: UINib?
        fileprivate let handler: Handler

        public init(elementKind: String, handler: @escaping Handler) {
            self.elementKind = elementKind
            nib = nil
            self.handler = handler
        }

        public init(supplementaryNib: UINib, elementKind: String, handler: @escaping Handler) {
            self.elementKind = elementKind
            nib = supplementaryNib
            self.handler = handler
        }
    }

    @MainActor @preconcurrency public func dequeueConfiguredReusableCell<Cell, Item>(
        using registration: CellRegistration<Cell, Item>, for indexPath: IndexPath, item: Item?
    ) -> Cell where Cell: UICollectionViewCell {
        let identifier = registration.identifier
        if rememberRegistration(identifier) {
            if let nib = registration.nib {
                register(nib, forCellWithReuseIdentifier: identifier)
            } else {
                register(Cell.self, forCellWithReuseIdentifier: identifier)
            }
        }
        let cell = dequeueReusableCell(withReuseIdentifier: identifier, for: indexPath) as! Cell
        if let item { registration.handler(cell, indexPath, item) }
        return cell
    }

    @MainActor @preconcurrency public func dequeueConfiguredReusableSupplementary<Supplementary>(
        using registration: SupplementaryRegistration<Supplementary>, for indexPath: IndexPath
    ) -> Supplementary where Supplementary: UICollectionReusableView {
        let identifier = registration.identifier
        let kind = registration.elementKind
        if rememberRegistration(identifier) {
            if let nib = registration.nib {
                register(nib, forSupplementaryViewOfKind: kind, withReuseIdentifier: identifier)
            } else {
                register(Supplementary.self, forSupplementaryViewOfKind: kind, withReuseIdentifier: identifier)
            }
        }
        let view = dequeueReusableSupplementaryView(ofKind: kind, withReuseIdentifier: identifier, for: indexPath)
            as! Supplementary
        registration.handler(view, kind, indexPath)
        return view
    }

    private func rememberRegistration(_ identifier: String) -> Bool {
        var registrations = objc_getAssociatedObject(self, &collectionRegistrationKey) as? Set<String> ?? []
        guard registrations.insert(identifier).inserted else { return false }
        objc_setAssociatedObject(self, &collectionRegistrationKey, registrations, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        return true
    }
}
