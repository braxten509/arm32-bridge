// Tells device motion in the frame of a view: its right, its top, and out of the screen.
//
// Used by games that steer by tilting, whichever way up their screen is.
// Uses the view's orientation and a setting of our own `CMMotionManager`.
//
// Main parts, in order: the modifier, and the view that follows the screen's orientation.

@_exported import CoreMotion
import SwiftUI
import UIKit

extension View {
    nonisolated public func deviceMotionAnchor(manager: CMMotionManager, isEnabled: Bool = true) -> some View {
        return background(MotionAnchor(manager: manager, isEnabled: isEnabled).allowsHitTesting(false))
    }
}

private struct MotionAnchor: UIViewRepresentable {
    let manager: CMMotionManager
    let isEnabled: Bool

    func makeUIView(context: Context) -> MotionAnchorView { return MotionAnchorView() }

    func updateUIView(_ view: MotionAnchorView, context: Context) {
        view.anchor(manager, isEnabled)
    }

    static func dismantleUIView(_ view: MotionAnchorView, coordinator: ()) {
        view.anchor(nil, false)
    }
}

private final class MotionAnchorView: UIView {
    private var manager: CMMotionManager?
    private var isEnabled = false

    func anchor(_ manager: CMMotionManager?, _ isEnabled: Bool) {
        if let last = self.manager, last !== manager { tell(last, 0) }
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
        guard let manager else { return }
        var turns = 0
        if isEnabled, let orientation = window?.windowScene?.interfaceOrientation {
            switch orientation {
            case .landscapeRight: turns = 1
            case .portraitUpsideDown: turns = 2
            case .landscapeLeft: turns = 3
            default: break
            }
        }
        tell(manager, turns)
    }

    /// Sends our manager the number of quarter turns.
    private func tell(_ manager: CMMotionManager, _ turns: Int) {
        let selector = NSSelectorFromString("gamebridgeSetAnchorTurns:")
        guard manager.responds(to: selector), let method = manager.method(for: selector) else { return }
        typealias Send = @convention(c) (AnyObject, Selector, Int) -> Void
        unsafeBitCast(method, to: Send.self)(manager, selector, turns)
    }
}
