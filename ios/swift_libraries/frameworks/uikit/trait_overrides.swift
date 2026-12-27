// Keeps the trait values that a program chose itself.
//
// Used by trait overrides on views and by trait collections made in Swift.
// Uses Objective-C trait collections for the system's own traits.
//
// Main parts, in order: a kept value, the overrides, and their descriptions.

import Foundation

/// A trait value as the Objective-C side carries it inside a trait collection.
final class TraitBox: NSObject {
    let trait: UITrait
    let value: Any

    init(trait: UITrait, value: Any) {
        self.trait = trait
        self.value = value
    }

    override func isEqual(_ object: Any?) -> Bool {
        guard let other = object as? TraitBox, other.trait == trait else { return false }
        if let first = value as? AnyHashable, let second = other.value as? AnyHashable { return first == second }
        return (value as AnyObject).isEqual(other.value as AnyObject)
    }

    override var hash: Int { trait.identifier.hashValue }
}

struct TraitEntry {
    let trait: UITrait
    let value: Any
    /// Set when the system's trait collection can hold the value by itself.
    let nativeCollection: UITraitCollection?
}

public struct UITraitOverrides: UIMutableTraits {
    private var entries: [ObjectIdentifier: TraitEntry] = [:]
    private var base: UITraitCollection?

    init(base: UITraitCollection? = nil) { self.base = base }

    public func contains(_ trait: UITrait) -> Bool { entries[ObjectIdentifier(trait)] != nil }

    public mutating func remove(_ trait: UITrait) { entries.removeValue(forKey: ObjectIdentifier(trait)) }

    var allEntries: [TraitEntry] {
        entries.values.sorted { $0.trait.identifier < $1.trait.identifier }
    }

    private func value<T: UITraitDefinition>(_ trait: T.Type) -> T.Value {
        if let stored = entries[ObjectIdentifier(trait)]?.value as? T.Value { return stored }
        if let base { return base[trait] }
        return T.defaultValue
    }

    private mutating func set<T: UITraitDefinition>(_ value: T.Value, for trait: T.Type) {
        let nativeCollection = (trait as? any NativeTrait.Type)?.collection(with: value)
        entries[ObjectIdentifier(trait)] = TraitEntry(trait: trait, value: value, nativeCollection: nativeCollection)
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == CGFloat {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == CGFloat? {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Double {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Double? {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Int {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Int? {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Bool {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == CGFloat {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == Double {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == Int {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == CGFloat {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == Double {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }

    public subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == Int {
        get { value(trait) }
        set { set(newValue, for: trait) }
    }
}

extension UITraitOverrides: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    private var namedValues: [(label: String?, value: Any)] {
        allEntries.map { ($0.trait.name, $0.value) }
    }

    public var description: String {
        let values = namedValues.map { "\($0.label ?? ""): \($0.value)" }.joined(separator: ", ")
        return "UITraitOverrides(\(values))"
    }

    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: namedValues, displayStyle: .struct) }
}
