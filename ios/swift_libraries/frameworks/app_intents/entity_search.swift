// Entities that the app puts into the phone's search, and the link between a search item and its entity.
//
// Used by apps that index their entities, and by their searchable items.
// Uses Core Spotlight's own classes. This phone has no search over apps, so indexing does what those classes do.
//
// Main parts, in order: indexed entities, the index, the items, and their attributes.

import CoreSpotlight
import Foundation
import ObjectiveC

public protocol IndexedEntity: AppEntity {
    var attributeSet: CSSearchableItemAttributeSet { get }
    var hideInSpotlight: Bool { get }
}

extension IndexedEntity {
    public var defaultAttributeSet: CSSearchableItemAttributeSet {
        let attributes = CSSearchableItemAttributeSet(itemContentType: "public.data")
        let shown = displayRepresentation
        attributes.displayName = String(localized: shown.title)
        attributes.title = attributes.displayName
        attributes.contentDescription = shown.subtitle.map { String(localized: $0) }
        return attributes
    }

    public var attributeSet: CSSearchableItemAttributeSet { defaultAttributeSet }

    public var hideInSpotlight: Bool { false }
}

public protocol IndexedEntityQuery: EntityQuery where Entity: IndexedEntity {
    func reindexEntities(for identifiers: [Entity.ID], indexDescription: CSSearchableIndexDescription) async throws
    func reindexAllEntities(indexDescription: CSSearchableIndexDescription) async throws
}

/// The id a searchable item is saved under: the type and the entity's own id.
private func itemName<Entity: AppEntity>(_ type: Entity.Type, _ identifier: Entity.ID) -> String {
    EntityIdentifier(for: type, identifier: identifier).description
}

extension CSSearchableIndex {
    public func indexAppEntities(_ appEntities: [some IndexedEntity], priority: Int = 0) async throws {
        try await indexSearchableItems(appEntities.map { CSSearchableItem(appEntity: $0, priority: priority) })
    }

    public func deleteAppEntities<Entity: IndexedEntity>(
        identifiedBy identifiers: [Entity.ID], ofType type: Entity.Type
    ) async throws {
        try await deleteSearchableItems(withIdentifiers: identifiers.map { itemName(type, $0) })
    }

    public func deleteAppEntities<Entity: IndexedEntity>(ofType entityType: Entity.Type) async throws {
        try await deleteSearchableItems(withDomainIdentifiers: [Entity.persistentIdentifier])
    }
}

private var relatedEntityKey: UInt8 = 0

extension CSSearchableItem {
    public convenience init(appEntity: some IndexedEntity) {
        self.init(appEntity: appEntity, priority: 0)
    }

    public convenience init<Entity: IndexedEntity>(appEntity: Entity, priority: Int) {
        self.init(
            uniqueIdentifier: itemName(Entity.self, appEntity.id), domainIdentifier: Entity.persistentIdentifier,
            attributeSet: appEntity.attributeSet)
        relatedAppEntityIdentifier = EntityIdentifier(for: appEntity)
    }

    public convenience init(appEntity: some IndexedEntity) async {
        await self.init(appEntity: appEntity, priority: 0)
    }

    public convenience init<Entity: IndexedEntity>(appEntity: Entity, priority: Int) async {
        self.init(
            uniqueIdentifier: itemName(Entity.self, appEntity.id), domainIdentifier: Entity.persistentIdentifier,
            attributeSet: appEntity.attributeSet)
        relatedAppEntityIdentifier = EntityIdentifier(for: appEntity)
    }

    public var relatedAppEntityIdentifier: EntityIdentifier? {
        get { objc_getAssociatedObject(self, &relatedEntityKey) as? EntityIdentifier }
        set { objc_setAssociatedObject(self, &relatedEntityKey, newValue, .OBJC_ASSOCIATION_RETAIN) }
    }

    public func associateAppEntity(_ appEntity: some IndexedEntity, priority: Int = 0) {
        relatedAppEntityIdentifier = EntityIdentifier(for: appEntity)
    }

    public func associateAppEntity(_ appEntity: some IndexedEntity, priority: Int = 0) async {
        relatedAppEntityIdentifier = EntityIdentifier(for: appEntity)
    }
}

extension CSSearchableItemAttributeSet {
    public var relatedAppEntityIdentifier: EntityIdentifier? {
        get { objc_getAssociatedObject(self, &relatedEntityKey) as? EntityIdentifier }
        set { objc_setAssociatedObject(self, &relatedEntityKey, newValue, .OBJC_ASSOCIATION_RETAIN) }
    }

    public func associateAppEntity<Entity: IndexedEntity>(_ appEntity: Entity, priority: Int = 0) {
        relatedAppEntityIdentifier = EntityIdentifier(for: appEntity)
    }
}
