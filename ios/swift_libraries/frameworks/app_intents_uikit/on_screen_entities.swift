// Saying which entity each view, row or item of a UIKit screen shows.
//
// Used by UIKit apps that tell Siri what is on the screen.
// Uses the entity identifiers of AppIntents. Nothing on this phone asks, so what the app says is only kept.
//
// Main parts, in order: the lists' data sources, then a view's own entity and elements.

import AppIntents
import ObjectiveC
import UIKit

/// Says which entity each item of a collection view shows.
@MainActor public protocol UICollectionViewAppIntentsDataSource: AnyObject {
    func collectionView(
        _ collectionView: UICollectionView, appEntityIdentifierForItemAt indexPath: IndexPath
    ) -> EntityIdentifier?
}

extension UICollectionViewAppIntentsDataSource {
    public func collectionView(
        _ collectionView: UICollectionView, appEntityIdentifierForItemAt indexPath: IndexPath
    ) -> EntityIdentifier? {
        nil
    }
}

/// Says which entity each row of a table view shows.
@MainActor public protocol UITableViewAppIntentsDataSource: AnyObject {
    func tableView(_ tableView: UITableView, appEntityIdentifierForRowAt indexPath: IndexPath) -> EntityIdentifier?
}

extension UITableViewAppIntentsDataSource {
    public func tableView(
        _ tableView: UITableView, appEntityIdentifierForRowAt indexPath: IndexPath
    ) -> EntityIdentifier? {
        nil
    }
}

private final class WeakSource {
    weak var source: AnyObject?

    init(_ source: AnyObject) { self.source = source }
}

private final class ElementProvider {
    let elements: (UIView, AppEntityUIElementsContext) -> [AppEntityUIElement]

    init(_ elements: @escaping (UIView, AppEntityUIElementsContext) -> [AppEntityUIElement]) {
        self.elements = elements
    }
}

private var collectionSourceKey: UInt8 = 0
private var tableSourceKey: UInt8 = 0
private var viewEntityKey: UInt8 = 0
private var elementProviderKey: UInt8 = 0

extension UICollectionView {
    public var appIntentsDataSource: (any UICollectionViewAppIntentsDataSource)? {
        get {
            let kept = objc_getAssociatedObject(self, &collectionSourceKey) as? WeakSource
            return kept?.source as? any UICollectionViewAppIntentsDataSource
        }
        set {
            objc_setAssociatedObject(
                self, &collectionSourceKey, newValue.map { WeakSource($0) }, .OBJC_ASSOCIATION_RETAIN_NONATOMIC
            )
        }
    }
}

extension UITableView {
    public var appIntentsDataSource: (any UITableViewAppIntentsDataSource)? {
        get {
            let kept = objc_getAssociatedObject(self, &tableSourceKey) as? WeakSource
            return kept?.source as? any UITableViewAppIntentsDataSource
        }
        set {
            objc_setAssociatedObject(
                self, &tableSourceKey, newValue.map { WeakSource($0) }, .OBJC_ASSOCIATION_RETAIN_NONATOMIC
            )
        }
    }
}

extension UIView: AppEntityAnnotatable {
    nonisolated public var appEntityIdentifier: EntityIdentifier? {
        get { objc_getAssociatedObject(self, &viewEntityKey) as? EntityIdentifier }
        set { objc_setAssociatedObject(self, &viewEntityKey, newValue, .OBJC_ASSOCIATION_RETAIN_NONATOMIC) }
    }
}

extension UIView {
    public var appEntityUIElementProvider: ((UIView, AppEntityUIElementsContext) -> [AppEntityUIElement])? {
        get { (objc_getAssociatedObject(self, &elementProviderKey) as? ElementProvider)?.elements }
        set {
            objc_setAssociatedObject(
                self, &elementProviderKey, newValue.map { ElementProvider($0) }, .OBJC_ASSOCIATION_RETAIN_NONATOMIC
            )
        }
    }
}
