// The place among the focused values where a model of a type is told.
//
// Used by programs that name the key of a focused model.
// Uses the same key as `focusedObject` and `FocusedObject`.
//
// Main parts, in order: observed models, then observable objects.

import Combine
import Observation

extension Observable {
    public static var focusedValueKey: WritableKeyPath<FocusedValues, Self?> { return FocusedValues.model(Self.self) }
}

extension ObservableObject {
    public static var focusedValueKey: WritableKeyPath<FocusedValues, Self?> { return FocusedValues.model(Self.self) }
}
