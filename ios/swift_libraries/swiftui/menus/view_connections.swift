// Connects views to publishers and to an editor's find panel.
//
// Used by views that receive published values and by text editors.
// Uses node lifetime to stop subscriptions and settings to pass find requests.
//
// Main parts, in order: subscriptions and find settings.

import Combine

extension View {
    nonisolated public func onReceive<Source: Publisher>(
        _ publisher: Source, perform action: @escaping (Source.Output) -> Void
    ) -> some View where Source.Failure == Never {
        return modifier(ReceiveValues(publisher: publisher, action: action))
    }

    nonisolated public func findNavigator(isPresented: Binding<Bool>) -> some View {
        return environment(
            \.[setting: SettingKind<EditorFindKey>()],
            FindContext(isPresented: isPresented, supportsReplace: true))
    }
}

private final class ReceivingValues<Source: Publisher> where Source.Failure == Never {
    let source: Source
    var action: (Source.Output) -> Void
    var connection: AnyCancellable?

    init(source: Source, action: @escaping (Source.Output) -> Void) {
        self.source = source
        self.action = action
    }
}

private nonisolated struct ReceiveValues<Source: Publisher>: ViewModifier where Source.Failure == Never {
    let publisher: Source
    let action: (Source.Output) -> Void
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let node = inputs.node
        let key = "publisher connection"
        if let receiver = node.kept[key] as? ReceivingValues<Source>, isSame(receiver.source, value.publisher) {
            receiver.action = value.action
        } else {
            let receiver = ReceivingValues(source: value.publisher, action: value.action)
            node.kept[key] = receiver
            node.updates.afterwards(.subscribed) { [weak node, weak receiver] in
                guard let node, !node.isGone, let receiver else { return }
                receiver.connection = receiver.source.sink { [weak receiver] value in
                    receiver?.action(value)
                }
            }
        }
        return body(_Graph(), inputs)
    }
}

struct EditorFindKey: EnvironmentKey {
    static let defaultValue: FindContext? = nil
}
