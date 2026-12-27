// Takes what a view says about its use, and tells it when its window is being resized.
//
// Used by views that name their activity, mark passing content, or react to the shape of the device.
// Uses environment settings, row traits, and the window scene's geometry.
//
// Main parts, in order: what a view says, the hinge, and the resize watcher.

import Foundation
import UIKit

struct ActivityTrackingTagKey: EnvironmentKey { static let defaultValue: String? = nil }
struct InvalidatableContentKey: EnvironmentKey { static let defaultValue = false }

extension View {
    nonisolated public func interactionActivityTrackingTag(_ tag: String) -> some View {
        return environment(\.[setting: SettingKind<ActivityTrackingTagKey>()], tag)
    }

    /// Only a widget, waiting to be drawn anew, shows such content differently.
    nonisolated public func invalidatableContent(_ invalidatable: Bool = true) -> some View {
        return environment(\.[setting: SettingKind<InvalidatableContentKey>()], invalidatable)
    }

    nonisolated public func materialActiveAppearance(_ appearance: MaterialActiveAppearance) -> some View {
        return environment(\.materialActiveAppearance, appearance)
    }

    /// An iPhone has no typing to select a row, so the words are only kept with the row.
    nonisolated public func typeSelectEquivalent(_ text: Text?) -> some View {
        return _trait(TypeSelectEquivalentKey.self, text)
    }

    /// A phone has no hinge, so it never changes and there is never anything to tell.
    nonisolated public func onHingeChange(
        isEnabled: Bool = true,
        _ action: @escaping (_ oldContext: DeviceHingeContext, _ newContext: DeviceHingeContext) -> Void
    ) -> some View {
        return modifier(EmptyModifier())
    }

    nonisolated public func onInteractiveResizeChange(_ action: @escaping (Bool) -> Void) -> some View {
        return modifier(InteractiveResizeModifier(action: action))
    }
}

private struct InteractiveResizeModifier: ViewModifier {
    let action: (Bool) -> Void

    func body(content: Content) -> some View {
        return content.background(InteractiveResizeWatcher(action: action))
    }
}

private struct InteractiveResizeWatcher: UIViewRepresentable {
    let action: (Bool) -> Void

    func makeUIView(context: Context) -> ResizeWatchingView {
        let view = ResizeWatchingView(frame: .zero)
        view.isUserInteractionEnabled = false
        return view
    }

    func updateUIView(_ view: ResizeWatchingView, context: Context) { view.action = action }

    static func dismantleUIView(_ view: ResizeWatchingView, coordinator: Void) { view.watch(nil) }
}

private final class ResizeWatchingView: UIView {
    var action: (Bool) -> Void = { _ in }
    private var scene: NSObject?
    private var isResizing = false

    override func didMoveToWindow() {
        super.didMoveToWindow()
        watch(window?.windowScene)
    }

    func watch(_ next: NSObject?) {
        let watched = next?.responds(to: NSSelectorFromString("effectiveGeometry")) == true ? next : nil
        guard watched !== scene else { return }
        scene?.removeObserver(self, forKeyPath: "effectiveGeometry")
        scene = watched
        watched?.addObserver(self, forKeyPath: "effectiveGeometry", options: [.initial], context: nil)
    }

    override func observeValue(
        forKeyPath keyPath: String?, of object: Any?, change: [NSKeyValueChangeKey: Any]?,
        context: UnsafeMutableRawPointer?
    ) {
        let geometry = scene?.value(forKey: "effectiveGeometry") as? NSObject
        guard let geometry, geometry.responds(to: NSSelectorFromString("isInteractivelyResizing")) else { return }
        let resizing = (geometry.value(forKey: "isInteractivelyResizing") as? Bool) ?? false
        guard resizing != isResizing else { return }
        isResizing = resizing
        action(resizing)
    }

    deinit { scene?.removeObserver(self, forKeyPath: "effectiveGeometry") }
}
