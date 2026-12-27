// What changes the look, place or behavior of another view.
//
// Used by every program's views, which hold these types themselves: their fields lie as on an
// iPhone. Uses `Node` for what is kept.
//
// Main parts, in order: `ViewModifier`, the view it changes, and `ModifiedContent`, which holds both.

@preconcurrency
@MainActor
public protocol ViewModifier {
    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs
    nonisolated static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs
    nonisolated static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int?
    associatedtype Body: View
    @ViewBuilder
    func body(content: Content) -> Body
    typealias Content = _ViewModifier_Content<Self>
}

extension ViewModifier {
    /// Makes a program's own modifier: its body is made, with the changed view somewhere inside.
    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            changedByOwn(inputs, body) { content, inputs in
                make(ModifierBody(modifier: modifier.value, content: content), 1, inputs)
            }
        }
    }

    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(
            made: _makeView(modifier: modifier, inputs: inputs.inputs) { body($0, _ViewListInputs(inputs: $1)).made })
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? { return nil }

    @inlinable
    nonisolated public func concat<Other>(_ modifier: Other) -> ModifiedContent<Self, Other> {
        return .init(content: self, modifier: modifier)
    }
}

extension ViewModifier where Self: Animatable {
    /// The same for a modifier whose numbers can move.
    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return makeMoving(modifier.value, inputs, body)
    }

    nonisolated static func makeMoving(
        _ modifier: Self, _ inputs: _ViewInputs, _ body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            let shown = moved(modifier, inputs, "modifier")
            return changedByOwn(inputs, body) { content, inputs in
                make(ModifierBody(modifier: shown, content: content), 1, inputs)
            }
        }
    }
}

extension ViewModifier where Body == Never {
    public func body(content: Content) -> Never { fatalError("\(Self.self) has no body") }
}

/// Makes a body that has the view that `content` makes somewhere inside.
func changedByOwn(
    _ inputs: _ViewInputs, _ content: @escaping (_Graph, _ViewInputs) -> _ViewOutputs,
    _ body: (ChangedContent, _ViewInputs) -> _ViewOutputs
) -> _ViewOutputs {
    let changed = inputs.node.kept["content"] as? ChangedContent ?? ChangedContent()
    inputs.node.kept["content"] = changed
    changed.made = content
    changed.version += 1
    let made = body(changed, inputs)
    changed.makeOthers()
    return made
}

/// The view a program's own modifier changes, wherever its body put it.
final class ChangedContent {
    var made: (_Graph, _ViewInputs) -> _ViewOutputs = { _, _ in .none }
    var version = 0
    private var places: [(node: WeakNode, version: Int)] = []

    func make(_ inputs: _ViewInputs) -> _ViewOutputs {
        places.removeAll { $0.node.node == nil || $0.node.node === inputs.node }
        places.append((WeakNode(node: inputs.node), version))
        return made(_Graph(), inputs)
    }

    /// Makes the content anew where the modifier's own body had no reason to be.
    func makeOthers() {
        for place in places where place.version != version {
            guard let node = place.node.node, !node.isGone else { continue }
            node.isStale = true
            node.again?(node.environment)
        }
    }
}

private struct ModifierBody<Modifier: ViewModifier>: View {
    let modifier: Modifier
    let content: ChangedContent
    typealias Body = Never

    nonisolated static func _makeView(
        view: _GraphValue<ModifierBody<Modifier>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        return onMain {
            var connected = view.value.modifier
            inputs.node.isPicky = true
            connectProperties(of: &connected, to: inputs.node)
            let content = _ViewModifier_Content<Modifier>(content: view.value.content)
            return make(inputs.node.reading { connected.body(content: content) }, 0, inputs)
        }
    }
}

nonisolated public struct _ViewModifier_Content<Modifier: ViewModifier>: View {
    fileprivate let content: ChangedContent
    public typealias Body = Never
    public static func _makeView(
        view: _GraphValue<_ViewModifier_Content<Modifier>>, inputs: _ViewInputs
    ) -> _ViewOutputs { return view.value.content.make(inputs) }
}

@frozen
public struct ModifiedContent<Content, Modifier> {
    public typealias Body = Never
    public var content: Content
    public var modifier: Modifier
    @inlinable
    nonisolated public init(content: Content, modifier: Modifier) {
        self.content = content
        self.modifier = modifier
    }
}

extension ModifiedContent: View where Content: View, Modifier: ViewModifier {
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs {
        return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs))
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return Modifier._viewListCount(inputs: inputs, body: Content._viewListCount)
    }

    nonisolated public static func _makeView(
        view: _GraphValue<ModifiedContent<Content, Modifier>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let content = view.value.content
        return Modifier._makeView(modifier: _GraphValue(view.value.modifier), inputs: inputs) { _, inputs in
            make(content, 0, inputs)
        }
    }
}

extension ModifiedContent: ViewModifier where Content: ViewModifier, Modifier: ViewModifier {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? {
        return Modifier._viewListCount(inputs: inputs) { Content._viewListCount(inputs: $0, body: body) }
    }

    nonisolated public static func _makeView(
        modifier: _GraphValue<ModifiedContent<Content, Modifier>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let both = modifier.value
        // Each of the two gets a node of its own below this one.
        return Modifier._makeView(modifier: _GraphValue(both.modifier), inputs: inputs) { _, inputs in
            let inner = inputs.at(inputs.node.child("inner", Content.self))
            return inner.node.remaking {
                Content._makeView(modifier: _GraphValue(both.content), inputs: inner, body: body)
            }
        }
    }
}

/// Changes nothing.
@frozen
nonisolated public struct EmptyModifier: ViewModifier, BitwiseCopyable, Sendable {
    public static let identity = EmptyModifier()
    public typealias Body = Never
    @inlinable
    nonisolated public init() {}

    public static func _makeView(
        modifier: _GraphValue<EmptyModifier>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return body(_Graph(), inputs) }

    nonisolated public func body(content: Content) -> Never { fatalError("an empty modifier has no body") }
}

extension View {
    @inlinable
    nonisolated public func modifier<Modifier>(_ modifier: Modifier) -> ModifiedContent<Self, Modifier> {
        return .init(content: self, modifier: modifier)
    }
}

extension ModifiedContent: Equatable where Content: Equatable, Modifier: Equatable {
    nonisolated public static func == (first: Self, second: Self) -> Bool {
        return first.content == second.content && first.modifier == second.modifier
    }
}

extension ModifiedContent: DynamicViewContent where Content: DynamicViewContent, Modifier: ViewModifier {
    nonisolated public var data: Content.Data { return content.data }
}
