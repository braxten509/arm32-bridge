// Makes table columns with labels, cell views, and sort values.
//
// Used by programs building tables.
// Uses the same column storage for the initializer overloads.
//
// Main parts, in order: column initializers.

import Foundation

extension TableColumn where Sort == KeyPathComparator<RowValue>, Label == Text {
    nonisolated public init<V>(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, V>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where V : Comparable {
        self.init(label: Text(titleKey), content: content, comparator: KeyPathComparator(value))
    }

    @_disfavoredOverload
    nonisolated public init<V>(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, V>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where V : Comparable {
        self.init(label: Text(String(localized: titleResource)), content: content, comparator: KeyPathComparator(value))
    }

    @_disfavoredOverload
    nonisolated public init<S, V>(
        _ title: S,
        value: KeyPath<RowValue, V>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol, V : Comparable {
        self.init(label: Text(title), content: content, comparator: KeyPathComparator(value))
    }

    nonisolated public init<V>(
        _ text: Text,
        value: KeyPath<RowValue, V>,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where V : Comparable {
        self.init(label: text, content: content, comparator: KeyPathComparator(value))
    }

    nonisolated public init<V, C>(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, V>,
        comparator: C,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where V == C.Compared, C : SortComparator {
        self.init(label: Text(titleKey), content: content, comparator: KeyPathComparator(value, comparator: comparator))
    }

    @_disfavoredOverload
    nonisolated public init<V, C>(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, V>,
        comparator: C,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where V == C.Compared, C : SortComparator {
        self.init(label: Text(String(localized: titleResource)), content: content,
                  comparator: KeyPathComparator(value, comparator: comparator))
    }

    @_disfavoredOverload
    nonisolated public init<S, V, C>(
        _ title: S,
        value: KeyPath<RowValue, V>,
        comparator: C,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where S : StringProtocol, V == C.Compared, C : SortComparator {
        self.init(label: Text(title), content: content, comparator: KeyPathComparator(value, comparator: comparator))
    }

    nonisolated public init<V, C>(
        _ text: Text,
        value: KeyPath<RowValue, V>,
        comparator: C,
        @ViewBuilder content: @escaping (RowValue) -> Content
    ) where V == C.Compared, C : SortComparator {
        self.init(label: text, content: content, comparator: KeyPathComparator(value, comparator: comparator))
    }

    nonisolated public init(
        _ titleKey: LocalizedStringKey,
        value: KeyPath<RowValue, String>,
        comparator: String.StandardComparator = .localizedStandard
    ) where Content == Text {
        self.init(label: Text(titleKey), content: { Text($0[keyPath: value]) },
                  comparator: KeyPathComparator(value, comparator: comparator))
    }

    @_disfavoredOverload
    nonisolated public init(
        _ titleResource: LocalizedStringResource,
        value: KeyPath<RowValue, String>,
        comparator: String.StandardComparator = .localizedStandard
    ) where Content == Text {
        self.init(label: Text(String(localized: titleResource)), content: { Text($0[keyPath: value]) },
                  comparator: KeyPathComparator(value, comparator: comparator))
    }

    @_disfavoredOverload
    nonisolated public init<S>(
        _ title: S,
        value: KeyPath<RowValue, String>,
        comparator: String.StandardComparator = .localizedStandard
    ) where Content == Text, S : StringProtocol {
        self.init(label: Text(title), content: { Text($0[keyPath: value]) },
                  comparator: KeyPathComparator(value, comparator: comparator))
    }

    nonisolated public init(
        _ text: Text,
        value: KeyPath<RowValue, String>,
        comparator: String.StandardComparator = .localizedStandard
    ) where Content == Text {
        self.init(label: text, content: { Text($0[keyPath: value]) },
                  comparator: KeyPathComparator(value, comparator: comparator))
    }
}

struct TableBooleanOrder: SortComparator {
    var order = SortOrder.forward

    func compare(_ left: Bool, _ right: Bool) -> ComparisonResult {
        if left == right { return .orderedSame }
        return left == (order == .forward) ? .orderedDescending : .orderedAscending
    }
}
