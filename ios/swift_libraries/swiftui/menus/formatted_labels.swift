// Builds labeled values from localized titles and format styles.
//
// Used by forms and summary rows.
// Uses Text to resolve the title and format the value in the current locale.
//
// Main parts, in order: custom contents and formatted values.

import Foundation

extension LabeledContent where Label == Text, Content: View {
    @_disfavoredOverload public init(_ titleResource: LocalizedStringResource, @ViewBuilder content: () -> Content) {
        self.init(content: content, label: { Text(titleResource) })
    }
}

extension LabeledContent where Label == Text, Content == Text {
    @_disfavoredOverload public init<Value: StringProtocol>(_ titleResource: LocalizedStringResource, value: Value) {
        self.init(titleResource) { Text(value).foregroundColor(.secondary) }
    }

    public init<Format: FormatStyle>(
        _ titleKey: LocalizedStringKey, value: Format.FormatInput, format: Format
    ) where Format.FormatInput: Equatable, Format.FormatOutput == String {
        self.init(titleKey) { Text(value, format: format).foregroundColor(.secondary) }
    }

    @_disfavoredOverload public init<Title: StringProtocol, Format: FormatStyle>(
        _ title: Title, value: Format.FormatInput, format: Format
    ) where Format.FormatInput: Equatable, Format.FormatOutput == String {
        self.init(title) { Text(value, format: format).foregroundColor(.secondary) }
    }

    @_disfavoredOverload public init<Format: FormatStyle>(
        _ titleResource: LocalizedStringResource, value: Format.FormatInput, format: Format
    ) where Format.FormatInput: Equatable, Format.FormatOutput == String {
        self.init(titleResource) { Text(value, format: format).foregroundColor(.secondary) }
    }
}

@usableFromInline internal struct KeyboardShortcutPickerOptionTraitKey: _ViewTraitKey {
    @usableFromInline internal static var defaultValue: KeyboardShortcut? { return nil }
}

@usableFromInline internal class LimitedAvailabilityEditMenuContentStorageBase {}
