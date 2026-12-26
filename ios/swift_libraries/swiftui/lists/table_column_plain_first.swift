// Makes table columns with labels, cell views, and sort values.
//
// Used by programs building tables.
// Uses the same column storage for the initializer overloads.
//
// Main parts, in order: column initializers.

import Foundation

extension TableColumn where RowValue == Sort.Compared, Label == Text {
    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        sortUsing comparator: Sort,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(titleKey), content: content, comparator: comparator)
    }

    @_disfavoredOverload
    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        sortUsing comparator: Sort,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: comparator)
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        sortUsing comparator: Sort,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol {
        self.init(label: Text(title), content: content, comparator: comparator)
    }

    nonisolated public init(
        _ text: Text,
        sortUsing comparator: Sort,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) {
        self.init(label: text, content: content, comparator: comparator)
    }
}
