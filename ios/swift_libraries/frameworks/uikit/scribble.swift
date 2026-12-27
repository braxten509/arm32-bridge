// Offers places to write in with a pencil that are not text fields yet.
//
// Used by apps that turn an area into a text field when a pencil writes on it.
// Uses nothing of the system: a phone has no pencil, so writing never starts.
//
// Main parts, in order: the interaction, the delegate, and the delegate's defaults.

import Foundation
import CoreGraphics

@MainActor @preconcurrency open class UIIndirectScribbleInteraction<Delegate>: NSObject, UIInteraction
where Delegate: UIIndirectScribbleInteractionDelegate {
    @objc public private(set) weak var view: UIView?

    public private(set) weak var delegate: Delegate?

    @objc public func willMove(to view: UIView?) {}

    @objc public func didMove(to view: UIView?) { self.view = view }

    public init(delegate: Delegate) {
        self.delegate = delegate
        super.init()
    }

    public var isHandlingWriting: Bool { false }

    @objc deinit {}
}

extension UIIndirectScribbleInteraction: Sendable {}

public protocol UIIndirectScribbleInteractionDelegate: NSObjectProtocol {
    associatedtype ElementIdentifier: Hashable = String

    func indirectScribbleInteraction(
        _ interaction: any UIInteraction, requestElementsIn rect: CGRect,
        completion: @escaping ([ElementIdentifier]) -> Void)

    @MainActor func indirectScribbleInteraction(
        _ interaction: any UIInteraction, requestElementsIn rect: CGRect
    ) async -> [ElementIdentifier]

    func indirectScribbleInteraction(
        _ interaction: any UIInteraction, isElementFocused elementIdentifier: ElementIdentifier) -> Bool

    func indirectScribbleInteraction(
        _ interaction: any UIInteraction, frameForElement elementIdentifier: ElementIdentifier) -> CGRect

    func indirectScribbleInteraction(
        _ interaction: any UIInteraction, focusElementIfNeeded elementIdentifier: ElementIdentifier,
        referencePoint focusReferencePoint: CGPoint,
        completion: @escaping ((any UIResponder & UITextInput)?) -> Void)

    @MainActor func indirectScribbleInteraction(
        _ interaction: any UIInteraction, focusElementIfNeeded elementIdentifier: ElementIdentifier,
        referencePoint focusReferencePoint: CGPoint
    ) async -> (any UIResponder & UITextInput)?

    func indirectScribbleInteraction(
        _ interaction: any UIInteraction, shouldDelayFocusForElement elementIdentifier: ElementIdentifier) -> Bool

    func indirectScribbleInteraction(
        _ interaction: any UIInteraction, willBeginWritingInElement elementIdentifier: ElementIdentifier)

    func indirectScribbleInteraction(
        _ interaction: any UIInteraction, didFinishWritingInElement elementIdentifier: ElementIdentifier)
}

extension UIIndirectScribbleInteractionDelegate {
    public func indirectScribbleInteraction(
        _ interaction: any UIInteraction, willBeginWritingInElement elementIdentifier: ElementIdentifier
    ) {}

    public func indirectScribbleInteraction(
        _ interaction: any UIInteraction, didFinishWritingInElement elementIdentifier: ElementIdentifier
    ) {}

    public func indirectScribbleInteraction(
        _ interaction: any UIInteraction, shouldDelayFocusForElement elementIdentifier: ElementIdentifier
    ) -> Bool {
        false
    }
}

extension UIIndirectScribbleInteractionDelegate {
    @MainActor public func indirectScribbleInteraction(
        _ interaction: any UIInteraction, requestElementsIn rect: CGRect
    ) async -> [ElementIdentifier] {
        await withCheckedContinuation { waiting in
            indirectScribbleInteraction(interaction, requestElementsIn: rect) { waiting.resume(returning: $0) }
        }
    }

    @MainActor public func indirectScribbleInteraction(
        _ interaction: any UIInteraction, focusElementIfNeeded elementIdentifier: ElementIdentifier,
        referencePoint focusReferencePoint: CGPoint
    ) async -> (any UIResponder & UITextInput)? {
        await withCheckedContinuation { waiting in
            indirectScribbleInteraction(
                interaction, focusElementIfNeeded: elementIdentifier, referencePoint: focusReferencePoint
            ) { waiting.resume(returning: $0) }
        }
    }
}
