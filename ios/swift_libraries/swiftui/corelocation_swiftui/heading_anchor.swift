// Tells a compass's headings for the top of a view, whichever way up the screen is.
//
// Used by programs that show a compass or turn a map.
// Uses `CLLocationManager.headingOrientation`, set from the view's orientation.
//
// Main parts, in order: the modifier, and the view that follows the screen's orientation.

@_exported import CoreLocation
import SwiftUI
import UIKit

extension View {
    nonisolated public func locationHeadingAnchor(
        manager: CLLocationManager, isEnabled: Bool = true
    ) -> some View {
        return background(HeadingAnchor(manager: manager, isEnabled: isEnabled).allowsHitTesting(false))
    }
}

private struct HeadingAnchor: UIViewRepresentable {
    let manager: CLLocationManager
    let isEnabled: Bool

    func makeUIView(context: Context) -> HeadingAnchorView { return HeadingAnchorView() }

    func updateUIView(_ view: HeadingAnchorView, context: Context) {
        view.anchor(manager, isEnabled)
    }

    static func dismantleUIView(_ view: HeadingAnchorView, coordinator: ()) {
        view.anchor(nil, false)
    }
}

private final class HeadingAnchorView: UIView {
    private var manager: CLLocationManager?
    private var isEnabled = false
    /// What the manager had before it was changed here, to be given back.
    private var before: CLDeviceOrientation?

    func anchor(_ manager: CLLocationManager?, _ isEnabled: Bool) {
        if self.manager !== manager || !isEnabled { giveBack() }
        (self.manager, self.isEnabled) = (manager, isEnabled)
        follow()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        follow()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        follow()
    }

    private func follow() {
        guard isEnabled, let manager, let orientation = window?.windowScene?.interfaceOrientation,
            // The two kinds of orientation count alike: each names the edge of the phone that is up.
            let wanted = CLDeviceOrientation(rawValue: Int32(orientation.rawValue)), wanted != .unknown
        else { return }
        if before == nil { before = manager.headingOrientation }
        manager.headingOrientation = wanted
    }

    private func giveBack() {
        if let before { manager?.headingOrientation = before }
        before = nil
    }
}
