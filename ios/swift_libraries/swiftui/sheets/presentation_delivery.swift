// Shows one UIKit presentation for each active request.
//
// Used by sheets, dialogs, previews, and file pickers.
// Uses hosting views and the layout update queue.
//
// Main parts, in order: requests, their lifetime, and the presenting modifier.

import Foundation
import UIKit

struct PresentationRequest {
    var identity: AnyHashable
    var clear: () -> Void
    var onDismiss: (() -> Void)? = nil
    var build: @MainActor (PresentationDelivery, UIViewController) -> UIViewController?
    var update: @MainActor (UIViewController) -> Void = { _ in }
}

@MainActor
final class PresentationDelivery: NSObject, UIAdaptivePresentationControllerDelegate {
    private weak var node: Node?
    private weak var owner: UIViewController?
    private var controller: UIViewController?
    private var showing: PresentationRequest?
    private var requested: PresentationRequest?
    private var isClosing = false
    private var isFinished = false
    private var needsUpdate = false
    let attachment = Spot()
    var shouldDismiss: (() -> Bool)?
    var onAttemptToDismiss: (() -> Void)?
    var adaptation: ((UITraitCollection) -> UIModalPresentationStyle)?
    var keptDelegate: AnyObject?

    init(node: Node) { self.node = node }

    var isPresented: Bool { return showing != nil && !isClosing }

    func change(_ request: PresentationRequest?, owner: UIViewController?) {
        requested = request
        self.owner = owner
        needsUpdate = true
    }

    func settle() {
        guard !isClosing, !isFinished else { return }
        if let controller, let showing {
            if showing.identity == requested?.identity {
                if needsUpdate {
                    needsUpdate = false
                    requested?.update(controller)
                    self.showing = requested
                }
            } else {
                close(animated: true)
            }
            return
        }
        guard let request = requested, let owner, owner.viewIfLoaded?.window != nil,
            owner.presentedViewController == nil
        else { return }
        showing = request
        guard let made = request.build(self, owner) else {
            showing = nil
            return
        }
        needsUpdate = false
        controller = made
        if made.presentationController?.delegate == nil { made.presentationController?.delegate = self }
        owner.present(made, animated: true)
        if made.presentationController?.delegate == nil { made.presentationController?.delegate = self }
    }

    func dismiss() {
        guard isPresented else { return }
        showing?.clear()
        requested = nil
        close(animated: true)
    }

    func selected(_ action: () -> Void) {
        guard isPresented else { return }
        showing?.clear()
        requested = nil
        close(animated: true)
        action()
    }

    private func close(animated: Bool) {
        guard let controller, !isClosing else { return }
        isClosing = true
        let presenter = controller.presentingViewController ?? controller
        presenter.dismiss(animated: animated) { [self] in finishedClosing() }
    }

    private func finishedClosing() {
        let after = showing?.onDismiss
        showing = nil
        controller = nil
        keptDelegate = nil
        shouldDismiss = nil
        onAttemptToDismiss = nil
        adaptation = nil
        isClosing = false
        after?()
        if !isFinished { node?.updates.afterwards { [weak self] in onMain { self?.settle() } } }
    }

    func end() {
        isFinished = true
        requested = nil
        close(animated: false)
    }

    func presentationControllerShouldDismiss(_ presentationController: UIPresentationController) -> Bool {
        return shouldDismiss?() ?? true
    }

    func presentationControllerDidAttemptToDismiss(_ presentationController: UIPresentationController) {
        onAttemptToDismiss?()
    }

    func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
        guard !isClosing else { return }
        if showing?.identity == requested?.identity {
            showing?.clear()
            requested = nil
        }
        finishedClosing()
    }

    func adaptivePresentationStyle(
        for controller: UIPresentationController, traitCollection: UITraitCollection
    ) -> UIModalPresentationStyle {
        return adaptation?(traitCollection) ?? controller.presentationStyle
    }
}

nonisolated struct DeliveredPresentation: ViewModifier {
    let request: () -> PresentationRequest?
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let node = inputs.node
        let request = node.reading(modifier.value.request)
        let delivery = onMain {
            if let kept = node.kept["presentation"] as? PresentationDelivery { return kept }
            let made = PresentationDelivery(node: node)
            node.kept["presentation"] = made
            node.atEnd { onMain { made.end() } }
            return made
        }
        let outputs = body(_Graph(), inputs)
        onMain {
            let owner = node.updates.host?.controller ?? RunningApp.current?.presenter
            delivery.change(request, owner: owner)
        }
        let settle = {
            onMain {
                guard !node.isGone else { return }
                delivery.settle()
            }
        }
        node.updates.afterwards(.later, settle)
        node.updates.watch(node, settle)
        return outputs.changing { item in
            item.placed { place, look, host, show in
                onMain { delivery.attachment.note(place.rectangle, look, host) }
                show(place, look, host)
            }
        }
    }
}
