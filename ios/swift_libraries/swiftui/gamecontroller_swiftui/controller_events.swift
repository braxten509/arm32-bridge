// Lets a SwiftUI view say that a game controller's presses are the game's, not the screen's.
//
// Used by games that import GameController beside SwiftUI.
// Uses our `GCEventInteraction`, put on a view behind the content.
//
// Main parts, in order: the options, the modifiers, and the view that carries the interaction.

@_exported import GameController
import SwiftUI
import UIKit

public struct GameControllerEventHandlingOptions {
    fileprivate var isInView = false

    public init() {}

    public static func receivesEventsInView(_ receivesEventsInView: Bool) -> GameControllerEventHandlingOptions {
        var options = GameControllerEventHandlingOptions()
        options.isInView = receivesEventsInView
        return options
    }
}

extension View {
    nonisolated public func handlesGameControllerEvents(matching types: GCUIEventTypes) -> some View {
        return handlesGameControllerEvents(matching: types, withOptions: nil)
    }

    nonisolated public func handlesGameControllerEvents(
        matching types: GCUIEventTypes, withOptions options: GameControllerEventHandlingOptions?
    ) -> some View {
        return background(ControllerEvents(types: types, isInView: options?.isInView ?? false))
    }
}

private struct ControllerEvents: UIViewRepresentable {
    let types: GCUIEventTypes
    let isInView: Bool

    func makeCoordinator() -> GCEventInteraction { return GCEventInteraction() }

    func makeUIView(context: Context) -> UIView {
        let view = UIView()
        view.addInteraction(context.coordinator)
        return view
    }

    func updateUIView(_ view: UIView, context: Context) {
        context.coordinator.handledEventTypes = types
        context.coordinator.receivesEventsInView = isInView
    }
}
