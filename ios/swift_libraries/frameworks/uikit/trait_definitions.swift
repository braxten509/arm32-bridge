// Says what a trait is and how traits are read and written by their type.
//
// Used by view code with traits of its own and by the system's traits.
// Uses nothing but the Swift library.
//
// Main parts, in order: a trait, traits saved as plain values, and traits that can be changed.

import Foundation
import CoreGraphics

public protocol UITraitDefinition {
    associatedtype Value
    static var defaultValue: Value { get }
    static var identifier: String { get }
    static var name: String { get }
    static var affectsColorAppearance: Bool { get }
    static var _defaultValueRepresentsUnspecified: Bool { get }
    static var _isPrivate: Bool { get }
}

public typealias UITrait = any UITraitDefinition.Type

extension UITraitDefinition {
    public static var identifier: String { String(reflecting: Self.self) }
    public static var name: String { String(describing: Self.self) }
    public static var affectsColorAppearance: Bool { false }
    public static var _defaultValueRepresentsUnspecified: Bool { false }
    public static var _isPrivate: Bool { false }
}

public protocol _UICustomRawRepresentableTraitDefinition: UITraitDefinition {
    associatedtype _CustomRawValue
    static func _customRawValue(for value: Value) -> _CustomRawValue
    static func _value(from customRawValue: _CustomRawValue) -> Value?
}

public protocol UIMutableTraits {
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == CGFloat { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == CGFloat? { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Double { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Double? { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Int { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Int? { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value == Bool { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == CGFloat { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == Double { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: _UICustomRawRepresentableTraitDefinition, T._CustomRawValue == Int { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == CGFloat { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == Double { get set }
    subscript<T>(trait: T.Type) -> T.Value
    where T: UITraitDefinition, T.Value: RawRepresentable, T.Value.RawValue == Int { get set }
}
