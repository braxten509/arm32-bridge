// Lets a formatting rule read its neighbors and change its own attribute.
//
// Used by rich text formatting definitions.
// Uses Foundation attribute keys to keep reads and writes typed.
//
// Main parts, in order: rule protocol, value lists, and scoped attribute access.

import Foundation

public protocol AttributedTextValueConstraint: Hashable, Sendable, AttributedTextFormattingDefinition {
    associatedtype AttributeKey: AttributedStringKey where AttributeKey.Value: Sendable
    func constrain(_ container: inout Attributes)
}

extension AttributedTextValueConstraint {
    public typealias Attributes = AttributedTextFormatting.AttributeContainerProxy<Scope, AttributeKey>

    public var body: Self { self }

    public static func _makeDefinition(
        _ inputs: AttributedTextFormatting._Inputs<Self>
    ) -> AttributedTextFormatting._Outputs<Self> {
        .init { container in
            var proxy = Attributes(container: container)
            inputs.definition.constrain(&proxy)
            container = proxy.container
        }
    }
}

extension AttributedTextFormatting {
    public struct ValueConstraint<Scope: AttributeScope, AttributeKey: AttributedStringKey>:
        AttributedTextValueConstraint where AttributeKey.Value: Sendable
    {
        private let allowed: Set<AttributeKey.Value?>
        private let replacement: AttributeKey.Value?

        public init(
            for keyPath: KeyPath<Scope, AttributeKey>, values allowedValues: Set<AttributeKey.Value?>,
            default defaultValue: AttributeKey.Value?
        ) {
            self.init(for: AttributeKey.self, values: allowedValues, default: defaultValue)
        }

        public init(
            for attribute: AttributeKey.Type, values allowedValues: Set<AttributeKey.Value?>,
            default defaultValue: AttributeKey.Value?
        ) {
            allowed = allowedValues
            replacement = defaultValue
        }

        public func constrain(_ container: inout Attributes) {
            if !allowed.contains(container[AttributeKey.self]) {
                container[AttributeKey.self] = replacement
            }
        }
    }

    @dynamicMemberLookup
    public struct AttributeContainerProxy<Scope: AttributeScope, Attribute: AttributedStringKey>: Sendable
    where Attribute.Value: Sendable {
        var container: AttributeContainer

        public subscript<K: AttributedStringKey>(key: K.Type) -> K.Value? where K.Value: Sendable {
            mutating get { container[key] }
        }

        public subscript<K: AttributedStringKey>(dynamicMember keyPath: KeyPath<AttributeDynamicLookup, K>) -> K.Value?
        where K.Value: Sendable {
            mutating get { container[K.self] }
        }

        public subscript<K: AttributedStringKey>(dynamicMember keyPath: KeyPath<Scope, K>) -> K.Value?
        where K.Value: Sendable {
            mutating get { container[K.self] }
        }

        public subscript(key: Attribute.Type) -> Attribute.Value? {
            get { container[key] }
            set { container[key] = newValue }
        }

        public subscript(dynamicMember keyPath: KeyPath<Scope, Attribute>) -> Attribute.Value? {
            get { container[Attribute.self] }
            set { container[Attribute.self] = newValue }
        }

        public subscript(dynamicMember keyPath: KeyPath<AttributeDynamicLookup, Attribute>) -> Attribute.Value? {
            get { container[Attribute.self] }
            set { container[Attribute.self] = newValue }
        }

        public subscript<S: AttributeScope>(dynamicMember keyPath: KeyPath<Scope, S>) -> Scoped<S> {
            get { self[S.self] }
            set { self[S.self] = newValue }
        }

        @_disfavoredOverload
        public subscript<S: AttributeScope>(dynamicMember keyPath: KeyPath<AttributeScopes, S.Type>) -> Scoped<S> {
            get { self[S.self] }
            set { self[S.self] = newValue }
        }

        public subscript<S: AttributeScope>(scope: S.Type) -> Scoped<S> {
            get { Scoped(container: container) }
            set { container = newValue.container }
        }

        @dynamicMemberLookup
        public struct Scoped<Subscope: AttributeScope>: Sendable {
            var container: AttributeContainer

            public subscript<K: AttributedStringKey>(dynamicMember keyPath: KeyPath<Subscope, K>) -> K.Value?
            where K.Value: Sendable {
                mutating get { container[K.self] }
            }

            public subscript(dynamicMember keyPath: KeyPath<Subscope, Attribute>) -> Attribute.Value? {
                get { container[Attribute.self] }
                set { container[Attribute.self] = newValue }
            }
        }
    }
}
