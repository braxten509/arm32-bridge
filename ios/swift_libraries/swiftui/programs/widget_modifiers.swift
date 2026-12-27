// Changes made to a widget's description before the system reads it.
//
// Used by widget declarations; widgets are never run inside their app.
// Uses the graph values that widget configurations are made with.
//
// Main parts, in order: the protocol, the empty change, and changes joined together.

@MainActor @preconcurrency
public protocol WidgetConfigurationModifier {
    nonisolated static func _makeWidgetConfiguration(
        modifier: _GraphValue<Self>, inputs: _WidgetInputs,
        body: @escaping (_Graph, _WidgetInputs) -> _WidgetOutputs
    ) -> _WidgetOutputs
}

extension EmptyWidgetConfiguration: WidgetConfigurationModifier {
    nonisolated public static func _makeWidgetConfiguration(
        modifier: _GraphValue<EmptyWidgetConfiguration>, inputs: _WidgetInputs,
        body: @escaping (_Graph, _WidgetInputs) -> _WidgetOutputs
    ) -> _WidgetOutputs {
        return body(_Graph(), inputs)
    }
}

extension ModifiedContent: WidgetConfiguration
where Content: WidgetConfiguration, Modifier: WidgetConfigurationModifier {
    nonisolated public static func _makeWidgetConfiguration(
        widget: _GraphValue<ModifiedContent<Content, Modifier>>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        let content = widget.value.content
        return Modifier._makeWidgetConfiguration(
            modifier: _GraphValue(widget.value.modifier), inputs: inputs
        ) { _, inputs in
            Content._makeWidgetConfiguration(widget: _GraphValue(content), inputs: inputs)
        }
    }
}

extension ModifiedContent: WidgetConfigurationModifier
where Content: WidgetConfigurationModifier, Modifier: WidgetConfigurationModifier {
    nonisolated public static func _makeWidgetConfiguration(
        modifier: _GraphValue<ModifiedContent<Content, Modifier>>, inputs: _WidgetInputs,
        body: @escaping (_Graph, _WidgetInputs) -> _WidgetOutputs
    ) -> _WidgetOutputs {
        let pair = modifier.value
        return Modifier._makeWidgetConfiguration(modifier: _GraphValue(pair.modifier), inputs: inputs) { _, inputs in
            Content._makeWidgetConfiguration(modifier: _GraphValue(pair.content), inputs: inputs, body: body)
        }
    }
}
