// The modifiers that say how the views below move when something changes.
//
// Used by programs. Uses `Surroundings.changes`, through which each change passes on its way down.
//
// Main parts, in order: movement when a value changes, changing the change itself, and views that are
// only made again when they differ.

@frozen
nonisolated public struct _AnimationModifier<Value: Equatable>: ViewModifier {
    public var animation: Animation?
    public var value: Value
    public typealias Body = Never
    @inlinable
    nonisolated public init(animation: Animation?, value: Value) {
        self.animation = animation
        self.value = value
    }

    public static func _makeView(
        modifier: _GraphValue<_AnimationModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(
            _Graph(),
            inputs.animating(modifier.value.animation, when: modifier.value.value, isSame: { $0 == $1 }))
    }
}

/// The change in which a value was last another, and how the views below move in it.
private final class LastChange {
    var round = -1
    var change: (inout Transaction) -> Void = { _ in }
}

extension _ViewInputs {
    /// The same for the views below, which move by `animation` in changes of `value`.
    fileprivate func animating<Value>(
        _ animation: Animation?, when value: Value, isSame: (Value, Value) -> Bool
    ) -> _ViewInputs {
        return changing(when: value, isSame: isSame) { if !$0.disablesAnimations { $0.animation = animation } }
    }

    /// The same for the views below, for which `change` applies to changes of `value`.
    fileprivate func changing<Value>(
        when value: Value, isSame: (Value, Value) -> Bool, _ change: @escaping (inout Transaction) -> Void
    ) -> _ViewInputs {
        let last = node.kept["last change"] as? LastChange ?? LastChange()
        node.kept["last change"] = last
        if let known = node.kept["changing"] as? Kept<Value>, !isSame(known.value, value) {
            last.round = node.updates.round
        }
        node.kept["changing"] = Kept(value: value)
        last.change = change
        return passing { [updates = node.updates] in if last.round == updates.round { last.change(&$0) } }
    }

    /// The same for the views below, whose changes all go through `change`.
    func passing(_ change: @escaping (inout Transaction) -> Void) -> _ViewInputs {
        var inputs = self
        inputs.around.changes.insert(change, at: 0)
        return inputs
    }

    /// The same, where the latest `change` applies even to views that are not made again.
    fileprivate func passingLatest(_ change: @escaping (inout Transaction) -> Void) -> _ViewInputs {
        let last = node.kept["latest change"] as? LastChange ?? LastChange()
        node.kept["latest change"] = last
        last.change = change
        return passing { last.change(&$0) }
    }
}

/// The older way: moves whenever the view itself differs.
@frozen
nonisolated public struct _AnimationView<Content: Equatable & View>: View {
    public var content: Content
    public var animation: Animation?
    public typealias Body = Never
    @inlinable
    nonisolated public init(content: Content, animation: Animation?) {
        self.content = content
        self.animation = animation
    }

    public static func _makeView(view: _GraphValue<_AnimationView<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        let shown = view.value
        return make(
            shown.content, 0, inputs.animating(shown.animation, when: shown.content, isSame: { $0 == $1 }))
    }
}

@frozen
nonisolated public struct _TransactionModifier: ViewModifier, _GraphInputsModifier {
    public var transform: (inout Transaction) -> Void
    public typealias Body = Never
    @inlinable
    nonisolated public init(transform: @escaping (inout Transaction) -> Void) { self.transform = transform }
    public static func _makeInputs(modifier: _GraphValue<_TransactionModifier>, inputs: inout _GraphInputs) {}
    public static func _makeView(
        modifier: _GraphValue<_TransactionModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return body(_Graph(), inputs.passingLatest(modifier.value.transform)) }
}

@frozen
nonisolated public struct _ValueTransactionModifier<Value: Equatable>: ViewModifier, _GraphInputsModifier {
    public var value: Value
    public var transform: (inout Transaction) -> Void
    public typealias Body = Never
    @inlinable
    nonisolated public init(value: Value, transform: @escaping (inout Transaction) -> Void) {
        self.value = value
        self.transform = transform
    }
    public static func _makeInputs(
        modifier: _GraphValue<_ValueTransactionModifier<Value>>, inputs: inout _GraphInputs
    ) {}
    public static func _makeView(
        modifier: _GraphValue<_ValueTransactionModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (value, transform) = (modifier.value.value, modifier.value.transform)
        return body(_Graph(), inputs.changing(when: value, isSame: { $0 == $1 }, transform))
    }
}

/// Changes how a modifier moves, but not the view it is put on.
@frozen
nonisolated public struct _PushPopTransactionModifier<Content: ViewModifier>: ViewModifier {
    public var content: Content
    public var base: _TransactionModifier
    public typealias Body = Never
    @inlinable
    nonisolated public init(content: Content, transform: @escaping (inout Transaction) -> Void) {
        self.content = content
        base = .init(transform: transform)
    }
    public static func _makeView(
        modifier: _GraphValue<_PushPopTransactionModifier<Content>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let changed = inputs.passingLatest(modifier.value.base.transform)
        return Content._makeView(modifier: _GraphValue(modifier.value.content), inputs: changed) { graph, inside in
            var inside = inside
            inside.around.changes = inputs.around.changes
            return body(graph, inside)
        }
    }
}

/// Several modifiers that move in their own way, around a view that doesn't.
private struct ChangedAround<Content: View, Shown: View>: View {
    let content: Content
    let change: (inout Transaction) -> Void
    let shown: Shown
    private let place: ChangedContent
    typealias Body = Never

    nonisolated init(
        _ content: Content, _ change: @escaping (inout Transaction) -> Void,
        _ body: (PlaceholderContentView<Content>) -> Shown
    ) {
        self.content = content
        self.change = change
        place = ChangedContent()
        shown = body(PlaceholderContentView(content: place))
    }

    nonisolated static func _makeView(
        view: _GraphValue<ChangedAround<Content, Shown>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let (whole, around) = (view.value, inputs.around.changes)
        whole.place.made = { _, inside in
            var inside = inside
            inside.around.changes = around
            return make(whole.content, "content", inside)
        }
        return make(whole.shown, 0, inputs.passingLatest(whole.change))
    }
}

extension View {
    @inlinable
    nonisolated public func animation<Value: Equatable>(_ animation: Animation?, value: Value) -> some View {
        return modifier(_AnimationModifier(animation: animation, value: value))
    }
    @inlinable
    nonisolated public func transaction(_ transform: @escaping (inout Transaction) -> Void) -> some View {
        return modifier(_TransactionModifier(transform: transform))
    }
    @export(implementation)
    nonisolated public func transaction(
        value: some Equatable, _ transform: @escaping (inout Transaction) -> Void
    ) -> some View { return modifier(_ValueTransactionModifier(value: value, transform: transform)) }
    @inlinable
    @_disfavoredOverload
    nonisolated public func animation(_ animation: Animation?) -> some View {
        return transaction { if !$0.disablesAnimations { $0.animation = animation } }
    }
    nonisolated public func transaction<Shown: View>(
        _ transform: @escaping (inout Transaction) -> Void,
        @ViewBuilder body: (PlaceholderContentView<Self>) -> Shown
    ) -> some View { return ChangedAround(self, transform, body) }
    nonisolated public func animation<Shown: View>(
        _ animation: Animation?, @ViewBuilder body: (PlaceholderContentView<Self>) -> Shown
    ) -> some View {
        return ChangedAround(self, { if !$0.disablesAnimations { $0.animation = animation } }, body)
    }
}

extension View where Self: Equatable {
    @inlinable
    nonisolated public func animation(_ animation: Animation?) -> some View {
        return _AnimationView(content: self, animation: animation)
    }
    @inlinable
    nonisolated public func equatable() -> EquatableView<Self> { return EquatableView(content: self) }
}

extension ViewModifier {
    @inlinable
    nonisolated public func transaction(_ transform: @escaping (inout Transaction) -> Void) -> some ViewModifier {
        return _PushPopTransactionModifier(content: self, transform: transform)
    }
    @inlinable
    public func animation(_ animation: Animation?) -> some ViewModifier {
        return transaction { if !$0.disablesAnimations { $0.animation = animation } }
    }
}

/// A view that a program itself compares, to have it made again only when it differs.
@frozen
nonisolated public struct EquatableView<Content: Equatable & View>: View {
    public var content: Content
    public typealias Body = Never
    @inlinable
    nonisolated public init(content: Content) { self.content = content }

    public static func _makeView(view: _GraphValue<EquatableView<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        let node = inputs.node
        var content = view.value.content
        if let last = node.kept["equal"] as? Kept<Content>, last.value == content { content = last.value }
        node.kept["equal"] = Kept(value: content)
        return make(content, 0, inputs)
    }
}
