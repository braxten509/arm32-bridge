// The declarations that `@Property` uses for an entity's fields (second part).
//
// Used by apps' intents and entities. Made by `differences/programs/make_parameter_initialisers.py`.
// Uses `entity_property.swift`; every one of them only records what was declared.
//
// Main parts, in order: one extension per kind of value.

import CoreLocation
import CoreSpotlight
import Foundation
import UniformTypeIdentifiers

extension EntityProperty where Value.ValueType : AppEnum {
    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        customIndexingKey: CSCustomAttributeKey,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity {
        self.init(named: title)
    }
}

extension EntityProperty {
    public convenience init(
        title: LocalizedStringResource? = nil, description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>
    ) {
        self.init(named: title)
    }

    public convenience init(
        title: LocalizedStringResource? = nil, description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        customIndexingKey: CSCustomAttributeKey
    ) {
        self.init(named: title)
    }

    public convenience init(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil
    ) {
        self.init(named: title)
    }

    public convenience init(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>
    ) {
        self.init(named: title)
    }

    public convenience init(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        customIndexingKey: CSCustomAttributeKey
    ) {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>, getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        customIndexingKey: CSCustomAttributeKey, getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        customIndexingKey: CSCustomAttributeKey, getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource? = nil,
        description: LocalizedStringResource? = nil,
        authenticationPolicy: IntentAuthenticationPolicy? = nil, visibility: IntentVisibility? = nil,
        customIndexingKey: CSCustomAttributeKey,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, customIndexingKey: CSCustomAttributeKey,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        customIndexingKey: CSCustomAttributeKey,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        title: LocalizedStringResource
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>() where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        title: LocalizedStringResource, indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        customIndexingKey: CSCustomAttributeKey
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        title: LocalizedStringResource, customIndexingKey: CSCustomAttributeKey
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, customIndexingKey: CSCustomAttributeKey
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, customIndexingKey: CSCustomAttributeKey,
        getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, customIndexingKey: CSCustomAttributeKey,
        getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        customIndexingKey: CSCustomAttributeKey
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource, getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>, getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        customIndexingKey: CSCustomAttributeKey, getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        customIndexingKey: CSCustomAttributeKey, getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity, Value.ValueType == EntityCollection<Entity> {
        self.init(named: title)
    }
}

extension EntityProperty where Value.ValueType : _IntentValueRepresentable {
    public convenience init<Entity>(
        identifier: _const String, indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, customIndexingKey: CSCustomAttributeKey,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        customIndexingKey: CSCustomAttributeKey,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init(title: LocalizedStringResource) {
        self.init(named: title)
    }

    public convenience init() {
        self.init(named: nil)
    }

    public convenience init(indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>) {
        self.init(named: nil)
    }

    public convenience init(
        title: LocalizedStringResource, indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>
    ) {
        self.init(named: title)
    }

    public convenience init(customIndexingKey: CSCustomAttributeKey) {
        self.init(named: nil)
    }

    public convenience init(title: LocalizedStringResource, customIndexingKey: CSCustomAttributeKey) {
        self.init(named: title)
    }

    public convenience init(identifier: _const String) {
        self.init(named: nil)
    }

    public convenience init(identifier: _const String, title: LocalizedStringResource) {
        self.init(named: title)
    }

    public convenience init(identifier: _const String, indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>) {
        self.init(named: nil)
    }

    public convenience init(identifier: _const String, customIndexingKey: CSCustomAttributeKey) {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, customIndexingKey: CSCustomAttributeKey,
        getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: nil)
    }

    public convenience init<Entity>(
        identifier: _const String, customIndexingKey: CSCustomAttributeKey,
        getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: nil)
    }

    public convenience init(
        identifier: _const String, title: LocalizedStringResource,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>
    ) {
        self.init(named: title)
    }

    public convenience init(
        identifier: _const String, title: LocalizedStringResource,
        customIndexingKey: CSCustomAttributeKey
    ) {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource, getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        asyncGetter: @escaping @Sendable (Entity) async throws -> Value
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>, getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>,
        getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        customIndexingKey: CSCustomAttributeKey, getter: KeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }

    public convenience init<Entity>(
        identifier: _const String, title: LocalizedStringResource,
        customIndexingKey: CSCustomAttributeKey, getSetter: WritableKeyPath<Entity, Value>
    ) where Entity : AppEntity {
        self.init(named: title)
    }
}

extension EntityProperty where Value.ValueType : _SystemIntentValue {
    public convenience init(title: LocalizedStringResource) {
        self.init(named: title)
    }

    public convenience init() {
        self.init(named: nil)
    }

    public convenience init(indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>) {
        self.init(named: nil)
    }

    public convenience init(
        title: LocalizedStringResource, indexingKey: PartialKeyPath<CSSearchableItemAttributeSet>
    ) {
        self.init(named: title)
    }

    public convenience init(customIndexingKey: CSCustomAttributeKey) {
        self.init(named: nil)
    }
}
