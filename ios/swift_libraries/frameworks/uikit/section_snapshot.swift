// A tree of items with branches that can expand or collapse.
//
// Used by collection views with a diffable data source.
// Uses Swift arrays for sibling order and a set for expansion.
//
// Main parts, in order: reading the tree, editing branches, and bridging.

import Foundation

@preconcurrency public struct NSDiffableDataSourceSectionSnapshot<ItemIdentifierType>: @unchecked Sendable
where ItemIdentifierType: Hashable & Sendable {
    public private(set) var rootItems: [ItemIdentifierType] = []
    private var children: [ItemIdentifierType: [ItemIdentifierType]] = [:]
    private var parents: [ItemIdentifierType: ItemIdentifierType] = [:]
    private var expanded: Set<ItemIdentifierType> = []

    public init() {}

    public init(_ snapshot: Self) { self = snapshot }

    public var items: [ItemIdentifierType] { flattened(visibleOnly: false) }
    public var visibleItems: [ItemIdentifierType] { flattened(visibleOnly: true) }
    public var expandedItems: [ItemIdentifierType] { items.filter(expanded.contains) }

    public func contains(_ item: ItemIdentifierType) -> Bool { children[item] != nil }
    public func isExpanded(_ item: ItemIdentifierType) -> Bool { expanded.contains(item) }
    public func parent(of child: ItemIdentifierType) -> ItemIdentifierType? { parents[child] }

    public func isVisible(_ item: ItemIdentifierType) -> Bool {
        guard contains(item) else { return false }
        var ancestor = parents[item]
        while let current = ancestor {
            if !expanded.contains(current) { return false }
            ancestor = parents[current]
        }
        return true
    }

    public func level(of item: ItemIdentifierType) -> Int {
        guard contains(item) else { return NSNotFound }
        var depth = 0
        var ancestor = parents[item]
        while let current = ancestor {
            depth += 1
            ancestor = parents[current]
        }
        return depth
    }

    public func index(of item: ItemIdentifierType) -> Int? { items.firstIndex(of: item) }

    public func snapshot(of parent: ItemIdentifierType, includingParent: Bool = false) -> Self {
        guard let siblings = children[parent] else { return Self() }
        var result = Self()
        result.rootItems = includingParent ? [parent] : siblings
        var pending = result.rootItems
        while let item = pending.popLast() {
            let branch = children[item]!
            result.children[item] = branch
            if expanded.contains(item) { result.expanded.insert(item) }
            for child in branch { result.parents[child] = item }
            pending.append(contentsOf: branch)
        }
        return result
    }

    public func visualDescription() -> String {
        items.map { item in
            let lead = isVisible(item) ? "*" : " "
            let branch = isExpanded(item) ? "+" : "-"
            return String(repeating: "  ", count: level(of: item)) + "\(lead)\(branch) \(item)\n"
        }.joined()
    }

    public mutating func append(_ items: [ItemIdentifierType], to parent: ItemIdentifierType? = nil) {
        let branch = leaves(items)
        var siblings = siblingItems(under: parent)
        siblings.append(contentsOf: items)
        merge(branch, under: parent, siblings: siblings)
    }

    public mutating func insert(_ items: [ItemIdentifierType], before item: ItemIdentifierType) {
        insert(leaves(items), relativeTo: item, offset: 0)
    }

    public mutating func insert(_ items: [ItemIdentifierType], after item: ItemIdentifierType) {
        insert(leaves(items), relativeTo: item, offset: 1)
    }

    public mutating func insert(_ snapshot: Self, before item: ItemIdentifierType) {
        insert(snapshot, relativeTo: item, offset: 0)
    }

    public mutating func insert(_ snapshot: Self, after item: ItemIdentifierType) {
        insert(snapshot, relativeTo: item, offset: 1)
    }

    public mutating func delete(_ items: [ItemIdentifierType]) {
        var affectedParents: Set<ItemIdentifierType> = []
        var removedRoots: Set<ItemIdentifierType> = []
        var pending = items
        while let item = pending.popLast() {
            guard let branch = children.removeValue(forKey: item) else { continue }
            if let parent = parents.removeValue(forKey: item) {
                affectedParents.insert(parent)
            } else {
                removedRoots.insert(item)
            }
            expanded.remove(item)
            pending.append(contentsOf: branch)
        }
        rootItems.removeAll(where: removedRoots.contains)
        for parent in affectedParents {
            if let branch = children[parent] { children[parent] = branch.filter { children[$0] != nil } }
        }
    }

    public mutating func deleteAll() { self = Self() }

    public mutating func expand(_ items: [ItemIdentifierType]) {
        precondition(items.allSatisfy(contains), "Cannot expand an unknown item.")
        expanded.formUnion(items)
    }

    public mutating func collapse(_ items: [ItemIdentifierType]) {
        precondition(items.allSatisfy(contains), "Cannot collapse an unknown item.")
        expanded.subtract(items)
    }

    public mutating func replace(childrenOf parent: ItemIdentifierType, using snapshot: Self) {
        delete(siblingItems(under: parent))
        merge(snapshot, under: parent, siblings: snapshot.rootItems)
    }

    func children(of item: ItemIdentifierType) -> [ItemIdentifierType] { children[item] ?? [] }

    private func siblingItems(under parent: ItemIdentifierType?) -> [ItemIdentifierType] {
        guard let parent else { return rootItems }
        guard let branch = children[parent] else { preconditionFailure("Unknown parent item.") }
        return branch
    }

    private func leaves(_ identifiers: [ItemIdentifierType]) -> Self {
        var result = Self()
        result.rootItems = identifiers
        for item in identifiers {
            precondition(!result.contains(item), "Item identifiers must be unique.")
            result.children[item] = []
        }
        return result
    }

    private func flattened(visibleOnly: Bool) -> [ItemIdentifierType] {
        var result: [ItemIdentifierType] = []
        var pending = Array(rootItems.reversed())
        while let item = pending.popLast() {
            result.append(item)
            if !visibleOnly || expanded.contains(item) {
                pending.append(contentsOf: children[item]!.reversed())
            }
        }
        return result
    }

    private mutating func insert(_ snapshot: Self, relativeTo item: ItemIdentifierType, offset: Int) {
        let parent = parents[item]
        var siblings = siblingItems(under: parent)
        guard let index = siblings.firstIndex(of: item) else { preconditionFailure("Unknown item.") }
        siblings.insert(contentsOf: snapshot.rootItems, at: index + offset)
        merge(snapshot, under: parent, siblings: siblings)
    }

    private mutating func merge(_ snapshot: Self, under parent: ItemIdentifierType?, siblings: [ItemIdentifierType]) {
        precondition(snapshot.children.keys.allSatisfy { !contains($0) }, "Item identifiers must be unique.")
        if let parent {
            children[parent] = siblings
            for root in snapshot.rootItems { parents[root] = parent }
        } else {
            rootItems = siblings
        }
        children.merge(snapshot.children) { current, _ in current }
        parents.merge(snapshot.parents) { current, _ in current }
        expanded.formUnion(snapshot.expanded)
    }
}

extension NSDiffableDataSourceSectionSnapshot: _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = NSDiffableDataSourceSectionSnapshotReference

    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> _ObjectiveCType {
        let reference = NSDiffableDataSourceSectionSnapshotReference()
        reference.appendItems(rootItems.map(AnyHashable.init), intoParentItem: nil)
        for item in items {
            let branch = children[item]!
            if !branch.isEmpty {
                reference.appendItems(branch.map(AnyHashable.init), intoParentItem: AnyHashable(item))
            }
        }
        reference.expandItems(expandedItems.map(AnyHashable.init))
        return reference
    }

    public static func _forceBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) {
        precondition(_conditionallyBridgeFromObjectiveC(input, result: &result), "Snapshot identifiers do not match.")
    }

    public static func _conditionallyBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) -> Bool {
        result = nil
        guard let items = input.items as? [ItemIdentifierType] else { return false }
        var value = Self()
        for item in items {
            let parent: ItemIdentifierType?
            if let reference = input.parent(ofChildItem: AnyHashable(item)) {
                guard let typed = reference as? ItemIdentifierType, value.contains(typed) else { return false }
                parent = typed
            } else {
                parent = nil
            }
            value.append([item], to: parent)
            if input.isExpanded(AnyHashable(item)) { value.expand([item]) }
        }
        result = value
        return true
    }

    @_effects(readonly)
    public static func _unconditionallyBridgeFromObjectiveC(_ snapshot: _ObjectiveCType?) -> Self {
        guard let snapshot else { return Self() }
        var result: Self?
        _forceBridgeFromObjectiveC(snapshot, result: &result)
        return result!
    }
}
