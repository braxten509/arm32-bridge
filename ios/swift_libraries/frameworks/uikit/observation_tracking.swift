// Redraws and relays out views when an observed value they read changes.
//
// Used by the native side, which calls these in place of the plain layout, property and draw calls.
// Uses the Observation library.
//
// Main parts, in order: the watcher, view passes, and view controller passes.

import Foundation
import Observation

@MainActor private func watching(_ pass: () -> Void, again: @escaping @MainActor @Sendable () -> Void) {
    withObservationTracking {
        pass()
    } onChange: {
        // The change has not landed yet when this runs, so the new pass is only asked for afterwards.
        DispatchQueue.main.async { MainActor.assumeIsolated(again) }
    }
}

extension UIView {
    @objc(_layoutSubviewsTracked) private func layoutSubviewsTracked() {
        watching({ layoutSubviews() }) { [weak self] in self?.setNeedsLayout() }
    }

    @available(iOS 26.0, *)
    @objc(_updatePropertiesTracked) private func updatePropertiesTracked() {
        watching({ updateProperties() }) { [weak self] in self?.setNeedsUpdateProperties() }
    }

    @objc(_drawRectTracked:) private func drawRectTracked(_ rect: CGRect) {
        watching({ draw(rect) }) { [weak self] in self?.setNeedsDisplay() }
    }
}

extension UIViewController {
    @objc(_viewWillLayoutSubviewsTracked) private func viewWillLayoutSubviewsTracked() {
        watching({ viewWillLayoutSubviews() }) { [weak self] in self?.viewIfLoaded?.setNeedsLayout() }
    }

    @available(iOS 26.0, *)
    @objc(_updatePropertiesTracked) private func updatePropertiesTracked() {
        watching({ updateProperties() }) { [weak self] in self?.setNeedsUpdateProperties() }
    }
}
