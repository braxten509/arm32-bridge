// Gives a group of views a single place in its parent.
//
// Used by containers that need a single child for a group.
// Uses the normal layer layout when the group holds several views.
//
// Main parts, in order: view adaptor and linked group trait.

@frozen
nonisolated public struct _UnaryViewAdaptor<Content: View>: View {
    public var content: Content
    public typealias Body = Never

    nonisolated public init(_ content: Content) { self.content = content }

    nonisolated public init(@ViewBuilder content: () -> Content) { self.init(content()) }

    public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        var inside = inputs
        inside.around = inside.around.alone
        let outputs = make(view.value.content, "unary content", inside)
        return outputs.gathering { items in
            if items.count == 1 { return items }
            return [layered(items, .center)]
        }
    }

    public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? { return 1 }
}

public struct _IsLinkedGroupTraitKey: _ViewTraitKey {
    public static let _linkedGroup = Self()
    public static var defaultValue: Bool { return false }
}
