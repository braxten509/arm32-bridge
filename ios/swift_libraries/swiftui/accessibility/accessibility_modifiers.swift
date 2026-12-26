// Attaches UIKit accessibility values and callbacks to a view.
//
// Used by programs to describe what assistive tools should read and do.
// Uses the accessibility attachment to keep repeated modifiers on one element.
//
// Main parts, in order: view entry points and modifiers on an existing element.

import UIKit

extension View {
    nonisolated public func accessibilityLabel<T: StringProtocol>(_ label: T) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityLabel(label, isEnabled: true)
    }

    nonisolated public func accessibilityLabel<T: StringProtocol>(
        _ label: T, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) { $0.accessibilityLabel = String(label) }
    }

    nonisolated public func accessibilityHint<T: StringProtocol>(_ hint: T) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityHint(hint, isEnabled: true)
    }

    nonisolated public func accessibilityHint<T: StringProtocol>(
        _ hint: T, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) { $0.accessibilityHint = String(hint) }
    }

    nonisolated public func accessibilityValue<T: StringProtocol>(_ value: T) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityValue(value, isEnabled: true)
    }

    nonisolated public func accessibilityValue<T: StringProtocol>(
        _ value: T, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) { $0.accessibilityValue = String(value) }
    }

    nonisolated public func accessibilityIdentifier(_ identifier: String) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityIdentifier(identifier, isEnabled: true)
    }

    nonisolated public func accessibilityIdentifier(
        _ identifier: String, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) { $0.accessibilityIdentifier = identifier }
    }

    nonisolated public func accessibilityHidden(_ hidden: Bool) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityHidden(hidden, isEnabled: true)
    }

    nonisolated public func accessibilityHidden(
        _ hidden: Bool, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) { $0.accessibilityElementsHidden = hidden }
    }

    nonisolated public func accessibilityInputLabels<T: StringProtocol>(_ labels: [T]) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityInputLabels(labels, isEnabled: true)
    }

    nonisolated public func accessibilityInputLabels<T: StringProtocol>(
        _ labels: [T], isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) { view in
            if view.responds(to: NSSelectorFromString("setAccessibilityUserInputLabels:")) {
                view.accessibilityUserInputLabels = labels.map { String($0) }
            }
        }
    }

    nonisolated public func accessibilityActivationPoint(_ point: CGPoint) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityActivationPoint(point, isEnabled: true)
    }

    nonisolated public func accessibilityActivationPoint(
        _ point: CGPoint, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) { $0.accessibilityActivationPoint = point }
    }

    nonisolated public func accessibilityRespondsToUserInteraction(_ responds: Bool = true) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityRespondsToUserInteraction(responds, isEnabled: true)
    }

    nonisolated public func accessibilityRespondsToUserInteraction(
        _ responds: Bool, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) { view in
            if view.responds(to: NSSelectorFromString("setAccessibilityRespondsToUserInteraction:")) {
                view.accessibilityRespondsToUserInteraction = responds
            }
        }
    }

    nonisolated public func accessibilityHeading(
        _ level: AccessibilityHeadingLevel
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment {
            $0.accessibilityTraits =
                level == .unspecified
                ? $0.accessibilityTraits.subtracting(.header) : $0.accessibilityTraits.union(.header)
        }
    }

    nonisolated public func accessibilityAdjustableAction(
        _ handler: @escaping (AccessibilityAdjustmentDirection) -> Void
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment { $0.adjust = handler }
    }

    nonisolated public func accessibilityScrollAction(
        _ handler: @escaping (Edge) -> Void
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment { $0.scroll = handler }
    }

    nonisolated public func accessibilityAction(
        _ kind: AccessibilityActionKind = .default, _ handler: @escaping () -> Void
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment { $0.actions.append((kind, handler)) }
    }

    nonisolated public func accessibilityAction<T: StringProtocol>(
        named name: T, _ handler: @escaping () -> Void
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment {
            $0.actions.append((AccessibilityActionKind(mode: .named(String(name))), handler))
        }
    }

    nonisolated public func accessibilityActivationPoint(_ point: UnitPoint) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityActivationPoint(point, isEnabled: true)
    }

    nonisolated public func accessibilityActivationPoint(
        _ point: UnitPoint, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) { view in
            let bounds = view.bounds
            let local = CGPoint(
                x: bounds.origin.x + bounds.size.width * point.x,
                y: bounds.origin.y + bounds.size.height * point.y)
            view.accessibilityActivationPoint = view.convert(local, to: nil)
        }
    }

    nonisolated public func accessibilityAddTraits(_ traits: AccessibilityTraits) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityAttachment { view in
            view.accessibilityTraits.formUnion(UIAccessibilityTraits(rawValue: traits.rawValue & ~(1 << 63)))
            if traits.contains(.isModal) { view.accessibilityViewIsModal = true }
        }
    }

    nonisolated public func accessibilityRemoveTraits(_ traits: AccessibilityTraits) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityAttachment { view in
            view.accessibilityTraits.subtract(UIAccessibilityTraits(rawValue: traits.rawValue & ~(1 << 63)))
            if traits.contains(.isModal) { view.accessibilityViewIsModal = false }
        }
    }

    nonisolated public func accessibilityDirectTouch(
        _ isDirectTouchArea: Bool = true, options: AccessibilityDirectTouchOptions = []
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        if isDirectTouchArea { return accessibilityAddTraits(.allowsDirectInteraction) }
        return accessibilityRemoveTraits(.allowsDirectInteraction)
    }

    nonisolated public func accessibility(activationPoint: CGPoint) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityActivationPoint(activationPoint)
    }

    nonisolated public func accessibility(activationPoint: UnitPoint) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityActivationPoint(activationPoint)
    }

    nonisolated public func accessibility(identifier: String) -> ModifiedContent<Self, AccessibilityAttachmentModifier>
    {
        return accessibilityIdentifier(identifier)
    }

    nonisolated public func accessibility(hidden: Bool) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityHidden(hidden)
    }

    nonisolated public func accessibility(addTraits traits: AccessibilityTraits) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityAddTraits(traits)
    }

    nonisolated public func accessibility(removeTraits traits: AccessibilityTraits) -> ModifiedContent<
        Self, AccessibilityAttachmentModifier
    > {
        return accessibilityRemoveTraits(traits)
    }
}

extension ModifiedContent where Modifier == AccessibilityAttachmentModifier {
    nonisolated public func accessibilityLabel<T: StringProtocol>(_ label: T) -> Self {
        return accessibilityLabel(label, isEnabled: true)
    }

    nonisolated public func accessibilityLabel<T: StringProtocol>(
        _ label: T, isEnabled: Bool
    ) -> Self {
        return updatingAccessibility(enabled: isEnabled) { $0.accessibilityLabel = String(label) }
    }

    nonisolated public func accessibilityHint<T: StringProtocol>(_ hint: T) -> Self {
        return accessibilityHint(hint, isEnabled: true)
    }

    nonisolated public func accessibilityHint<T: StringProtocol>(
        _ hint: T, isEnabled: Bool
    ) -> Self {
        return updatingAccessibility(enabled: isEnabled) { $0.accessibilityHint = String(hint) }
    }

    nonisolated public func accessibilityValue<T: StringProtocol>(_ value: T) -> Self {
        return accessibilityValue(value, isEnabled: true)
    }

    nonisolated public func accessibilityValue<T: StringProtocol>(
        _ value: T, isEnabled: Bool
    ) -> Self {
        return updatingAccessibility(enabled: isEnabled) { $0.accessibilityValue = String(value) }
    }

    nonisolated public func accessibilityIdentifier(_ identifier: String) -> Self {
        return accessibilityIdentifier(identifier, isEnabled: true)
    }

    nonisolated public func accessibilityIdentifier(
        _ identifier: String, isEnabled: Bool
    ) -> Self {
        return updatingAccessibility(enabled: isEnabled) { $0.accessibilityIdentifier = identifier }
    }

    nonisolated public func accessibilityHidden(_ hidden: Bool) -> Self {
        return accessibilityHidden(hidden, isEnabled: true)
    }

    nonisolated public func accessibilityHidden(
        _ hidden: Bool, isEnabled: Bool
    ) -> Self {
        return updatingAccessibility(enabled: isEnabled) { $0.accessibilityElementsHidden = hidden }
    }

    nonisolated public func accessibilityInputLabels<T: StringProtocol>(_ labels: [T]) -> Self {
        return accessibilityInputLabels(labels, isEnabled: true)
    }

    nonisolated public func accessibilityInputLabels<T: StringProtocol>(
        _ labels: [T], isEnabled: Bool
    ) -> Self {
        return updatingAccessibility(enabled: isEnabled) { view in
            if view.responds(to: NSSelectorFromString("setAccessibilityUserInputLabels:")) {
                view.accessibilityUserInputLabels = labels.map { String($0) }
            }
        }
    }

    nonisolated public func accessibilityActivationPoint(_ point: CGPoint) -> Self {
        return accessibilityActivationPoint(point, isEnabled: true)
    }

    nonisolated public func accessibilityActivationPoint(
        _ point: CGPoint, isEnabled: Bool
    ) -> Self {
        return updatingAccessibility(enabled: isEnabled) { $0.accessibilityActivationPoint = point }
    }

    nonisolated public func accessibilityRespondsToUserInteraction(_ responds: Bool = true) -> Self {
        return accessibilityRespondsToUserInteraction(responds, isEnabled: true)
    }

    nonisolated public func accessibilityRespondsToUserInteraction(
        _ responds: Bool, isEnabled: Bool
    ) -> Self {
        return updatingAccessibility(enabled: isEnabled) { view in
            if view.responds(to: NSSelectorFromString("setAccessibilityRespondsToUserInteraction:")) {
                view.accessibilityRespondsToUserInteraction = responds
            }
        }
    }

    nonisolated public func accessibilityHeading(
        _ level: AccessibilityHeadingLevel
    ) -> Self {
        return updatingAccessibility {
            $0.accessibilityTraits =
                level == .unspecified
                ? $0.accessibilityTraits.subtracting(.header) : $0.accessibilityTraits.union(.header)
        }
    }

    nonisolated public func accessibilityAdjustableAction(
        _ handler: @escaping (AccessibilityAdjustmentDirection) -> Void
    ) -> Self {
        return updatingAccessibility { $0.adjust = handler }
    }

    nonisolated public func accessibilityScrollAction(
        _ handler: @escaping (Edge) -> Void
    ) -> Self {
        return updatingAccessibility { $0.scroll = handler }
    }

    nonisolated public func accessibilityAction(
        _ kind: AccessibilityActionKind = .default, _ handler: @escaping () -> Void
    ) -> Self {
        return updatingAccessibility { $0.actions.append((kind, handler)) }
    }

    nonisolated public func accessibilityAction<T: StringProtocol>(
        named name: T, _ handler: @escaping () -> Void
    ) -> Self {
        return updatingAccessibility {
            $0.actions.append((AccessibilityActionKind(mode: .named(String(name))), handler))
        }
    }

    nonisolated public func accessibilityActivationPoint(_ point: UnitPoint) -> Self {
        return accessibilityActivationPoint(point, isEnabled: true)
    }

    nonisolated public func accessibilityActivationPoint(
        _ point: UnitPoint, isEnabled: Bool
    ) -> Self {
        return updatingAccessibility(enabled: isEnabled) { view in
            let bounds = view.bounds
            let local = CGPoint(
                x: bounds.origin.x + bounds.size.width * point.x,
                y: bounds.origin.y + bounds.size.height * point.y)
            view.accessibilityActivationPoint = view.convert(local, to: nil)
        }
    }

    nonisolated public func accessibilityAddTraits(_ traits: AccessibilityTraits) -> Self {
        return updatingAccessibility { view in
            view.accessibilityTraits.formUnion(UIAccessibilityTraits(rawValue: traits.rawValue & ~(1 << 63)))
            if traits.contains(.isModal) { view.accessibilityViewIsModal = true }
        }
    }

    nonisolated public func accessibilityRemoveTraits(_ traits: AccessibilityTraits) -> Self {
        return updatingAccessibility { view in
            view.accessibilityTraits.subtract(UIAccessibilityTraits(rawValue: traits.rawValue & ~(1 << 63)))
            if traits.contains(.isModal) { view.accessibilityViewIsModal = false }
        }
    }

    nonisolated public func accessibilityDirectTouch(
        _ isDirectTouchArea: Bool = true, options: AccessibilityDirectTouchOptions = []
    ) -> Self {
        if isDirectTouchArea { return accessibilityAddTraits(.allowsDirectInteraction) }
        return accessibilityRemoveTraits(.allowsDirectInteraction)
    }

    nonisolated public func accessibility(activationPoint: CGPoint) -> Self {
        return accessibilityActivationPoint(activationPoint)
    }

    nonisolated public func accessibility(activationPoint: UnitPoint) -> Self {
        return accessibilityActivationPoint(activationPoint)
    }

    nonisolated public func accessibility(identifier: String) -> Self {
        return accessibilityIdentifier(identifier)
    }

    nonisolated public func accessibility(hidden: Bool) -> Self {
        return accessibilityHidden(hidden)
    }

    nonisolated public func accessibility(addTraits traits: AccessibilityTraits) -> Self {
        return accessibilityAddTraits(traits)
    }

    nonisolated public func accessibility(removeTraits traits: AccessibilityTraits) -> Self {
        return accessibilityRemoveTraits(traits)
    }
}
