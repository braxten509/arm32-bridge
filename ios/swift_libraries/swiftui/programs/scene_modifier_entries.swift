// Lets view modifiers that programs also put on scenes work there.
//
// Used by scenes changed with `modifier`, and by programs' compiled calls to these entry points.
// Uses the scene preferences and the lifetime hooks that views have.
//
// Main parts, in order: the empty modifier, appearing, and preferences.

extension EmptyModifier: _SceneModifier {
    nonisolated public static func _makeScene(
        modifier: _GraphValue<EmptyModifier>, inputs: _SceneInputs,
        body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        return body(_Graph(), inputs)
    }
}

extension _AppearanceActionModifier: _SceneModifier {
    /// A scene appears once and stays as long as the app, so only the first action is ever run.
    public static func _makeScene(
        modifier: _GraphValue<_AppearanceActionModifier>, inputs: _SceneInputs,
        body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        let node = inputs.node
        if node.kept["appeared"] == nil {
            node.kept["appeared"] = true
            if let appear = modifier.value.appear { node.updates.afterwards { appear() } }
        }
        return body(_Graph(), inputs)
    }
}

extension _PreferenceWritingModifier: _SceneModifier {
    public static func _makeScene(
        modifier: _GraphValue<_PreferenceWritingModifier<Key>>, inputs: _SceneInputs,
        body: @escaping (_Graph, _SceneInputs) -> _SceneOutputs
    ) -> _SceneOutputs {
        let value = modifier.value.value
        let writing = ScenePreference<Key>(transform: { _ in value })
        return ScenePreference<Key>._makeScene(modifier: _GraphValue(writing), inputs: inputs, body: body)
    }
}
