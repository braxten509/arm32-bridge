// Describes a drag, its allowed operations, and a drop at its destination.
//
// Used by transfer view modifiers and programs that watch a drag or drop.
// Uses UIKit session identity, the identifiers of the dragged items, and reorderable rows.
//
// Main parts, in order: configurations, operations, and sessions.

import UIKit

public struct DragConfiguration {
    public struct OperationsWithinApp: Sendable {
        public var allowAlias = false
        var allowCopy: Bool
        var allowMove: Bool
        var allowDelete: Bool

        public init(allowCopy: Bool = true, allowMove: Bool = false, allowDelete: Bool = false) {
            (self.allowCopy, self.allowMove, self.allowDelete) = (allowCopy, allowMove, allowDelete)
        }

        public init(allowMove: Bool = false) { self.init(allowCopy: true, allowMove: allowMove) }
    }

    public struct OperationsOutsideApp: Sendable {
        public var allowAlias = false
        var allowCopy: Bool
        var allowMove: Bool
        var allowDelete: Bool

        public init(allowCopy: Bool = true, allowMove: Bool = false, allowDelete: Bool = false) {
            (self.allowCopy, self.allowMove, self.allowDelete) = (allowCopy, allowMove, allowDelete)
        }

        public init(allowCopy: Bool = true) { self.init(allowCopy: allowCopy, allowMove: false) }
    }

    public var operationsWithinApp: OperationsWithinApp
    public var operationsOutsideApp: OperationsOutsideApp

    public init(operationsWithinApp: OperationsWithinApp = .init(allowMove: false),
                operationsOutsideApp: OperationsOutsideApp = .init(allowCopy: true)) {
        self.operationsWithinApp = operationsWithinApp
        self.operationsOutsideApp = operationsOutsideApp
    }

    public init(allowMove: Bool) { self.init(operationsWithinApp: .init(allowMove: allowMove)) }

    public init(allowMove: Bool, allowDelete: Bool) {
        self.init(operationsWithinApp: .init(allowMove: allowMove, allowDelete: allowDelete))
    }

    public var debugDescription: String {
        let within = operationsWithinApp
        let outside = operationsOutsideApp
        return "DragConfiguration(withinApp: copy \(within.allowCopy), move \(within.allowMove), "
            + "delete \(within.allowDelete), alias \(within.allowAlias); outsideApp: copy \(outside.allowCopy), "
            + "move \(outside.allowMove), delete \(outside.allowDelete), alias \(outside.allowAlias))"
    }
}

extension DragConfiguration: CustomDebugStringConvertible {}

public struct DropConfiguration {
    public let operation: DropOperation
    public var acceptedItemCount: Int?
    let destination: Any?

    public init(operation: DropOperation) {
        self.operation = operation
        destination = nil
    }

    public init<ItemID: Hashable & Sendable, CollectionID: Hashable & Sendable>(
        operation: DropOperation, destination: ReorderDifference<ItemID, CollectionID>.Destination
    ) {
        self.operation = operation
        self.destination = destination
    }
}

extension DropOperation {
    public struct Set: OptionSet, CustomStringConvertible, Sendable {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }

        public static let cancel = Self(rawValue: 1 << 0)
        public static let forbidden = Self(rawValue: 1 << 1)
        public static let copy = Self(rawValue: 1 << 2)
        public static let move = Self(rawValue: 1 << 3)
        public static let delete = Self(rawValue: 1 << 4)
        public static let alias = Self(rawValue: 1 << 5)

        public var description: String {
            let choices: [(Self, String)] = [
                (.cancel, "cancel"), (.forbidden, "forbidden"), (.copy, "copy"),
                (.move, "move"), (.delete, "delete"), (.alias, "alias")
            ]
            return "[" + choices.filter { contains($0.0) }.map { $0.1 }.joined(separator: ", ") + "]"
        }
    }

    init(_ operation: UIDropOperation) {
        switch operation {
        case .copy: self = .copy
        case .move: self = .move
        case .forbidden: self = .forbidden
        default: self = .cancel
        }
    }
}

extension DropProposal: CustomDebugStringConvertible {
    public var debugDescription: String {
        let outside = operationOutsideApplication ?? operation
        return "DropProposal(withinApplication: \(operation), outsideApplication: \(outside))"
    }
}

public struct DragSession: Identifiable {
    public struct ID: Hashable, Sendable, CustomDebugStringConvertible {
        let identity: ObjectIdentifier
        public func matches(_ dragSession: any UIDragSession) -> Bool {
            return identity == ObjectIdentifier(dragSession)
        }

        public static func == (a: ID, b: ID) -> Bool { return a.identity == b.identity }
        public func hash(into hasher: inout Hasher) { hasher.combine(identity) }
        public var hashValue: Int { return hashed(self) }
        public var debugDescription: String { return "DragSession.ID(\(identity.hashValue))" }
    }

    public enum Phase: Hashable, Sendable, CustomStringConvertible {
        case initial, active, ending(DropOperation), ended(DropOperation), dataTransferCompleted

        private var parts: (Int, DropOperation?) {
            switch self {
            case .initial: return (0, nil)
            case .active: return (1, nil)
            case let .ending(operation): return (2, operation)
            case let .ended(operation): return (3, operation)
            case .dataTransferCompleted: return (4, nil)
            }
        }

        public static func == (a: Phase, b: Phase) -> Bool { return a.parts == b.parts }

        public func hash(into hasher: inout Hasher) {
            hasher.combine(parts.0)
            hasher.combine(parts.1)
        }

        public var hashValue: Int { return hashed(self) }

        public var description: String {
            switch self {
            case .initial: return "initial"
            case .active: return "active"
            case let .ending(operation): return "ending(\(operation))"
            case let .ended(operation): return "ended(\(operation))"
            case .dataTransferCompleted: return "dataTransferCompleted"
            }
        }
    }

    public let id: ID
    public let phase: Phase
    public let draggedItemIndex: Int
    public var location: CGPoint
    let itemIDs: [AnyHashable]

    public func draggedItemIDs<ItemID: Hashable>(for type: ItemID.Type) -> [ItemID] {
        return itemIDs.compactMap { $0.base as? ItemID }
    }
}

public struct DropSession: Identifiable, CustomDebugStringConvertible {
    public struct ID: Hashable, Sendable, CustomStringConvertible {
        let identity: ObjectIdentifier
        public func matches(_ dropSession: any UIDropSession) -> Bool {
            return identity == ObjectIdentifier(dropSession)
        }

        public static func == (a: ID, b: ID) -> Bool { return a.identity == b.identity }
        public func hash(into hasher: inout Hasher) { hasher.combine(identity) }
        public var hashValue: Int { return hashed(self) }
        public var description: String { return "DropSession.ID(\(identity.hashValue))" }
    }

    public enum Phase: Hashable, Sendable, CustomStringConvertible {
        case entering, active, exiting, ended(DropOperation), dataTransferCompleted

        private var parts: (Int, DropOperation?) {
            switch self {
            case .entering: return (0, nil)
            case .active: return (1, nil)
            case .exiting: return (2, nil)
            case let .ended(operation): return (3, operation)
            case .dataTransferCompleted: return (4, nil)
            }
        }

        public static func == (lhs: Phase, rhs: Phase) -> Bool { return lhs.parts == rhs.parts }

        public func hash(into hasher: inout Hasher) {
            hasher.combine(parts.0)
            hasher.combine(parts.1)
        }

        public var hashValue: Int { return hashed(self) }

        public var description: String {
            switch self {
            case .entering: return "entering"
            case .active: return "active"
            case .exiting: return "exiting"
            case let .ended(operation): return "ended(\(operation))"
            case .dataTransferCompleted: return "dataTransferCompleted"
            }
        }
    }

    public struct LocalSession {
        let itemIDs: [AnyHashable]
        public func draggedItemIDs<ItemID: Hashable>(for type: ItemID.Type) -> [ItemID] {
            return itemIDs.compactMap { $0.base as? ItemID }
        }
    }

    public let id: ID
    public let phase: Phase
    public var localSession: LocalSession?
    public var itemsCount: Int
    public var suggestedOperations: DropOperation.Set
    public var size: CGSize
    public var location: CGPoint
    var reorderPlace: (before: Any?, collection: AnyHashable)? = nil

    public func reorderDestination<Item: Identifiable, CollectionID>(
        for item: Item.Type, in collectionID: CollectionID.Type = ReorderableSingleCollectionIdentifier.self
    ) -> ReorderDifference<Item.ID, CollectionID>.Destination? {
        return reorderDestination(for: item, itemID: \.id, in: collectionID)
    }

    public func reorderDestination<Item, ItemID, CollectionID>(
        for item: Item.Type, itemID: KeyPath<Item, ItemID>,
        in collectionID: CollectionID.Type = ReorderableSingleCollectionIdentifier.self
    ) -> ReorderDifference<ItemID, CollectionID>.Destination? {
        guard let place = reorderPlace, let collection = place.collection.base as? CollectionID else { return nil }
        guard let before = place.before else { return .init(position: .end, collectionID: collection) }
        guard let element = before as? Item else { return nil }
        return .init(position: .before(element[keyPath: itemID]), collectionID: collection)
    }

    public var debugDescription: String {
        return "DropSession(id: \(id), phase: \(phase), itemsCount: \(itemsCount), location: \(location))"
    }
}

/// The number a value's own feeding of a hasher gives.
///
/// Types here write `hashValue` out so that programs find it by name.
func hashed<Value: Hashable>(_ value: Value) -> Int {
    var hasher = Hasher()
    value.hash(into: &hasher)
    return hasher.finalize()
}
