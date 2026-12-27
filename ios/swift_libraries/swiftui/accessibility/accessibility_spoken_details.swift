// Sets the words and touch points read by assistive tools.
//
// Used by views and by views that already have an accessibility attachment.
// Uses the view environment to resolve text and UIKit to expose it.
//
// Main parts, in order: keys, UIKit details, and modifier overloads.

import Accessibility
import UIKit

public struct AccessibilityCustomContentKey: Equatable {
    let label: Text
    let id: String

    public init(_ label: Text, id: String) {
        self.label = label
        self.id = id
    }

    public init(_ labelKey: LocalizedStringKey, id: String) { self.init(Text(labelKey), id: id) }
    public init(_ labelKey: LocalizedStringKey) { self.init(labelKey, id: labelKey.key) }

    @_disfavoredOverload
    public init(_ label: LocalizedStringResource) { self.init(Text(label), id: label.key) }

    public static func == (first: Self, second: Self) -> Bool { return first.id == second.id }
}

extension AccessiblePartsView: AXCustomContentProvider {
    var accessibilityCustomContent: [AXCustomContent]! {
        get { return spokenDetails.map { $0.1 } }
        set { spokenDetails = (newValue ?? []).map { ($0.label, $0) } }
    }

    func setSpokenDetail(
        _ key: AccessibilityCustomContentKey, _ value: Text?, _ importance: AXCustomContent.Importance
    ) {
        let old = spokenDetails.firstIndex { $0.0 == key.id }
        guard let value else {
            if let old { spokenDetails.remove(at: old) }
            return
        }
        let detail = AXCustomContent(
            label: key.label._resolveText(in: readingEnvironment),
            value: value._resolveText(in: readingEnvironment))
        detail.importance = importance
        if let old { spokenDetails[old] = (key.id, detail) } else { spokenDetails.append((key.id, detail)) }
    }

    func applySpokenDetails() {
        if responds(to: NSSelectorFromString("setAccessibilityDragSourceDescriptors:")) {
            accessibilityDragSourceDescriptors = descriptors(dragPoints)
        }
        if responds(to: NSSelectorFromString("setAccessibilityDropPointDescriptors:")) {
            accessibilityDropPointDescriptors = descriptors(dropPoints)
        }
    }

    private func descriptors(_ points: [(UnitPoint, String)]) -> [UIAccessibilityLocationDescriptor] {
        return points.map { point, name in
            let local = CGPoint(x: bounds.left + bounds.size.width * point.x,
                                y: bounds.top + bounds.size.height * point.y)
            return UIAccessibilityLocationDescriptor(name: name, point: local, in: self)
        }
    }
}

extension View {
    nonisolated public func accessibility(hint: Text) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityHint(hint)
    }

    nonisolated public func accessibility(
        inputLabels: [Text]
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityInputLabels(inputLabels)
    }

    nonisolated public func accessibility(label: Text) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityLabel(label)
    }

    nonisolated public func accessibility(value: Text) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityValue(value)
    }

    nonisolated public func accessibilityAction(
        named name: Text, _ handler: @escaping (
    ) -> Void) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment { view in
            let title = name._resolveText(in: view.readingEnvironment)
            view.actions.append((AccessibilityActionKind(mode: .named(title)), handler))
        }
    }

    nonisolated public func accessibilityAction(
        named nameKey: LocalizedStringKey, _ handler: @escaping (
    ) -> Void) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAction(named: Text(nameKey), handler)
    }

    nonisolated public func accessibilityCustomContent(
        _ key: AccessibilityCustomContentKey, _ value: Text?, importance: AXCustomContent.Importance = .default
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment { $0.setSpokenDetail(key, value, importance) }
    }

    nonisolated public func accessibilityCustomContent(
        _ key: AccessibilityCustomContentKey, _ valueKey: LocalizedStringKey,
        importance: AXCustomContent.Importance = .default
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityCustomContent(key, Text(valueKey), importance: importance)
    }

    nonisolated public func accessibilityCustomContent(
        _ label: Text, _ value: Text, importance: AXCustomContent.Importance = .default
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment { view in
            let key = AccessibilityCustomContentKey(label, id: label._resolveText(in: view.readingEnvironment))
            view.setSpokenDetail(key, value, importance)
        }
    }

    nonisolated public func accessibilityCustomContent(
        _ labelKey: LocalizedStringKey, _ value: Text, importance: AXCustomContent.Importance = .default
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityCustomContent(AccessibilityCustomContentKey(labelKey), value, importance: importance)
    }

    nonisolated public func accessibilityCustomContent(
        _ labelKey: LocalizedStringKey, _ valueKey: LocalizedStringKey,
        importance: AXCustomContent.Importance = .default
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityCustomContent(
            AccessibilityCustomContentKey(labelKey), Text(valueKey), importance: importance)
    }

    nonisolated public func accessibilityCustomContent<V>(
        _ key: AccessibilityCustomContentKey, _ value: V, importance: AXCustomContent.Importance = .default
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> where V : StringProtocol {
        return accessibilityCustomContent(key, Text(value), importance: importance)
    }

    nonisolated public func accessibilityCustomContent<V>(
        _ labelKey: LocalizedStringKey, _ value: V, importance: AXCustomContent.Importance = .default
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> where V : StringProtocol {
        return accessibilityCustomContent(AccessibilityCustomContentKey(labelKey), Text(value), importance: importance)
    }

    nonisolated public func accessibilityDragPoint(
        _ point: UnitPoint, description: LocalizedStringKey
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityDragPoint(point, description: Text(description))
    }

    nonisolated public func accessibilityDragPoint(
        _ point: UnitPoint, description: Text
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityDragPoint(point, description: description, isEnabled: true)
    }

    nonisolated public func accessibilityDragPoint<S>(
        _ point: UnitPoint, description: S
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> where S : StringProtocol {
        return accessibilityDragPoint(point, description: Text(description))
    }

    nonisolated public func accessibilityDragPoint(
        _ point: UnitPoint, description: LocalizedStringKey, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityDragPoint(point, description: Text(description), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityDragPoint(
        _ point: UnitPoint, description: Text, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) {
            $0.dragPoints.append((point, description._resolveText(in: $0.readingEnvironment)))
        }
    }

    nonisolated public func accessibilityDragPoint<S>(
        _ point: UnitPoint, description: S, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> where S : StringProtocol {
        return accessibilityDragPoint(point, description: Text(description), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityDropPoint(
        _ point: UnitPoint, description: LocalizedStringKey
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityDropPoint(point, description: Text(description))
    }

    nonisolated public func accessibilityDropPoint(
        _ point: UnitPoint, description: Text
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityDropPoint(point, description: description, isEnabled: true)
    }

    nonisolated public func accessibilityDropPoint<S>(
        _ point: UnitPoint, description: S
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> where S : StringProtocol {
        return accessibilityDropPoint(point, description: Text(description))
    }

    nonisolated public func accessibilityDropPoint(
        _ point: UnitPoint, description: LocalizedStringKey, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityDropPoint(point, description: Text(description), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityDropPoint(
        _ point: UnitPoint, description: Text, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) {
            $0.dropPoints.append((point, description._resolveText(in: $0.readingEnvironment)))
        }
    }

    nonisolated public func accessibilityDropPoint<S>(
        _ point: UnitPoint, description: S, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> where S : StringProtocol {
        return accessibilityDropPoint(point, description: Text(description), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityHint(_ hint: Text) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityHint(hint, isEnabled: true)
    }

    nonisolated public func accessibilityHint(
        _ hintKey: LocalizedStringKey
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityHint(Text(hintKey))
    }

    nonisolated public func accessibilityHint(
        _ hint: Text, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) {
            $0.accessibilityHint = hint._resolveText(in: $0.readingEnvironment)
        }
    }

    nonisolated public func accessibilityHint(
        _ hintKey: LocalizedStringKey, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityHint(Text(hintKey), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityInputLabels(
        _ inputLabelKeys: [LocalizedStringKey]
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityInputLabels(inputLabelKeys.map { Text($0) })
    }

    nonisolated public func accessibilityInputLabels(
        _ inputLabels: [Text]
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityInputLabels(inputLabels, isEnabled: true)
    }

    nonisolated public func accessibilityInputLabels(
        _ inputLabelKeys: [LocalizedStringKey], isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityInputLabels(inputLabelKeys.map { Text($0) }, isEnabled: isEnabled)
    }

    nonisolated public func accessibilityInputLabels(
        _ inputLabels: [Text], isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) { view in
            view.accessibilityUserInputLabels = inputLabels.map { $0._resolveText(in: view.readingEnvironment) }
        }
    }

    nonisolated public func accessibilityLabel(
        _ label: Text
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityLabel(label, isEnabled: true)
    }

    nonisolated public func accessibilityLabel(
        _ labelKey: LocalizedStringKey
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityLabel(Text(labelKey))
    }

    nonisolated public func accessibilityLabel(
        _ label: Text, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) {
            $0.accessibilityLabel = label._resolveText(in: $0.readingEnvironment)
        }
    }

    nonisolated public func accessibilityLabel(
        _ labelKey: LocalizedStringKey, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityLabel(Text(labelKey), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityScrollStatus(
        _ status: Text, isEnabled: Bool = true
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled, element: false) {
            $0.scrollStatus = status._resolveText(in: $0.readingEnvironment)
        }
    }

    nonisolated public func accessibilityScrollStatus(
        _ statusKey: LocalizedStringKey, isEnabled: Bool = true
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityScrollStatus(Text(statusKey), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityValue(
        _ valueDescription: Text
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityValue(valueDescription, isEnabled: true)
    }

    nonisolated public func accessibilityValue(
        _ valueKey: LocalizedStringKey
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityValue(Text(valueKey))
    }

    nonisolated public func accessibilityValue(
        _ valueDescription: Text, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled) {
            $0.accessibilityValue = valueDescription._resolveText(in: $0.readingEnvironment)
        }
    }

    nonisolated public func accessibilityValue(
        _ valueKey: LocalizedStringKey, isEnabled: Bool
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityValue(Text(valueKey), isEnabled: isEnabled)
    }

}

extension ModifiedContent where Modifier == AccessibilityAttachmentModifier {
    nonisolated public func accessibility(hint: Text) -> Self {
        return accessibilityHint(hint)
    }

    nonisolated public func accessibility(inputLabels: [Text]) -> Self {
        return accessibilityInputLabels(inputLabels)
    }

    nonisolated public func accessibility(label: Text) -> Self {
        return accessibilityLabel(label)
    }

    nonisolated public func accessibility(value: Text) -> Self {
        return accessibilityValue(value)
    }

    nonisolated public func accessibilityAction(named name: Text, _ handler: @escaping () -> Void) -> Self {
        return updatingAccessibility { view in
            let title = name._resolveText(in: view.readingEnvironment)
            view.actions.append((AccessibilityActionKind(mode: .named(title)), handler))
        }
    }

    nonisolated public func accessibilityAction(
        named nameKey: LocalizedStringKey, _ handler: @escaping (
    ) -> Void) -> Self {
        return accessibilityAction(named: Text(nameKey), handler)
    }

    nonisolated public func accessibilityCustomContent(
        _ key: AccessibilityCustomContentKey, _ value: Text?, importance: AXCustomContent.Importance = .default
    ) -> Self {
        return updatingAccessibility { $0.setSpokenDetail(key, value, importance) }
    }

    nonisolated public func accessibilityCustomContent(
        _ key: AccessibilityCustomContentKey, _ valueKey: LocalizedStringKey,
        importance: AXCustomContent.Importance = .default
    ) -> Self {
        return accessibilityCustomContent(key, Text(valueKey), importance: importance)
    }

    nonisolated public func accessibilityCustomContent(
        _ label: Text, _ value: Text, importance: AXCustomContent.Importance = .default
    ) -> Self {
        return updatingAccessibility { view in
            let key = AccessibilityCustomContentKey(label, id: label._resolveText(in: view.readingEnvironment))
            view.setSpokenDetail(key, value, importance)
        }
    }

    nonisolated public func accessibilityCustomContent(
        _ labelKey: LocalizedStringKey, _ value: Text, importance: AXCustomContent.Importance = .default
    ) -> Self {
        return accessibilityCustomContent(AccessibilityCustomContentKey(labelKey), value, importance: importance)
    }

    nonisolated public func accessibilityCustomContent(
        _ labelKey: LocalizedStringKey, _ valueKey: LocalizedStringKey,
        importance: AXCustomContent.Importance = .default
    ) -> Self {
        return accessibilityCustomContent(
            AccessibilityCustomContentKey(labelKey), Text(valueKey), importance: importance)
    }

    nonisolated public func accessibilityCustomContent<V>(
        _ key: AccessibilityCustomContentKey, _ value: V, importance: AXCustomContent.Importance = .default
    ) -> Self where V : StringProtocol {
        return accessibilityCustomContent(key, Text(value), importance: importance)
    }

    nonisolated public func accessibilityCustomContent<V>(
        _ labelKey: LocalizedStringKey, _ value: V, importance: AXCustomContent.Importance = .default
    ) -> Self where V : StringProtocol {
        return accessibilityCustomContent(AccessibilityCustomContentKey(labelKey), Text(value), importance: importance)
    }

    nonisolated public func accessibilityDragPoint(_ point: UnitPoint, description: LocalizedStringKey) -> Self {
        return accessibilityDragPoint(point, description: Text(description))
    }

    nonisolated public func accessibilityDragPoint(_ point: UnitPoint, description: Text) -> Self {
        return accessibilityDragPoint(point, description: description, isEnabled: true)
    }

    nonisolated public func accessibilityDragPoint<S>(
        _ point: UnitPoint, description: S
    ) -> Self where S : StringProtocol {
        return accessibilityDragPoint(point, description: Text(description))
    }

    nonisolated public func accessibilityDragPoint(
        _ point: UnitPoint, description: LocalizedStringKey, isEnabled: Bool
    ) -> Self {
        return accessibilityDragPoint(point, description: Text(description), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityDragPoint(_ point: UnitPoint, description: Text, isEnabled: Bool) -> Self {
        return updatingAccessibility(enabled: isEnabled) {
            $0.dragPoints.append((point, description._resolveText(in: $0.readingEnvironment)))
        }
    }

    nonisolated public func accessibilityDragPoint<S>(
        _ point: UnitPoint, description: S, isEnabled: Bool
    ) -> Self where S : StringProtocol {
        return accessibilityDragPoint(point, description: Text(description), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityDropPoint(_ point: UnitPoint, description: LocalizedStringKey) -> Self {
        return accessibilityDropPoint(point, description: Text(description))
    }

    nonisolated public func accessibilityDropPoint(_ point: UnitPoint, description: Text) -> Self {
        return accessibilityDropPoint(point, description: description, isEnabled: true)
    }

    nonisolated public func accessibilityDropPoint<S>(
        _ point: UnitPoint, description: S
    ) -> Self where S : StringProtocol {
        return accessibilityDropPoint(point, description: Text(description))
    }

    nonisolated public func accessibilityDropPoint(
        _ point: UnitPoint, description: LocalizedStringKey, isEnabled: Bool
    ) -> Self {
        return accessibilityDropPoint(point, description: Text(description), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityDropPoint(_ point: UnitPoint, description: Text, isEnabled: Bool) -> Self {
        return updatingAccessibility(enabled: isEnabled) {
            $0.dropPoints.append((point, description._resolveText(in: $0.readingEnvironment)))
        }
    }

    nonisolated public func accessibilityDropPoint<S>(
        _ point: UnitPoint, description: S, isEnabled: Bool
    ) -> Self where S : StringProtocol {
        return accessibilityDropPoint(point, description: Text(description), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityHint(_ hint: Text) -> Self {
        return accessibilityHint(hint, isEnabled: true)
    }

    nonisolated public func accessibilityHint(_ hintKey: LocalizedStringKey) -> Self {
        return accessibilityHint(Text(hintKey))
    }

    nonisolated public func accessibilityHint(_ hint: Text, isEnabled: Bool) -> Self {
        return updatingAccessibility(enabled: isEnabled) {
            $0.accessibilityHint = hint._resolveText(in: $0.readingEnvironment)
        }
    }

    nonisolated public func accessibilityHint(_ hintKey: LocalizedStringKey, isEnabled: Bool) -> Self {
        return accessibilityHint(Text(hintKey), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityInputLabels(_ inputLabelKeys: [LocalizedStringKey]) -> Self {
        return accessibilityInputLabels(inputLabelKeys.map { Text($0) })
    }

    nonisolated public func accessibilityInputLabels(_ inputLabels: [Text]) -> Self {
        return accessibilityInputLabels(inputLabels, isEnabled: true)
    }

    nonisolated public func accessibilityInputLabels(_ inputLabelKeys: [LocalizedStringKey], isEnabled: Bool) -> Self {
        return accessibilityInputLabels(inputLabelKeys.map { Text($0) }, isEnabled: isEnabled)
    }

    nonisolated public func accessibilityInputLabels(_ inputLabels: [Text], isEnabled: Bool) -> Self {
        return updatingAccessibility(enabled: isEnabled) { view in
            view.accessibilityUserInputLabels = inputLabels.map { $0._resolveText(in: view.readingEnvironment) }
        }
    }

    nonisolated public func accessibilityLabel(_ label: Text) -> Self {
        return accessibilityLabel(label, isEnabled: true)
    }

    nonisolated public func accessibilityLabel(_ labelKey: LocalizedStringKey) -> Self {
        return accessibilityLabel(Text(labelKey))
    }

    nonisolated public func accessibilityLabel(_ label: Text, isEnabled: Bool) -> Self {
        return updatingAccessibility(enabled: isEnabled) {
            $0.accessibilityLabel = label._resolveText(in: $0.readingEnvironment)
        }
    }

    nonisolated public func accessibilityLabel(_ labelKey: LocalizedStringKey, isEnabled: Bool) -> Self {
        return accessibilityLabel(Text(labelKey), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityScrollStatus(_ status: Text, isEnabled: Bool = true) -> Self {
        return updatingAccessibility(enabled: isEnabled, element: false) {
            $0.scrollStatus = status._resolveText(in: $0.readingEnvironment)
        }
    }

    nonisolated public func accessibilityScrollStatus(_ statusKey: LocalizedStringKey, isEnabled: Bool = true) -> Self {
        return accessibilityScrollStatus(Text(statusKey), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityValue(_ valueDescription: Text) -> Self {
        return accessibilityValue(valueDescription, isEnabled: true)
    }

    nonisolated public func accessibilityValue(_ valueKey: LocalizedStringKey) -> Self {
        return accessibilityValue(Text(valueKey))
    }

    nonisolated public func accessibilityValue(_ valueDescription: Text, isEnabled: Bool) -> Self {
        return updatingAccessibility(enabled: isEnabled) {
            $0.accessibilityValue = valueDescription._resolveText(in: $0.readingEnvironment)
        }
    }

    nonisolated public func accessibilityValue(_ valueKey: LocalizedStringKey, isEnabled: Bool) -> Self {
        return accessibilityValue(Text(valueKey), isEnabled: isEnabled)
    }

}
