// An ordered list of sections and items for a diffable data source.
//
// Used by table views and collection views.
// Uses Swift arrays and dictionaries to keep copies independent.
//
// Main parts, in order: reading sections and items, editing items, editing sections, and bridging.

import Foundation

@preconcurrency public struct NSDiffableDataSourceSnapshot<SectionIdentifierType, ItemIdentifierType>:
    @unchecked Sendable
where SectionIdentifierType: Hashable & Sendable, ItemIdentifierType: Hashable & Sendable {
    public private(set) var sectionIdentifiers: [SectionIdentifierType] = []
    public private(set) var reloadedSectionIdentifiers: [SectionIdentifierType] = []
    public private(set) var reloadedItemIdentifiers: [ItemIdentifierType] = []
    public private(set) var reconfiguredItemIdentifiers: [ItemIdentifierType] = []
    private var sections: [SectionIdentifierType: [ItemIdentifierType]] = [:]
    private var owners: [ItemIdentifierType: SectionIdentifierType] = [:]

    public init() {}

    public var numberOfItems: Int { owners.count }
    public var numberOfSections: Int { sectionIdentifiers.count }
    public var itemIdentifiers: [ItemIdentifierType] { sectionIdentifiers.flatMap { sections[$0]! } }

    public func numberOfItems(inSection identifier: SectionIdentifierType) -> Int {
        sections[identifier]?.count ?? 0
    }

    public func itemIdentifiers(inSection identifier: SectionIdentifierType) -> [ItemIdentifierType] {
        sections[identifier] ?? []
    }

    public func sectionIdentifier(containingItem identifier: ItemIdentifierType) -> SectionIdentifierType? {
        owners[identifier]
    }

    public func indexOfItem(_ identifier: ItemIdentifierType) -> Int? {
        guard owners[identifier] != nil else { return nil }
        return itemIdentifiers.firstIndex(of: identifier)
    }

    public func indexOfSection(_ identifier: SectionIdentifierType) -> Int? {
        sectionIdentifiers.firstIndex(of: identifier)
    }

    public mutating func appendItems(
        _ identifiers: [ItemIdentifierType], toSection sectionIdentifier: SectionIdentifierType? = nil
    ) {
        if identifiers.isEmpty { return }
        guard let section = sectionIdentifier ?? sectionIdentifiers.last else {
            preconditionFailure("Add a section before adding items.")
        }
        addItems(identifiers, to: section, at: requireSection(section).count)
    }

    public mutating func insertItems(
        _ identifiers: [ItemIdentifierType], beforeItem beforeIdentifier: ItemIdentifierType
    ) {
        let location = requireItem(beforeIdentifier)
        addItems(identifiers, to: location.section, at: location.index)
    }

    public mutating func insertItems(
        _ identifiers: [ItemIdentifierType], afterItem afterIdentifier: ItemIdentifierType
    ) {
        let location = requireItem(afterIdentifier)
        addItems(identifiers, to: location.section, at: location.index + 1)
    }

    public mutating func deleteItems(_ identifiers: [ItemIdentifierType]) {
        let deleted = Set(identifiers)
        let affectedSections = Set(deleted.compactMap { owners.removeValue(forKey: $0) })
        for section in affectedSections {
            sections[section]?.removeAll(where: deleted.contains)
        }
        reloadedItemIdentifiers.removeAll(where: deleted.contains)
        reconfiguredItemIdentifiers.removeAll(where: deleted.contains)
    }

    public mutating func deleteAllItems() {
        self = Self()
    }

    public mutating func moveItem(_ identifier: ItemIdentifierType, beforeItem toIdentifier: ItemIdentifierType) {
        moveItem(identifier, relativeTo: toIdentifier, offset: 0)
    }

    public mutating func moveItem(_ identifier: ItemIdentifierType, afterItem toIdentifier: ItemIdentifierType) {
        moveItem(identifier, relativeTo: toIdentifier, offset: 1)
    }

    public mutating func reloadItems(_ identifiers: [ItemIdentifierType]) {
        precondition(identifiers.allSatisfy { owners[$0] != nil }, "Cannot reload an unknown item.")
        appendNew(identifiers, to: &reloadedItemIdentifiers)
    }

    public mutating func reconfigureItems(_ identifiers: [ItemIdentifierType]) {
        precondition(identifiers.allSatisfy { owners[$0] != nil }, "Cannot reconfigure an unknown item.")
        appendNew(identifiers, to: &reconfiguredItemIdentifiers)
    }

    public mutating func appendSections(_ identifiers: [SectionIdentifierType]) {
        addSections(identifiers, at: sectionIdentifiers.count)
    }

    public mutating func insertSections(
        _ identifiers: [SectionIdentifierType], beforeSection toIdentifier: SectionIdentifierType
    ) {
        addSections(identifiers, at: requireSectionIndex(toIdentifier))
    }

    public mutating func insertSections(
        _ identifiers: [SectionIdentifierType], afterSection toIdentifier: SectionIdentifierType
    ) {
        addSections(identifiers, at: requireSectionIndex(toIdentifier) + 1)
    }

    public mutating func deleteSections(_ identifiers: [SectionIdentifierType]) {
        let deleted = Set(identifiers)
        deleteItems(deleted.flatMap { sections[$0] ?? [] })
        sectionIdentifiers.removeAll(where: deleted.contains)
        reloadedSectionIdentifiers.removeAll(where: deleted.contains)
        for identifier in deleted { sections.removeValue(forKey: identifier) }
    }

    public mutating func moveSection(
        _ identifier: SectionIdentifierType, beforeSection toIdentifier: SectionIdentifierType
    ) {
        moveSection(identifier, relativeTo: toIdentifier, offset: 0)
    }

    public mutating func moveSection(
        _ identifier: SectionIdentifierType, afterSection toIdentifier: SectionIdentifierType
    ) {
        moveSection(identifier, relativeTo: toIdentifier, offset: 1)
    }

    public mutating func reloadSections(_ identifiers: [SectionIdentifierType]) {
        precondition(identifiers.allSatisfy { sections[$0] != nil }, "Cannot reload an unknown section.")
        appendNew(identifiers, to: &reloadedSectionIdentifiers)
    }

    private func requireSection(_ section: SectionIdentifierType) -> [ItemIdentifierType] {
        guard let items = sections[section] else { preconditionFailure("Unknown section.") }
        return items
    }

    private func requireSectionIndex(_ section: SectionIdentifierType) -> Int {
        guard let index = indexOfSection(section) else { preconditionFailure("Unknown section.") }
        return index
    }

    private func requireItem(_ item: ItemIdentifierType) -> (section: SectionIdentifierType, index: Int) {
        guard let section = owners[item], let index = sections[section]?.firstIndex(of: item) else {
            preconditionFailure("Unknown item.")
        }
        return (section, index)
    }

    private mutating func addItems(_ items: [ItemIdentifierType], to section: SectionIdentifierType, at index: Int) {
        precondition(Set(items).count == items.count && items.allSatisfy { owners[$0] == nil },
            "Item identifiers must be unique.")
        sections[section]!.insert(contentsOf: items, at: index)
        for item in items { owners[item] = section }
    }

    private mutating func addSections(_ identifiers: [SectionIdentifierType], at index: Int) {
        precondition(Set(identifiers).count == identifiers.count && identifiers.allSatisfy { sections[$0] == nil },
            "Section identifiers must be unique.")
        sectionIdentifiers.insert(contentsOf: identifiers, at: index)
        for section in identifiers { sections[section] = [] }
    }

    private mutating func moveItem(_ item: ItemIdentifierType, relativeTo target: ItemIdentifierType, offset: Int) {
        let source = requireItem(item)
        let destination = requireItem(target)
        if item == target { return }
        sections[source.section]!.remove(at: source.index)
        let shift = source.section == destination.section && source.index < destination.index ? 1 : 0
        sections[destination.section]!.insert(item, at: destination.index + offset - shift)
        owners[item] = destination.section
    }

    private mutating func moveSection(
        _ section: SectionIdentifierType, relativeTo target: SectionIdentifierType, offset: Int
    ) {
        let source = requireSectionIndex(section)
        let destination = requireSectionIndex(target)
        if section == target { return }
        sectionIdentifiers.remove(at: source)
        sectionIdentifiers.insert(section, at: destination + offset - (source < destination ? 1 : 0))
    }
}

private func appendNew<Identifier: Hashable>(_ identifiers: [Identifier], to ordered: inout [Identifier]) {
    var existing = Set(ordered)
    ordered.append(contentsOf: identifiers.filter { existing.insert($0).inserted })
}

extension NSDiffableDataSourceSnapshot: _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = NSDiffableDataSourceSnapshotReference

    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> NSDiffableDataSourceSnapshotReference {
        let reference = NSDiffableDataSourceSnapshotReference()
        reference.appendSections(withIdentifiers: sectionIdentifiers.map(AnyHashable.init))
        for section in sectionIdentifiers {
            reference.appendItems(withIdentifiers: sections[section]!.map(AnyHashable.init),
                intoSectionWithIdentifier: AnyHashable(section))
        }
        reference.reloadSections(withIdentifiers: reloadedSectionIdentifiers.map(AnyHashable.init))
        reference.reloadItems(withIdentifiers: reloadedItemIdentifiers.map(AnyHashable.init))
        reference.reconfigureItems(withIdentifiers: reconfiguredItemIdentifiers.map(AnyHashable.init))
        return reference
    }

    public static func _forceBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) {
        precondition(_conditionallyBridgeFromObjectiveC(input, result: &result), "Snapshot identifiers do not match.")
    }

    public static func _conditionallyBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) -> Bool {
        result = nil
        guard let identifiers = input.sectionIdentifiers as? [SectionIdentifierType] else { return false }
        var value = Self()
        value.appendSections(identifiers)
        for section in identifiers {
            guard let items = input.itemIdentifiersInSection(withIdentifier: AnyHashable(section))
                as? [ItemIdentifierType] else { return false }
            value.appendItems(items, toSection: section)
        }
        guard let sections = input.reloadedSectionIdentifiers as? [SectionIdentifierType],
            let items = input.reloadedItemIdentifiers as? [ItemIdentifierType],
            let reconfigured = input.reconfiguredItemIdentifiers as? [ItemIdentifierType]
        else { return false }
        value.reloadSections(sections)
        value.reloadItems(items)
        value.reconfigureItems(reconfigured)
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
