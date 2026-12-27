// Reads and makes trait collections by trait type.
//
// Used by view code that reads or changes traits.
// Uses the native trait collection for system values, and asks it to carry the other values.
//
// Main parts, in order: the carried values, making collections, comparing, and typed access.

import Foundation
import CoreGraphics

protocol NativeTrait {
    static func read(from collection: UITraitCollection) -> Any
    static func collection(with value: Any) -> UITraitCollection?
}

/// The calls of the Objective-C side that let a trait collection carry Swift values.
@objc protocol SwiftTraitCarrier {
    @objc optional static func _traitCollectionWithCustomValues(_ values: NSDictionary) -> UITraitCollection
    @objc optional func _customValues() -> NSDictionary?
}

extension UITraitCollection {
    public typealias TraitMutations = (_ mutableTraits: inout any UIMutableTraits) -> Void

    private var customValues: [String: TraitBox] {
        let values = (self as AnyObject)._customValues?()
        return (values ?? nil) as? [String: TraitBox] ?? [:]
    }

    private func value<T: UITraitDefinition>(_ trait: T.Type) -> T.Value {
        if let stored = customValues[trait.identifier]?.value as? T.Value { return stored }
        return (trait as? any NativeTrait.Type)?.read(from: self) as? T.Value ?? T.defaultValue
    }

    /// The collections that together hold the values of `overrides`.
    private static func parts(of overrides: UITraitOverrides) -> [UITraitCollection] {
        var parts = overrides.allEntries.compactMap(\.nativeCollection)
        var values: [String: TraitBox] = [:]
        for entry in overrides.allEntries where entry.nativeCollection == nil {
            values[entry.trait.identifier] = TraitBox(trait: entry.trait, value: entry.value)
        }
        let carrier: AnyClass = UITraitCollection.self
        if !values.isEmpty, let made = carrier._traitCollectionWithCustomValues?(values as NSDictionary) {
            parts.append(made)
        }
        return parts
    }

    convenience init(base: UITraitCollection?, overrides: UITraitOverrides) {
        self.init(traitsFrom: (base.map { [$0] } ?? []) + UITraitCollection.parts(of: overrides))
    }

    private convenience init<T: UITraitDefinition>(definition: T.Type, value: T.Value) {
        var overrides = UITraitOverrides()
        overrides[definition] = value
        self.init(base: nil, overrides: overrides)
    }

    private func replacingValue<T: UITraitDefinition>(_ trait: T.Type, _ value: T.Value) -> UITraitCollection {
        var overrides = UITraitOverrides()
        overrides[trait] = value
        return UITraitCollection(base: self, overrides: overrides)
    }

    private static func changes(
        _ mutations: TraitMutations, starting overrides: UITraitOverrides
    ) -> UITraitOverrides {
        var traits: any UIMutableTraits = overrides
        mutations(&traits)
        return traits as? UITraitOverrides ?? overrides
    }

    public convenience init(mutations: TraitMutations) {
        self.init(base: nil, overrides: UITraitCollection.changes(mutations, starting: UITraitOverrides()))
    }

    public func modifyingTraits(_ mutations: TraitMutations) -> UITraitCollection {
        let start = UITraitOverrides(base: self)
        return UITraitCollection(base: self, overrides: UITraitCollection.changes(mutations, starting: start))
    }

    private func traitValue<T: UITraitDefinition>(_ trait: T.Type) -> Any { value(trait) }

    public func changedTraits(from traitCollection: UITraitCollection?) -> [UITrait] {
        var definitions = systemTraitDefinitions
        var known = Set(definitions.map { ObjectIdentifier($0) })
        let carried = Array(customValues.values) + Array((traitCollection?.customValues ?? [:]).values)
        for box in carried.sorted(by: { $0.trait.identifier < $1.trait.identifier }) {
            if known.insert(ObjectIdentifier(box.trait)).inserted { definitions.append(box.trait) }
        }
        guard let traitCollection else { return definitions }
        return definitions.filter { trait in
            let current = traitValue(trait)
            let previous = traitCollection.traitValue(trait)
            if let current = current as? AnyHashable, let previous = previous as? AnyHashable {
                return current != previous
            }
            return !((current as AnyObject).isEqual(previous as AnyObject))
        }
    }

    public static var systemTraitsAffectingColorAppearance: [UITrait] {
        systemTraitDefinitions.filter { $0.affectsColorAppearance }
    }

    public static var systemTraitsAffectingImageLookup: [UITrait] {
        systemTraitsAffectingColorAppearance + [
            UITraitDisplayScale.self, UITraitUserInterfaceIdiom.self, UITraitLayoutDirection.self
        ]
    }

    public static var systemTraitsAffectingVerticalBarEdge: [UITrait] {
        [UITraitUserInterfaceIdiom.self, UITraitHorizontalSizeClass.self, UITraitVerticalSizeClass.self]
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition { self.init(definition: trait, value: value) }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == CGFloat { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition, T.Value == CGFloat { self.init(definition: trait, value: value) }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition, T.Value == CGFloat { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == CGFloat? { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition, T.Value == CGFloat? { self.init(definition: trait, value: value) }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition, T.Value == CGFloat? { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Double { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition, T.Value == Double { self.init(definition: trait, value: value) }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition, T.Value == Double { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Double? { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition, T.Value == Double? { self.init(definition: trait, value: value) }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition, T.Value == Double? { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Int { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition, T.Value == Int { self.init(definition: trait, value: value) }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition, T.Value == Int { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Int? { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition, T.Value == Int? { self.init(definition: trait, value: value) }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition, T.Value == Int? { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Bool { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition, T.Value == Bool { self.init(definition: trait, value: value) }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition, T.Value == Bool { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: _UICustomRawRepresentableTraitDefinition { self.init(definition: trait, value: value) }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: _UICustomRawRepresentableTraitDefinition { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == CGFloat { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == CGFloat {
        self.init(definition: trait, value: value)
    }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == CGFloat { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == Double { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == Double {
        self.init(definition: trait, value: value)
    }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == Double { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == Int { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == Int {
        self.init(definition: trait, value: value)
    }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == Int { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition, T.Value: RawRepresentable { self.init(definition: trait, value: value) }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition, T.Value: RawRepresentable { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == CGFloat { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == CGFloat {
        self.init(definition: trait, value: value)
    }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == CGFloat {
        replacingValue(trait, value)
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == Double { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == Double {
        self.init(definition: trait, value: value)
    }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == Double { replacingValue(trait, value) }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == Int { value(trait) }

    public convenience init<T>(_ trait: T.Type, value: T.Value)
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == Int {
        self.init(definition: trait, value: value)
    }

    public func replacing<T>(_ trait: T.Type, value: T.Value) -> UITraitCollection
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == Int { replacingValue(trait, value) }
}
