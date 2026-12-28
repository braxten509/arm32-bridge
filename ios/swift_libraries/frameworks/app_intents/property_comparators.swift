// The comparisons a property query offers, each with the app's own way of writing it for its store.
//
// Used by `static var properties` of an `EntityPropertyQuery`. Made by `differences/programs/make_comparators.py`.
// Uses the entity properties and the resolver builder. Nothing on this phone asks a comparison to run.
//
// Main parts, in order: the base and the builder, then one class per comparison.

import Foundation

public class EntityQueryComparator<Property, PropertyType, InputType, ComparatorMappingType>
where
    Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Sendable, InputType: _IntentValue
{
    /// The app's own function, as it was given.
    let transform: Any

    init(transform: Any) { self.transform = transform }
}

public struct AnyEntityQueryComparator<Entity, Subject, Property, PropertyType, ComparatorMappingType>
where Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Sendable {
    let comparator: AnyObject
}

@resultBuilder
public enum EntityQueryComparatorsBuilder<Entity, Subject, Property, PropertyType, ComparatorMappingType>
where
    Entity: AppEntity, Subject: AppEntity, Property: EntityProperty<PropertyType>, PropertyType: _IntentValue,
    PropertyType: Sendable
{
    public typealias Built = AnyEntityQueryComparator<Entity, Subject, Property, PropertyType, ComparatorMappingType>

    public static func buildExpression(
        _ expression: EntityQueryComparator<Property, PropertyType, PropertyType, ComparatorMappingType>
    ) -> AnyEntityQueryComparator<Entity, Subject, Property, PropertyType, ComparatorMappingType> {
        Built(comparator: expression)
    }

    public static func buildExpression(
        _ expression: EntityQueryComparator<
            Property, PropertyType, PropertyType.UnwrappedType, ComparatorMappingType
        >
    ) -> AnyEntityQueryComparator<Entity, Subject, Property, PropertyType, ComparatorMappingType>
    where PropertyType: ExpressibleByNilLiteral {
        Built(comparator: expression)
    }

    public static func buildExpression<InputType: _IntentValue>(
        _ expression: ContainsComparator<Property, PropertyType, InputType, ComparatorMappingType>
    ) -> AnyEntityQueryComparator<Entity, Subject, Property, PropertyType, ComparatorMappingType> {
        Built(comparator: expression)
    }

    public static func buildExpression<InputType>(
        _ expression: IsBetweenComparator<Property, PropertyType, InputType, ComparatorMappingType>
    ) -> AnyEntityQueryComparator<Entity, Subject, Property, PropertyType, ComparatorMappingType>
    where InputType: Comparable, InputType == PropertyType.UnwrappedType {
        Built(comparator: expression)
    }

    public static func buildBlock(
        _ components: AnyEntityQueryComparator<Entity, Subject, Property, PropertyType, ComparatorMappingType>...
    ) -> [AnyEntityQueryComparator<Entity, Subject, Property, PropertyType, ComparatorMappingType>] {
        components
    }
}

final public class EqualToComparator<Property, PropertyType, ComparatorMappingType>:
    EntityQueryComparator<Property, PropertyType, PropertyType, ComparatorMappingType>
where
    Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Equatable,
    PropertyType: Sendable
{
    public init(
        mappingTransform: @escaping (PropertyType) -> ComparatorMappingType
    ) {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<PropertyType.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (PropertyType) -> ComparatorMappingType
    ) where Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }
}

final public class NotEqualToComparator<Property, PropertyType, ComparatorMappingType>:
    EntityQueryComparator<Property, PropertyType, PropertyType, ComparatorMappingType>
where
    Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Equatable,
    PropertyType: Sendable
{
    public init(
        mappingTransform: @escaping (PropertyType) -> ComparatorMappingType
    ) {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<PropertyType.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (PropertyType) -> ComparatorMappingType
    ) where Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }
}

final public class GreaterThanComparator<Property, PropertyType, ComparatorMappingType>:
    EntityQueryComparator<Property, PropertyType, PropertyType.UnwrappedType, ComparatorMappingType>
where
    Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Sendable,
    PropertyType.UnwrappedType: Comparable
{
    public init(
        mappingTransform: @escaping (PropertyType.UnwrappedType) -> ComparatorMappingType
    ) {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<PropertyType.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (PropertyType.UnwrappedType) -> ComparatorMappingType
    ) where Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }
}

final public class LessThanComparator<Property, PropertyType, ComparatorMappingType>:
    EntityQueryComparator<Property, PropertyType, PropertyType.UnwrappedType, ComparatorMappingType>
where
    Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Sendable,
    PropertyType.UnwrappedType: Comparable
{
    public init(
        mappingTransform: @escaping (PropertyType.UnwrappedType) -> ComparatorMappingType
    ) {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<PropertyType.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (PropertyType.UnwrappedType) -> ComparatorMappingType
    ) where Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }
}

final public class GreaterThanOrEqualToComparator<Property, PropertyType, ComparatorMappingType>:
    EntityQueryComparator<Property, PropertyType, PropertyType.UnwrappedType, ComparatorMappingType>
where
    Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Sendable,
    PropertyType.UnwrappedType: Comparable
{
    public init(
        mappingTransform: @escaping (PropertyType.UnwrappedType) -> ComparatorMappingType
    ) {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<PropertyType.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (PropertyType.UnwrappedType) -> ComparatorMappingType
    ) where Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }
}

final public class LessThanOrEqualToComparator<Property, PropertyType, ComparatorMappingType>:
    EntityQueryComparator<Property, PropertyType, PropertyType.UnwrappedType, ComparatorMappingType>
where
    Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Sendable,
    PropertyType.UnwrappedType: Comparable
{
    public init(
        mappingTransform: @escaping (PropertyType.UnwrappedType) -> ComparatorMappingType
    ) {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<PropertyType.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (PropertyType.UnwrappedType) -> ComparatorMappingType
    ) where Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }
}

final public class IsBetweenComparator<Property, PropertyType, InputType, ComparatorMappingType>:
    EntityQueryComparator<Property, PropertyType, InputType, ComparatorMappingType>
where
    Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Sendable,
    InputType: Comparable, InputType == PropertyType.UnwrappedType
{
    public init(
        mappingTransform: @escaping (InputType, InputType) -> ComparatorMappingType
    ) {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<InputType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (InputType, InputType) -> ComparatorMappingType
    ) where Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }
}

final public class ContainsComparator<Property, PropertyType, InputType, ComparatorMappingType>:
    EntityQueryComparator<Property, PropertyType, InputType, ComparatorMappingType>
where
    Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Sendable,
    InputType: _IntentValue
{
    public init(
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        PropertyType: _SequenceIntentValue, PropertyType: Sequence, InputType: Equatable,
        InputType == PropertyType.Element {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<PropertyType.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        PropertyType: _SequenceIntentValue, PropertyType: Sequence, InputType: Equatable,
        InputType == PropertyType.Element, Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }

    public init(
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        PropertyType: ExpressibleByNilLiteral, InputType: Equatable,
        InputType == PropertyType.UnwrappedType.Element, PropertyType.UnwrappedType: _SequenceIntentValue,
        PropertyType.UnwrappedType: Sequence {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<PropertyType.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        PropertyType: ExpressibleByNilLiteral, InputType: Equatable,
        InputType == PropertyType.UnwrappedType.Element, Spec: ResolverSpecification,
        PropertyType.UnwrappedType: _SequenceIntentValue, PropertyType.UnwrappedType: Sequence {
        super.init(transform: mappingTransform)
    }

    public init(
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where Property: EntityProperty<String>, PropertyType == String, InputType == String {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<String.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        Property: EntityProperty<String>, PropertyType == String, InputType == String, Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }

    public init(
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where PropertyType: ExpressibleByNilLiteral, InputType == String, PropertyType.UnwrappedType == String {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<String> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        PropertyType: ExpressibleByNilLiteral, InputType == String, Spec: ResolverSpecification,
        PropertyType.UnwrappedType == String {
        super.init(transform: mappingTransform)
    }

    public init(
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        Property: EntityProperty<AttributedString>, PropertyType == AttributedString, InputType == AttributedString {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<AttributedString.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        Property: EntityProperty<AttributedString>, PropertyType == AttributedString,
        InputType == AttributedString, Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }

    public init(
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        PropertyType: ExpressibleByNilLiteral, InputType == AttributedString,
        PropertyType.UnwrappedType == AttributedString {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<AttributedString> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        PropertyType: ExpressibleByNilLiteral, InputType == AttributedString, Spec: ResolverSpecification,
        PropertyType.UnwrappedType == AttributedString {
        super.init(transform: mappingTransform)
    }
}

final public class HasPrefixComparator<Property, PropertyType, InputType, ComparatorMappingType>:
    EntityQueryComparator<Property, PropertyType, InputType, ComparatorMappingType>
where
    Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Sendable,
    InputType: _IntentValue
{
    public init(
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where Property: EntityProperty<String>, PropertyType == String, InputType == String {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<String.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        Property: EntityProperty<String>, PropertyType == String, InputType == String, Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }

    public init(
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where PropertyType: ExpressibleByNilLiteral, InputType == String, PropertyType.UnwrappedType == String {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<String> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        PropertyType: ExpressibleByNilLiteral, InputType == String, Spec: ResolverSpecification,
        PropertyType.UnwrappedType == String {
        super.init(transform: mappingTransform)
    }
}

final public class HasSuffixComparator<Property, PropertyType, InputType, ComparatorMappingType>:
    EntityQueryComparator<Property, PropertyType, InputType, ComparatorMappingType>
where
    Property: EntityProperty<PropertyType>, PropertyType: _IntentValue, PropertyType: Sendable,
    InputType: _IntentValue
{
    public init(
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where Property: EntityProperty<String>, PropertyType == String, InputType == String {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<String.UnwrappedType> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        Property: EntityProperty<String>, PropertyType == String, InputType == String, Spec: ResolverSpecification {
        super.init(transform: mappingTransform)
    }

    public init(
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where PropertyType: ExpressibleByNilLiteral, InputType == String, PropertyType.UnwrappedType == String {
        super.init(transform: mappingTransform)
    }

    public init<Spec>(
        @ResolverSpecificationBuilder<String> withResolvers resolvers: @escaping () -> Spec,
        mappingTransform: @escaping (InputType) -> ComparatorMappingType
    ) where
        PropertyType: ExpressibleByNilLiteral, InputType == String, Spec: ResolverSpecification,
        PropertyType.UnwrappedType == String {
        super.init(transform: mappingTransform)
    }
}
