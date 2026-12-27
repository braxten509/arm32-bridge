// Animates views with a spring told by how long it feels and how much it bounces.
//
// Used by views that animate, and by view controller transitions.
// Uses UIKit's damped spring animation.
//
// Main parts, in order: the spring's numbers, the view animation, and named transitions.

import Foundation
import CoreGraphics

/// The damping and the time until rest of a spring given by duration and bounce.
private func dampedSpring(duration: TimeInterval, bounce: CGFloat) -> (damping: CGFloat, settling: TimeInterval) {
    let limited = min(max(bounce, -0.99), 1)
    let damping = limited >= 0 ? max(1 - limited, 0.01) : 1 / (1 + limited)
    guard duration > 0 else { return (damping, 0) }
    let frequency = 2 * Double.pi / duration
    let ratio = Double(damping)
    // Rest means within a thousandth of the way still to go.
    let settling: Double
    if ratio < 1 {
        settling = Swift._log(1000) / (ratio * frequency)
    } else {
        settling = 9.23 / (frequency * (ratio - (ratio * ratio - 1).squareRoot()))
    }
    return (damping, settling)
}

extension UIView {
    @MainActor @preconcurrency public class func animate(
        springDuration duration: TimeInterval = 0.5, bounce: CGFloat = 0.0,
        initialSpringVelocity: CGFloat = 0.0, delay: TimeInterval = 0.0, options: UIView.AnimationOptions = [],
        animations: () -> Void, completion: ((Bool) -> Void)? = nil
    ) {
        let spring = dampedSpring(duration: duration, bounce: bounce)
        withoutActuallyEscaping(animations) { animations in
            animate(
                withDuration: spring.settling, delay: delay, usingSpringWithDamping: spring.damping,
                initialSpringVelocity: initialSpringVelocity, options: options, animations: animations,
                completion: completion)
        }
    }
}

extension UIViewController.Transition {
    public static func zoom(
        options: UIViewController.Transition.ZoomOptions? = nil,
        sourceViewProvider: @escaping (_ context: UIViewController.Transition.ZoomSourceViewProviderContext) -> UIView?
    ) -> Self {
        __zoom(with: options, sourceViewProvider: sourceViewProvider) as! Self
    }

    public static func zoom(
        options: UIViewController.Transition.ZoomOptions? = nil,
        sourceBarButtonItemProvider: @escaping (
            _ context: UIViewController.Transition.ZoomSourceViewProviderContext
        ) -> UIBarButtonItem?
    ) -> Self {
        __zoom(with: options, sourceBarButtonItemProvider: sourceBarButtonItemProvider) as! Self
    }

    public static var coverVertical: Self { __coverVertical() as! Self }
    public static var flipHorizontal: Self { __flipHorizontal() as! Self }
    public static var crossDissolve: Self { __crossDissolve() as! Self }
    public static var partialCurl: Self { __partialCurl() as! Self }
}

extension UIViewController.Transition.ZoomOptions {
    public var alignmentRectProvider: ((
        _ context: UIViewController.Transition.ZoomOptions.AlignmentRectContext
    ) -> CGRect?)? {
        get {
            guard let provider = __alignmentRectProvider else { return nil }
            return { context in
                let rect = provider(context)
                return rect.isNull ? nil : rect
            }
        }
        set {
            __alignmentRectProvider = newValue.map { provider in
                { context in provider(context) ?? .null }
            }
        }
    }
}
