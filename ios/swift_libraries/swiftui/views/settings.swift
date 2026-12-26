// Modifiers that change the settings for the views below.
//
// Used by programs' views, which hold these types themselves: their fields lie as on an iPhone.
// Uses `EnvironmentValues`, of which the views below get a changed copy.
//
// Main parts, in order: keeping the copy, the two modifiers, and the calls for models.

import Combine
import Observation

public protocol _GraphInputsModifier {
    static func _makeInputs(modifier: _GraphValue<Self>, inputs: inout _GraphInputs)
}

/// The settings with one changed. The same change to the same settings gives the same ones again,
/// so that views below see no difference.
private func changed(
    _ inputs: _ViewInputs, isSameChange: Bool, _ body: (_Graph, _ViewInputs) -> _ViewOutputs,
    _ change: @escaping (inout EnvironmentValues) -> Void
) -> _ViewOutputs {
    let inside = changed(inputs, isSameChange: isSameChange, change)
    let made = body(_Graph(), inside)
    let direction = inside.environment.layoutDirection
    guard direction != inputs.environment.layoutDirection else { return made }
    return made.changing { item in
        var turned = item.placed { whole, look, host, place in
            place(whole, look.turned(direction, in: whole.rectangle), host)
        }
        turned.spacing = item.spacing.turned
        turned.guide = { key, size in item.guide(key, size).map { key.isVertical ? $0 : size.width - $0 } }
        return turned
    }
}

private func changed(
    _ inputs: _ViewInputs, isSameChange: Bool, _ change: @escaping (inout EnvironmentValues) -> Void
) -> _ViewInputs {
    let node = inputs.node
    var inputs = inputs
    inputs.around.settingChanges?.append(change)
    if isSameChange, let last = node.kept["settings"] as? (before: Int, after: EnvironmentValues),
        last.before == inputs.environment.stamp
    {
        inputs.environment = last.after
        return inputs
    }
    let before = inputs.environment.stamp
    change(&inputs.environment)
    node.kept["settings"] = (before: before, after: inputs.environment)
    return inputs
}

@frozen
nonisolated public struct _EnvironmentKeyWritingModifier<Value>: ViewModifier, _GraphInputsModifier {
    public var keyPath: WritableKeyPath<EnvironmentValues, Value>
    public var value: Value
    public typealias Body = Never
    @inlinable
    nonisolated public init(keyPath: WritableKeyPath<EnvironmentValues, Value>, value: Value) {
        self.keyPath = keyPath
        self.value = value
    }

    public static func _makeInputs(
        modifier: _GraphValue<_EnvironmentKeyWritingModifier<Value>>, inputs: inout _GraphInputs
    ) { inputs.environment[keyPath: modifier.value.keyPath] = modifier.value.value }

    public static func _makeView(
        modifier: _GraphValue<_EnvironmentKeyWritingModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (path, value) = (modifier.value.keyPath, modifier.value.value)
        let last = inputs.node.kept["value"] as? Kept<Value>
        inputs.node.kept["value"] = Kept(value: value)
        let isSameChange = last.map { isSame($0.value, value) } ?? false
        return changed(inputs, isSameChange: isSameChange, body) { $0[keyPath: path] = value }
    }
}

@frozen
nonisolated public struct _EnvironmentKeyTransformModifier<Value>: ViewModifier, _GraphInputsModifier {
    public var keyPath: WritableKeyPath<EnvironmentValues, Value>
    public var transform: (inout Value) -> Void
    public typealias Body = Never
    @inlinable
    nonisolated public init(
        keyPath: WritableKeyPath<EnvironmentValues, Value>, transform: @escaping (inout Value) -> Void
    ) {
        self.keyPath = keyPath
        self.transform = transform
    }

    public static func _makeInputs(
        modifier: _GraphValue<_EnvironmentKeyTransformModifier<Value>>, inputs: inout _GraphInputs
    ) { modifier.value.transform(&inputs.environment[keyPath: modifier.value.keyPath]) }

    public static func _makeView(
        modifier: _GraphValue<_EnvironmentKeyTransformModifier<Value>>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let (path, transform) = (modifier.value.keyPath, modifier.value.transform)
        return changed(inputs, isSameChange: false, body) { transform(&$0[keyPath: path]) }
    }
}

extension View {
    @inlinable
    nonisolated public func environment<Value>(
        _ keyPath: WritableKeyPath<EnvironmentValues, Value>, _ value: Value
    ) -> some View { return modifier(_EnvironmentKeyWritingModifier(keyPath: keyPath, value: value)) }
    @inlinable
    nonisolated public func environmentObject<Model: ObservableObject>(_ object: Model) -> some View {
        return environment(Model.environmentStore, object)
    }
    nonisolated public func environment<Model: AnyObject & Observable>(_ object: Model?) -> some View {
        return environment(\.[model: ModelKind<Model>()], object)
    }
}
