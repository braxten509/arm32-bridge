// Values that Foundation and Core Location already have, taught to be parameters, and the system's shortcuts.
//
// Used by parameters for places, repeating dates and names, and by apps that offer a system shortcut.
// Uses the value protocol and the display representations.
//
// Main parts, in order: values that stand for other values, system shortcuts, places, dates and names.

import CoreLocation
import Foundation

extension Duration: @retroactive CustomLocalizedStringResourceConvertible, DisplayRepresentable {
    public static var typeDisplayRepresentation: TypeDisplayRepresentation = "Duration"

    public var displayRepresentation: DisplayRepresentation {
        let writer = DateComponentsFormatter()
        writer.unitsStyle = .abbreviated
        writer.allowedUnits = [.hour, .minute, .second]
        let (seconds, attoseconds) = components
        let shown = writer.string(from: Double(seconds) + Double(attoseconds) / 1e18) ?? ""
        return DisplayRepresentation(title: LocalizedStringResource(stringLiteral: shown))
    }
}

/// A value of the app's own that can stand for one of several kinds the system knows.
public protocol _IntentValueRepresentable: _IntentValue {
    static var allIntentValueTypes: [any _IntentValue.Type] { get }
    var asIntentValue: any _IntentValue { get }
}

/// One of the shortcuts that come with the system. This phone has none, so no app is ever given one.
public struct SystemShortcut: Equatable, Sendable {
    public static let typeDisplayRepresentation: TypeDisplayRepresentation = "Shortcut"
    public static let persistentIdentifier: String = "SystemShortcut"
    public static let defaultResolverSpecification = EmptyResolverSpecification<SystemShortcut>()

    public static func == (a: SystemShortcut, b: SystemShortcut) -> Bool { true }
}

extension SystemShortcut: _SystemIntentValue {
    public typealias ValueType = SystemShortcut
    public typealias UnwrappedType = SystemShortcut

    public var displayRepresentation: DisplayRepresentation { "Shortcut" }
}

extension CLPlacemark: DisplayRepresentable, @retroactive CustomLocalizedStringResourceConvertible {
    public static var typeDisplayRepresentation: TypeDisplayRepresentation { "Place" }

    public var displayRepresentation: DisplayRepresentation {
        let parts = [name, locality, country].compactMap { $0 }
        return DisplayRepresentation(title: LocalizedStringResource(stringLiteral: parts.joined(separator: ", ")))
    }
}

extension CLPlacemark: _IntentValue {
    public typealias ValueType = CLPlacemark
    public typealias UnwrappedType = CLPlacemark

    public static var defaultResolverSpecification: EmptyResolverSpecification<CLPlacemark> {
        EmptyResolverSpecification()
    }
}

extension Calendar.RecurrenceRule: _IntentValue {
    public typealias ValueType = Calendar.RecurrenceRule
    public typealias UnwrappedType = Calendar.RecurrenceRule

    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<Calendar.RecurrenceRule>()
    }
}

extension PersonNameComponents: @retroactive CustomLocalizedStringResourceConvertible, _IntentValue,
    DisplayRepresentable
{
    public typealias ValueType = PersonNameComponents
    public typealias UnwrappedType = PersonNameComponents

    public static var typeDisplayRepresentation: TypeDisplayRepresentation = "Name"

    public var displayRepresentation: DisplayRepresentation {
        let shown = PersonNameComponentsFormatter().string(from: self)
        return DisplayRepresentation(title: LocalizedStringResource(stringLiteral: shown))
    }

    public static var defaultResolverSpecification: some ResolverSpecification {
        EmptyResolverSpecification<PersonNameComponents>()
    }
}
