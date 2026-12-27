// Carries a view's accessibility description and actions to UIKit.
//
// Used by accessibility modifiers, labels, and focus.
// Uses UIKit accessibility elements and layout groups.
//
// Main parts, in order: element actions, attachments, and modifier entry points.

import Accessibility
import UIKit

final class AccessiblePartsView: PartsView {
    var accessibilityContent: UIView?
    var chartDescriptor: AXChartDescriptor?
    var describesChart = false
    var readingEnvironment = EnvironmentValues()
    var spokenDetails: [(String, AXCustomContent)] = []
    var dragPoints: [(UnitPoint, String)] = []
    var dropPoints: [(UnitPoint, String)] = []
    var actions: [(AccessibilityActionKind, () -> Void)] = []
    var adjust: ((AccessibilityAdjustmentDirection) -> Void)?
    var scroll: ((Edge) -> Void)?
    var changedFocus: ((Bool) -> Void)?
    var zoom: ((AccessibilityZoomGestureAction) -> Void)?
    var scrollStatus: String?
    var sortPriority = 0.0
    var pairedLabel: LabeledPairKey?

    override func layoutSubviews() {
        super.layoutSubviews()
        speakPairedLabel()
    }

    override func accessibilityZoomIn(at point: CGPoint) -> Bool { return runZoom(.zoomIn, at: point) }
    override func accessibilityZoomOut(at point: CGPoint) -> Bool { return runZoom(.zoomOut, at: point) }

    private func runZoom(_ direction: AccessibilityZoomGestureAction.Direction, at point: CGPoint) -> Bool {
        guard let zoom else { return false }
        let local = convert(point, from: nil)
        let location = UnitPoint(
            x: bounds.size.width == 0 ? 0 : local.x / bounds.size.width,
            y: bounds.size.height == 0 ? 0 : local.y / bounds.size.height)
        zoom(.init(direction: direction, location: location, point: local))
        return true
    }

    override func accessibilityActivate() -> Bool { return run(.default) }
    override func accessibilityPerformEscape() -> Bool { return run(.escape) }
    override func accessibilityPerformMagicTap() -> Bool { return run(.magicTap) }
    override func accessibilityIncrement() { adjust?(.increment) }
    override func accessibilityDecrement() { adjust?(.decrement) }

    override func accessibilityScroll(_ direction: UIAccessibilityScrollDirection) -> Bool {
        guard let scroll else { return false }
        switch direction {
        case .left: scroll(.leading)
        case .right: scroll(.trailing)
        case .up, .previous: scroll(.top)
        case .down, .next: scroll(.bottom)
        default: return false
        }
        if let scrollStatus { UIAccessibility.post(notification: .pageScrolled, argument: scrollStatus) }
        return true
    }

    override func accessibilityElementDidBecomeFocused() { changedFocus?(true) }
    override func accessibilityElementDidLoseFocus() { changedFocus?(false) }

    private func run(_ kind: AccessibilityActionKind) -> Bool {
        guard let action = actions.last(where: { $0.0 == kind }) else { return false }
        action.1()
        return true
    }
}

struct AccessibilityDescription {
    var changes: [(AccessiblePartsView) -> Void] = []
    var behavior: AccessibilityChildBehavior?
    var makesElement = false

    func apply(_ view: AccessiblePartsView) {
        view.isAccessibilityElement = behavior?.mode != .contain && (makesElement || behavior != nil)
        view.accessibilityElementsHidden = false
        view.accessibilityContent = nil
        view.accessibilityElements = nil
        view.describesChart = false
        view.actions = []
        view.spokenDetails = []
        view.dragPoints = []
        view.dropPoints = []
        if view.responds(to: NSSelectorFromString("setAccessibilityUserInputLabels:")) {
            view.accessibilityUserInputLabels = nil
        }
        view.adjust = nil
        view.scroll = nil
        view.changedFocus = nil
        view.zoom = nil
        view.scrollStatus = nil
        view.sortPriority = 0
        view.pairedLabel = nil
        view.accessibilityLabel = nil
        view.accessibilityHint = nil
        view.accessibilityValue = nil
        view.accessibilityIdentifier = nil
        view.accessibilityTraits = []
        view.accessibilityViewIsModal = false
        if view.responds(to: NSSelectorFromString("setAccessibilityCustomRotors:")) {
            view.accessibilityCustomRotors = nil
        }
        changes.forEach { $0(view) }
        if !view.describesChart { view.chartDescriptor = nil }
        view.applySpokenDetails()
        guard view.responds(to: NSSelectorFromString("setAccessibilityCustomActions:")) else { return }
        view.accessibilityCustomActions = view.actions.compactMap { kind, action in
            guard case let .named(name) = kind.mode else { return nil }
            return UIAccessibilityCustomAction(name: name) { _ in
                action(); return true
            }
        }
    }
}

nonisolated public struct AccessibilityAttachmentModifier: ViewModifier {
    public typealias Body = Never
    var description = AccessibilityDescription()

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let view = node.kept["accessible group"] as? AccessiblePartsView ?? AccessiblePartsView()
            node.kept["accessible group"] = view
            return body(_Graph(), inputs).gathering { items in
                guard !items.isEmpty else { return items }
                let item = items.count == 1 ? items[0] : layered(items, .center)
                return [grouped(item, inputs, "accessible group") { _ in
                    view.readingEnvironment = inputs.environment
                    modifier.value.description.apply(view)
                }]
            }
        }
    }
}

extension View {
    nonisolated func accessibilityAttachment(
        enabled: Bool = true, element: Bool = true, _ change: @escaping (AccessiblePartsView) -> Void
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return modifier(.init(description: .init(changes: enabled ? [change] : [], makesElement: enabled && element)))
    }

    nonisolated public func accessibilityElement(children: AccessibilityChildBehavior = .ignore) -> some View {
        return modifier(AccessibilityAttachmentModifier(description: .init(behavior: children)))
    }

    nonisolated public func accessibilityIgnoresInvertColors(_ active: Bool = true) -> some View {
        return modifier(_AccessibilityIgnoresInvertColorsViewModifier(active: active))
    }
}

extension ModifiedContent where Modifier == AccessibilityAttachmentModifier {
    nonisolated func updatingAccessibility(
        enabled: Bool = true, element: Bool = true, _ change: @escaping (AccessiblePartsView) -> Void
    ) -> Self {
        var result = self
        if enabled {
            result.modifier.description.changes.append(change)
            result.modifier.description.makesElement = result.modifier.description.makesElement || element
        }
        return result
    }
}
