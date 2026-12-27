// Describes accessories shown on a camera or on another screen.
//
// Used by programs that declare scene accessories.
// Uses view values without placing them in the app's scene tree.
//
// Main parts, in order: an accessory's view, the camera's, and the other screen's.

private nonisolated struct AccessoryView<Content: View>: SceneAccessoryContent {
    let enabled: Binding<Bool>
    let content: () -> Content
    var body: Never { return fatalError("An accessory view is its own content") }

    static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs {
        let accessory = content.value
        return onMain {
            guard accessory.enabled.wrappedValue else { return _SceneAccessoryOutputs() }
            return _SceneAccessoryOutputs(contents: [accessory.content()])
        }
    }
}

nonisolated public struct CameraCaptureAccessory<Content: View>: SceneAccessoryContent {
    private let enabled: Binding<Bool>
    private let content: () -> Content

    public init(@ViewBuilder content: @escaping () -> Content) {
        self.init(isEnabled: .constant(true), content: content)
    }

    public init(isEnabled: Binding<Bool>, @ViewBuilder content: @escaping () -> Content) {
        enabled = isEnabled
        self.content = content
    }

    nonisolated public var body: some SceneAccessoryContent { return AccessoryView(enabled: enabled, content: content) }
}

nonisolated public struct ExternalNonInteractiveAccessory<Content: View>: SceneAccessoryContent {
    private let enabled: Binding<Bool>
    private let content: () -> Content

    public init(@ViewBuilder content: @escaping () -> Content) {
        self.init(isEnabled: .constant(true), content: content)
    }

    public init(isEnabled: Binding<Bool>, @ViewBuilder content: @escaping () -> Content) {
        enabled = isEnabled
        self.content = content
    }

    nonisolated public var body: some SceneAccessoryContent { return AccessoryView(enabled: enabled, content: content) }
}
