// Moves between navigation pages using a fade or a matched source.
//
// Used by the UIKit navigation controller's transition delegate.
// Uses the view tree's saved source rectangle and UIKit's animator.
//
// Main parts, in order: transition values, the view modifier, and the animator.

import UIKit

public struct _NavigationTransitionInputs: Sendable {}

public struct _NavigationTransitionOutputs: Sendable {
    fileprivate let kind: NavigationMovement
}

fileprivate enum NavigationMovement: @unchecked Sendable {
    case automatic
    case fade
    case zoom(MatchedPlaceKey)
}

public protocol NavigationTransition {
    func _outputs(for inputs: _NavigationTransitionInputs) -> _NavigationTransitionOutputs
}

public struct AutomaticNavigationTransition: NavigationTransition {
    public func _outputs(for inputs: _NavigationTransitionInputs) -> _NavigationTransitionOutputs {
        return .init(kind: .automatic)
    }
}

public struct CrossFadeNavigationTransition: NavigationTransition {
    public func _outputs(for inputs: _NavigationTransitionInputs) -> _NavigationTransitionOutputs {
        return .init(kind: .fade)
    }
}

public struct ZoomNavigationTransition: NavigationTransition {
    fileprivate let source: MatchedPlaceKey
    public func _outputs(for inputs: _NavigationTransitionInputs) -> _NavigationTransitionOutputs {
        return .init(kind: .zoom(source))
    }
}

public struct AnyNavigationTransition: NavigationTransition {
    private let make: (_NavigationTransitionInputs) -> _NavigationTransitionOutputs

    public init(_ transition: some NavigationTransition) { make = transition._outputs(for:) }

    public func _outputs(for inputs: _NavigationTransitionInputs) -> _NavigationTransitionOutputs {
        return make(inputs)
    }
}

extension NavigationTransition where Self == AutomaticNavigationTransition {
    public static var automatic: Self { return Self() }
}

extension NavigationTransition where Self == CrossFadeNavigationTransition {
    public static var crossFade: Self { return Self() }
}

extension NavigationTransition where Self == ZoomNavigationTransition {
    public static func zoom(sourceID: some Hashable, in namespace: Namespace.ID) -> Self {
        return Self(source: MatchedPlaceKey(namespace: namespace, id: AnyHashable(sourceID)))
    }
}

extension View {
    nonisolated public func navigationTransition<Transition: NavigationTransition>(
        _ style: Transition
    ) -> some View {
        return modifier(NavigationChromeModifier { chrome, _ in
            chrome.transition = style._outputs(for: _NavigationTransitionInputs())
        })
    }
}

extension _NavigationTransitionOutputs {
    @MainActor func animator(
        operation: UINavigationController.Operation, navigation: NavigationCoordinator
    ) -> (any UIViewControllerAnimatedTransitioning)? {
        switch kind {
        case .automatic: return nil
        case .fade: return NavigationPageAnimator(pushing: operation == .push, source: nil, navigation: navigation)
        case let .zoom(key):
            return NavigationPageAnimator(pushing: operation == .push, source: key, navigation: navigation)
        }
    }
}

@MainActor
private final class NavigationPageAnimator: NSObject, UIViewControllerAnimatedTransitioning {
    let pushing: Bool
    let source: MatchedPlaceKey?
    weak var navigation: NavigationCoordinator?

    init(pushing: Bool, source: MatchedPlaceKey?, navigation: NavigationCoordinator) {
        self.pushing = pushing
        self.source = source
        self.navigation = navigation
        super.init()
    }

    func transitionDuration(using transitionContext: (any UIViewControllerContextTransitioning)?) -> TimeInterval {
        return source == nil ? 0.25 : 0.42
    }

    func animateTransition(using context: any UIViewControllerContextTransitioning) {
        guard let incoming = context.view(forKey: .to), let outgoing = context.view(forKey: .from),
              let destination = context.viewController(forKey: .to) else {
            context.completeTransition(false)
            return
        }
        let container = context.containerView
        incoming.frame = context.finalFrame(for: destination)
        let moving = pushing ? incoming : outgoing
        if pushing { container.addSubview(incoming) }
        else { container.insertSubview(incoming, belowSubview: outgoing) }
        incoming.layoutIfNeeded()

        var zoom = CGAffineTransformIdentity
        if let source, let rectangle = navigation?.transitionRectangle(source, in: container) {
            let frame = moving.frame
            if frame.size.width > 0, frame.size.height > 0, rectangle.size.width > 0, rectangle.size.height > 0 {
                let horizontal = rectangle.size.width / frame.size.width
                let vertical = rectangle.size.height / frame.size.height
                let shift = CGAffineTransform(moving: rectangle.middle.x - frame.middle.x,
                                              rectangle.middle.y - frame.middle.y)
                zoom = CGAffineTransform(stretching: horizontal, vertical).then(shift)
            }
        }
        let initialCorner = moving.layer.cornerRadius
        let clipped = moving.clipsToBounds
        if !CGAffineTransformIsIdentity(zoom) { moving.clipsToBounds = true }
        if pushing {
            moving.transform = zoom
            moving.alpha = CGAffineTransformIsIdentity(zoom) ? 0 : 0.75
            if !CGAffineTransformIsIdentity(zoom) { moving.layer.cornerRadius = 16 }
        }
        UIView.animate(withDuration: transitionDuration(using: context), delay: 0,
                       options: [.curveEaseInOut, .beginFromCurrentState], animations: {
            moving.transform = self.pushing ? CGAffineTransformIdentity : zoom
            moving.alpha = self.pushing ? 1 : 0
            moving.layer.cornerRadius = self.pushing ? initialCorner : 16
        }, completion: { _ in
            moving.transform = CGAffineTransformIdentity
            moving.alpha = 1
            moving.layer.cornerRadius = initialCorner
            moving.clipsToBounds = clipped
            let cancelled = context.transitionWasCancelled
            if cancelled { incoming.removeFromSuperview() }
            context.completeTransition(!cancelled)
        })
    }
}

@MainActor
extension NavigationCoordinator {
    func transitionRectangle(_ key: MatchedPlaceKey, in view: UIView) -> CGRect? {
        if let source = transitionSource(key), source.window != nil { return source.convert(source.bounds, to: view) }
        func search(_ node: Node) -> Spot? {
            if let found = node.kept["transition source"] as? TransitionSource, found.key == key, found.spot.isKnown {
                return found.spot
            }
            for child in node.childrenInOrder {
                if let found = search(child) { return found }
            }
            return nil
        }
        for page in pages.reversed() {
            if let node = page.node, let spot = search(node) {
                let window = spot.onScreen(CGRect(origin: .zero, size: spot.rectangle.size))
                return view.convert(window, from: nil)
            }
        }
        return nil
    }
}
