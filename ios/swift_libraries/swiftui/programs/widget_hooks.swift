// The hooks WidgetKit needs into SwiftUI: making a widget's description and drawing its container background.
//
// Used by WidgetKit, which is a library of its own and can't reach into SwiftUI otherwise.
// Uses the widget configurations and the container background preference.
//
// Main parts, in order: reading graph values, making descriptions, and the background.

extension _GraphValue {
    public var _gamebridgeValue: Value { return value }
}

extension _WidgetOutputs {
    public init(_gamebridgeConfigurations: [Any]) { self.init(configurations: _gamebridgeConfigurations) }

    public var _gamebridgeConfigurations: [Any] {
        get { return configurations }
        set { configurations = newValue }
    }
}

/// What `configuration` describes.
public func _gamebridgeMakeWidget<Content: WidgetConfiguration>(_ configuration: Content) -> _WidgetOutputs {
    return Content._makeWidgetConfiguration(widget: _GraphValue(configuration), inputs: _WidgetInputs())
}

extension View {
    /// Puts the widget's container background behind it, or the system's own when it names none.
    @MainActor public func _gamebridgeWidgetBackground(removed: Bool) -> some View {
        return backgroundPreferenceValue(NavigationBackgroundKey.self) { backgrounds in
            if !removed {
                if let background = backgrounds[._gamebridgeWidget] {
                    background
                } else {
                    Color(uiColor: .systemBackground)
                }
            }
        }
    }
}
