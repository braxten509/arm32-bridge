// Describes what assistive tools and interactions do for a tab.
//
// Used by a tab's modifiers and the tab container.
// Uses tab metadata and the existing view interaction modifiers.
//
// Main parts, in order: accessibility values and tab actions.

import CoreTransferable
import Foundation

extension TabContent {
    nonisolated public func accessibilityLabel(
        _ value: Text, isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return changeTab { if isEnabled { $0.accessibilityLabel = value } }
    }

    nonisolated public func accessibilityLabel(
        _ value: LocalizedStringKey, isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return accessibilityLabel(Text(value), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityLabel<Title: StringProtocol>(
        _ value: Title, isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return accessibilityLabel(Text(value), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityHint(
        _ value: Text, isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return changeTab { if isEnabled { $0.accessibilityHint = value } }
    }

    nonisolated public func accessibilityHint(
        _ value: LocalizedStringKey, isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return accessibilityHint(Text(value), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityHint<Title: StringProtocol>(
        _ value: Title, isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return accessibilityHint(Text(value), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityValue(
        _ value: Text, isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return changeTab { if isEnabled { $0.accessibilityValue = value } }
    }

    nonisolated public func accessibilityValue(
        _ value: LocalizedStringKey, isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return accessibilityValue(Text(value), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityValue<Title: StringProtocol>(
        _ value: Title, isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return accessibilityValue(Text(value), isEnabled: isEnabled)
    }

    nonisolated public func accessibilityInputLabels(
        _ value: [Text], isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return changeTab { if isEnabled { $0.accessibilityInputLabels = value } }
    }

    nonisolated public func accessibilityInputLabels(
        _ value: [LocalizedStringKey], isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return accessibilityInputLabels(value.map { Text($0) }, isEnabled: isEnabled)
    }

    nonisolated public func accessibilityInputLabels<Title: StringProtocol>(
        _ value: [Title], isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return accessibilityInputLabels(value.map { Text($0) }, isEnabled: isEnabled)
    }

    nonisolated public func accessibilityIdentifier(
        _ value: String, isEnabled: Bool = true
    ) -> some TabContent<TabValue> {
        return changeTab { if isEnabled { $0.accessibilityIdentifier = value } }
    }

    nonisolated public func contextMenu<Items: View>(
        @ViewBuilder menuItems: () -> Items
    ) -> some TabContent<TabValue> {
        let items = menuItems()
        return transformTab { AnyView($0.contextMenu { items }) }
    }

    @MainActor @preconcurrency public func draggable<Payload: Transferable>(
        _ payload: @autoclosure @escaping () -> Payload
    ) -> some TabContent<TabValue> {
        return transformTab { AnyView($0.draggable(payload())) }
    }

    @MainActor @preconcurrency public func dropDestination<Payload: Transferable>(
        for payloadType: Payload.Type = Payload.self, action: @escaping ([Payload]) -> Void
    ) -> some TabContent<TabValue> {
        return transformTab { content in
            AnyView(content.dropDestination(for: payloadType) { payload, _ in
                action(payload)
                return true
            })
        }
    }

    nonisolated public func springLoadingBehavior(_ behavior: SpringLoadingBehavior) -> some TabContent<TabValue> {
        return transformTab { AnyView($0.springLoadingBehavior(behavior)) }
    }

    nonisolated public func swipeActions<Actions: View>(
        edge: HorizontalEdge = .trailing, allowsFullSwipe: Bool = true, @ViewBuilder content: () -> Actions
    ) -> some TabContent<TabValue> {
        let actions = content()
        return transformTab { AnyView($0.swipeActions(edge: edge, allowsFullSwipe: allowsFullSwipe) { actions }) }
    }
}
