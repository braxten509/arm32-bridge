// Makes table columns with labels, cell views, and sort values.
//
// Used by programs building tables.
// Uses the same column storage for the initializer overloads.
//
// Main parts, in order: column initializers.

import Foundation

extension TableColumn where RowValue : NSObject, Sort == SortDescriptor<RowValue>, Label == Text {
    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, Bool>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, Bool>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: SortDescriptor(value))
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, Bool>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, Bool>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, Bool?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, Bool?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: SortDescriptor(value))
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, Bool?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, Bool?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, Double>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, Double>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: SortDescriptor(value))
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, Double>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, Double>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, Double?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, Double?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: SortDescriptor(value))
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, Double?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, Double?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, Float>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, Float>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: SortDescriptor(value))
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, Float>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, Float>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, Float?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, Float?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: SortDescriptor(value))
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, Float?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, Float?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, Int8>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, Int8>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: SortDescriptor(value))
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, Int8>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, Int8>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, Int8?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, Int8?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: SortDescriptor(value))
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, Int8?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, Int8?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, Int16>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, Int16>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: SortDescriptor(value))
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, Int16>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, Int16>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, Int16?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, Int16?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: SortDescriptor(value))
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, Int16?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: SortDescriptor(value))
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, Int16?>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: SortDescriptor(value))
    }
}
