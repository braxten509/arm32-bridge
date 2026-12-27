// Gives trait collections the values that only Swift names, and saves a language as text.
//
// Used by view code that asks a trait collection for these by name.
// Uses the typed reading and making of trait collections.
//
// Main parts, in order: the language, the alignment of text, and the use of less power.

import Foundation

extension UITraitTypesettingLanguage: _UICustomRawRepresentableTraitDefinition {
    public static func _customRawValue(for value: Locale.Language?) -> String? {
        value?.maximalIdentifier
    }

    public static func _value(from customRawValue: String?) -> Locale.Language?? {
        .some(customRawValue.map { Locale.Language(identifier: $0) })
    }
}

extension UITraitCollection {
    public var typesettingLanguage: Locale.Language? { self[UITraitTypesettingLanguage.self] }

    public convenience init(typesettingLanguage: Locale.Language?) {
        var overrides = UITraitOverrides()
        overrides.typesettingLanguage = typesettingLanguage
        self.init(base: nil, overrides: overrides)
    }

    public var resolvesNaturalAlignmentWithBaseWritingDirection: Bool {
        self[UITraitResolvesNaturalAlignmentWithBaseWritingDirection.self] ?? false
    }

    public convenience init(resolvesNaturalAlignmentWithBaseWritingDirection: Bool) {
        var overrides = UITraitOverrides()
        overrides.resolvesNaturalAlignmentWithBaseWritingDirection = resolvesNaturalAlignmentWithBaseWritingDirection
        self.init(base: nil, overrides: overrides)
    }

    public var systemPrefersReducedResourceUsage: Bool { self[UITraitSystemPrefersReducedResourceUsage.self] }

    public convenience init(systemPrefersReducedResourceUsage: Bool) {
        var overrides = UITraitOverrides()
        overrides.systemPrefersReducedResourceUsage = systemPrefersReducedResourceUsage
        self.init(base: nil, overrides: overrides)
    }
}
