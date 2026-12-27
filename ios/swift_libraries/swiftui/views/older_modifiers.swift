// The rules by which a program's own moving views, moving modifiers and modifiers of settings are made.
//
// Used by programs, whose types take these over by name when they are built. Uses `views.swift` and `modifiers.swift`
// for the work itself.
//
// Main parts, in order: views that move, modifiers that move, modifiers of what is handed down, those that look at the
// settings first, and what a program prints to find out why a view was made again.

public protocol _AnimatableView: Animatable, View {}

extension _AnimatableView {
    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return makeBody(view.value, inputs)
    }
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return _ViewListOutputs(made: makeBody(view.value, inputs.inputs)) }
}

/// What `made` gives, for a modifier in a list of views.
func listOutputs(
    _ inputs: _ViewListInputs, _ body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs,
    _ made: (_ViewInputs, @escaping (_Graph, _ViewInputs) -> _ViewOutputs) -> _ViewOutputs
) -> _ViewListOutputs {
    return _ViewListOutputs(made: made(inputs.inputs) { body($0, _ViewListInputs(inputs: $1)).made })
}

extension ViewModifier where Self: Animatable {
    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }
}

public protocol AnimatableModifier: Animatable, ViewModifier {}

extension AnimatableModifier {
    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return makeMoving(modifier.value, inputs, body) }

    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs { return listOutputs(inputs, body) { makeMoving(modifier.value, $0, $1) } }
}

extension ViewModifier where Body == Never {
    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? { return body(inputs) }
}

extension ViewModifier where Self: _GraphInputsModifier, Body == Never {
    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        var handed = _GraphInputs(environment: inputs.environment, node: inputs.node)
        _makeInputs(modifier: modifier, inputs: &handed)
        var inside = inputs
        inside.environment = handed.environment
        return body(_Graph(), inside)
    }

    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    nonisolated public static func _viewListCount(
        inputs: _ViewListCountInputs, body: (_ViewListCountInputs) -> Int?
    ) -> Int? { return body(inputs) }
}

extension _SceneModifier where Self: _GraphInputsModifier, Body == Never {
    nonisolated public static func _makeScene(
        modifier: _GraphValue<Self>, inputs: _SceneInputs, body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        var handed = _GraphInputs(environment: inputs.environment, node: inputs.node)
        _makeInputs(modifier: modifier, inputs: &handed)
        var inside = inputs
        inside.environment = handed.environment
        return body(_Graph(), inside)
    }
}

/// A modifier that finds out what it is from the settings around the view.
public protocol EnvironmentalModifier: ViewModifier where Body == Never {
    associatedtype ResolvedModifier: ViewModifier
    nonisolated func resolve(in environment: EnvironmentValues) -> ResolvedModifier
    nonisolated static var _requiresMainThread: Bool { get }
    nonisolated static var _tracksEnvironmentDependencies: Bool { get }
}

extension EnvironmentalModifier {
    nonisolated public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let resolved = inputs.node.reading { modifier.value.resolve(in: inputs.environment) }
        return ResolvedModifier._makeView(modifier: _GraphValue(resolved), inputs: inputs, body: body)
    }

    nonisolated public static func _makeViewList(
        modifier: _GraphValue<Self>, inputs: _ViewListInputs,
        body: @escaping (_Graph, _ViewListInputs) -> _ViewListOutputs
    ) -> _ViewListOutputs {
        return listOutputs(inputs, body) { _makeView(modifier: modifier, inputs: $0, body: $1) }
    }

    nonisolated public static var _requiresMainThread: Bool { return true }
    nonisolated public static var _tracksEnvironmentDependencies: Bool { return true }
}

extension View {
    /// Prints what made this view's body run again.
    public static func _printChanges() { print("\(Self.self): \(Node.current?.reason ?? "@self") changed.") }
    public static func _logChanges() { _printChanges() }
}

extension ViewModifier {
    public static func _printChanges() { print("\(Self.self): \(Node.current?.reason ?? "@self") changed.") }
    public static func _logChanges() { _printChanges() }
}
