// Makes table columns with labels, cell views, and sort values.
//
// Used by programs building tables.
// Uses the same column storage for the initializer overloads.
//
// Main parts, in order: column initializers.

import Foundation

extension TableColumn where Sort == Never, Label == Text {
    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: nil)
    }

    @_disfavoredOverload
    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: nil)
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: nil)
    }

    nonisolated public init(
        _ text: Text,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: nil)
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, String>
    ) where Content == Text {
        self.init(label: Text(titleKey), content: { Text($0[keyPath: value]) }, comparator: nil)
    }

    @_disfavoredOverload
    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, String>
    ) where Content == Text {
        self.init(label: Text(String(localized: titleResource)), content: { Text($0[keyPath: value]) }, comparator: nil)
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, String>
    ) where Content == Text, S : StringProtocol {
        self.init(label: Text(title), content: { Text($0[keyPath: value]) }, comparator: nil)
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, String>
    ) where Content == Text {
        self.init(label: text, content: { Text($0[keyPath: value]) }, comparator: nil)
    }
}
