// What the views of a list say of themselves to the list that shows them.
//
// Used by programs' inlined modifiers, `ForEach`, sections and lists. Uses traits, which each `Item` carries.
//
// Main parts, in order: how a row may be changed, how it takes part in an outline, and what it is.

import Foundation

/// Removes elements from the data that the rows come from.
@usableFromInline
package struct OnDeleteTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: ((IndexSet) -> Void)? { return nil }
}

/// Moves elements of that data.
@usableFromInline
package struct OnMoveTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: ((IndexSet, Int) -> Void)? { return nil }
}

/// Whether this row stays though others may be removed.
@usableFromInline
package struct IsDeleteDisabledTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Bool { return false }
}

/// Whether this row stays in its place though others may be moved.
@usableFromInline
package struct IsMoveDisabledTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Bool { return false }
}

/// Whether it may come and go by itself, as one of several elements.
@usableFromInline
package struct CanTransitionTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Bool { return false }
}

/// How far a row is set in below others.
@usableFromInline
package struct DepthTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Int { return 0 }
}

/// Whether people may close a section.
@usableFromInline
package struct IsCollapsibleTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Bool { return true }
}

/// Whether what is below a row is shown.
@usableFromInline
package struct IsExpandedTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Binding<Bool>? { return nil }
}

/// Whether a row of an outline has none below it.
@usableFromInline
package struct IsLeafTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Bool { return false }
}

/// Whether a view shows nothing at all.
@usableFromInline
package struct IsEmptyViewTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Bool { return false }
}

/// Whether people may pick the row.
@usableFromInline
package struct IsSelectionEnabledTraitKey: _ViewTraitKey {
    @usableFromInline
    package static let defaultValue = true
}

/// What the row gives when it is dragged away.
@usableFromInline
package struct ItemProviderTraitKey: _ViewTraitKey {
    @usableFromInline
    package typealias Value = (() -> NSItemProvider?)?
    @inlinable
    package static var defaultValue: Value { return nil }
}

@usableFromInline
package struct OnMoveClipBackgroundTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Bool { return false }
}
