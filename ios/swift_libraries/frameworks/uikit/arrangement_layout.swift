// Holds the two child controllers of an arrangement and pins their views in place.
//
// Used by apps with a main part and a second part beside or over it.
// Uses child view controllers and layout constraints.
//
// Main parts, in order: the public types, the kept state, the calls, and the layout.

import Foundation
import CoreGraphics
import ObjectiveC

extension UIArrangementViewController {
    public struct ViewPlacement: Equatable, Hashable, Sendable {
        let number: Int

        public static var primary: UIArrangementViewController.ViewPlacement { ViewPlacement(number: 0) }
        public static var secondary: UIArrangementViewController.ViewPlacement { ViewPlacement(number: 1) }
    }

    public protocol Arrangement {
        associatedtype ViewProperties

        var defaultViewProperties: ViewProperties { get }
        mutating func setViewProperties(
            _ properties: ViewProperties, for placement: UIArrangementViewController.ViewPlacement)
    }

    public struct ViewState {
        public private(set) var zIndex: Int
        public private(set) var splitAxis: UIAxis
        public private(set) var isHidden: Bool
    }
}

private final class ArrangementState {
    var children: [UIArrangementViewController.ViewPlacement: UIViewController] = [:]
    var arrangement: Any = UISplitArrangement()
    var constraints: [NSLayoutConstraint] = []
    var splitAxis: UIAxis = []
}

private var stateKey: UInt8 = 0

extension UIArrangementViewController {
    private var kept: ArrangementState {
        if let state = objc_getAssociatedObject(self, &stateKey) as? ArrangementState { return state }
        let state = ArrangementState()
        objc_setAssociatedObject(self, &stateKey, state, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        return state
    }

    @MainActor final public func updateArrangement<A>(_ arrangement: A, animated: Bool = false)
    where A: UIArrangementViewController.Arrangement {
        kept.arrangement = arrangement
        place(animated: animated)
    }

    @MainActor final public func state(
        for placement: UIArrangementViewController.ViewPlacement
    ) -> UIArrangementViewController.ViewState? {
        guard let child = kept.children[placement] else { return nil }
        return ViewState(
            zIndex: placement.number, splitAxis: kept.splitAxis, isHidden: child.viewIfLoaded?.isHidden ?? false)
    }

    @MainActor final public func viewController(
        for placement: UIArrangementViewController.ViewPlacement
    ) -> UIViewController? {
        kept.children[placement]
    }

    @MainActor final public func placement(
        for viewController: UIViewController
    ) -> UIArrangementViewController.ViewPlacement? {
        kept.children.first { $0.value === viewController }?.key
    }

    @MainActor final public func setViewController(
        _ viewController: UIViewController?, for placement: UIArrangementViewController.ViewPlacement,
        animated: Bool = false
    ) {
        if let old = kept.children[placement] {
            old.willMove(toParent: nil)
            old.view.removeFromSuperview()
            old.removeFromParent()
        }
        kept.children[placement] = viewController
        if let viewController {
            addChild(viewController)
            viewController.view.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(viewController.view)
            viewController.didMove(toParent: self)
        }
        place(animated: animated)
    }

    @MainActor private func place(animated: Bool) {
        let state = kept
        NSLayoutConstraint.deactivate(state.constraints)
        state.constraints = []
        let first = state.children[.primary]?.view
        let second = state.children[.secondary]?.view
        if let second { view.bringSubviewToFront(second) }
        let area: UIView = view
        func fill(_ child: UIView) -> [NSLayoutConstraint] {
            [
                child.topAnchor.constraint(equalTo: area.topAnchor),
                child.bottomAnchor.constraint(equalTo: area.bottomAnchor),
                child.leadingAnchor.constraint(equalTo: area.leadingAnchor),
                child.trailingAnchor.constraint(equalTo: area.trailingAnchor)
            ]
        }
        if let overlay = state.arrangement as? UIOverlayArrangement {
            state.splitAxis = []
            if let first { state.constraints += fill(first) }
            if let second {
                let edge = overlay.secondary.edge
                if edge == .top || edge == .bottom {
                    state.constraints += [
                        second.leadingAnchor.constraint(equalTo: area.leadingAnchor),
                        second.trailingAnchor.constraint(equalTo: area.trailingAnchor),
                        second.heightAnchor.constraint(equalTo: area.heightAnchor, multiplier: 0.5),
                        edge == .top
                            ? second.topAnchor.constraint(equalTo: area.topAnchor)
                            : second.bottomAnchor.constraint(equalTo: area.bottomAnchor)
                    ]
                } else {
                    state.constraints += [
                        second.topAnchor.constraint(equalTo: area.topAnchor),
                        second.bottomAnchor.constraint(equalTo: area.bottomAnchor),
                        second.widthAnchor.constraint(equalTo: area.widthAnchor, multiplier: 0.5),
                        edge == .leading
                            ? second.leadingAnchor.constraint(equalTo: area.leadingAnchor)
                            : second.trailingAnchor.constraint(equalTo: area.trailingAnchor)
                    ]
                }
            }
        } else if let split = state.arrangement as? UISplitArrangement {
            if let first, let second {
                state.constraints += halves(first, second, split)
            } else if let only = first ?? second {
                state.splitAxis = []
                state.constraints += fill(only)
            }
        }
        NSLayoutConstraint.activate(state.constraints)
        if animated { UIView.animate(withDuration: 0.3) { area.layoutIfNeeded() } }
    }

    /// Side by side when the area is wide, one above the other when it is tall.
    @MainActor private func halves(
        _ first: UIView, _ second: UIView, _ split: UISplitArrangement
    ) -> [NSLayoutConstraint] {
        let area: UIView = view
        var isWide = area.bounds.width > area.bounds.height
        if !split.allowedAxes.contains(.horizontal) { isWide = false }
        if !split.allowedAxes.contains(.vertical) { isWide = true }
        kept.splitAxis = isWide ? .horizontal : .vertical
        let preferred = (isWide ? split.secondary.width : split.secondary.height).preferred
        let whole = isWide ? area.widthAnchor : area.heightAnchor
        let part = isWide ? second.widthAnchor : second.heightAnchor
        var size: [NSLayoutConstraint] = []
        switch preferred.measure {
        case .automatic: size = [part.constraint(equalTo: whole, multiplier: 0.5)]
        case .fractional(let fraction): size = [part.constraint(equalTo: whole, multiplier: fraction)]
        case .absolute(let points): size = [part.constraint(equalToConstant: points)]
        case .intrinsic: size = []
        }
        if isWide {
            return size + [
                first.leadingAnchor.constraint(equalTo: area.leadingAnchor),
                first.trailingAnchor.constraint(equalTo: second.leadingAnchor),
                second.trailingAnchor.constraint(equalTo: area.trailingAnchor),
                first.topAnchor.constraint(equalTo: area.topAnchor),
                first.bottomAnchor.constraint(equalTo: area.bottomAnchor),
                second.topAnchor.constraint(equalTo: area.topAnchor),
                second.bottomAnchor.constraint(equalTo: area.bottomAnchor)
            ]
        }
        return size + [
            first.topAnchor.constraint(equalTo: area.topAnchor),
            first.bottomAnchor.constraint(equalTo: second.topAnchor),
            second.bottomAnchor.constraint(equalTo: area.bottomAnchor),
            first.leadingAnchor.constraint(equalTo: area.leadingAnchor),
            first.trailingAnchor.constraint(equalTo: area.trailingAnchor),
            second.leadingAnchor.constraint(equalTo: area.leadingAnchor),
            second.trailingAnchor.constraint(equalTo: area.trailingAnchor)
        ]
    }
}
