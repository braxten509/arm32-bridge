// Holds the values passed to change observers.
//
// Used by change callbacks with one value or several values.
// Uses equality to compare changes and their values.
//
// Main parts, in order: one change and a group of observed values.

@usableFromInline
package struct OnChangeValue<Value: Equatable>: Equatable {
    @usableFromInline package let oldValue: Value
    @usableFromInline package let newValue: Value
    @usableFromInline package let changed: Bool

    @usableFromInline
    package init(oldValue: Value, newValue: Value, changed: Bool) {
        (self.oldValue, self.newValue, self.changed) = (oldValue, newValue, changed)
    }

    @usableFromInline
    package static func == (first: Self, second: Self) -> Bool {
        return first.changed == second.changed && first.oldValue == second.oldValue && first.newValue == second.newValue
    }
}

extension OnChangeValue: Sendable where Value: Sendable {}

@usableFromInline
package struct _OnChangeValuesPack<each Value>: Equatable where repeat each Value: Equatable {
    @usableFromInline package var values: (repeat each Value)

    @usableFromInline
    package init(_ values: repeat each Value) { self.values = (repeat each values) }

    @usableFromInline
    package static func == (first: Self, second: Self) -> Bool {
        for (left, right) in repeat (each first.values, each second.values) {
            if left != right { return false }
        }
        return true
    }
}
