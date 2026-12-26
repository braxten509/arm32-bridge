// Adds accessibility details that affect how UIKit reads and navigates a view.
//
// Used by accessibility modifiers that refine existing elements.
// Uses the editable accessibility attachment and UIKit's text context.
//
// Main parts, in order: text context, view modifiers, and attached modifiers.

import UIKit

extension AccessibilityTextContentType {
    fileprivate var context: UIAccessibilityTextualContext? {
        switch name {
        case "console": return .console
        case "fileSystem": return .fileSystem
        case "messaging": return .messaging
        case "narrative": return .narrative
        case "sourceCode": return .sourceCode
        case "spreadsheet": return .spreadsheet
        case "wordProcessing": return .wordProcessing
        default: return nil
        }
    }
}

extension View {
    nonisolated public func accessibilityZoomAction(
        _ handler: @escaping (AccessibilityZoomGestureAction) -> Void
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment { view in
            view.accessibilityTraits.insert(.supportsZoom)
            view.zoom = handler
        }
    }

    nonisolated public func accessibilitySortPriority(
        _ priority: Double
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(element: false) { $0.sortPriority = priority }
    }

    nonisolated public func accessibility(
        sortPriority: Double
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilitySortPriority(sortPriority)
    }

    nonisolated public func accessibility(
        selectionIdentifier: AnyHashable
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityIdentifier(String(describing: selectionIdentifier))
    }

    nonisolated public func accessibilityScrollStatus(
        _ status: some StringProtocol, isEnabled: Bool = true
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment(enabled: isEnabled, element: false) { $0.scrollStatus = String(status) }
    }

    nonisolated public func accessibilityTextContentType(
        _ value: AccessibilityTextContentType
    ) -> ModifiedContent<Self, AccessibilityAttachmentModifier> {
        return accessibilityAttachment { view in
            if view.responds(to: NSSelectorFromString("setAccessibilityTextualContext:")) {
                view.accessibilityTextualContext = value.context
            }
        }
    }

    nonisolated public func accessibilityShowsLargeContentViewer() -> some View {
        return accessibilityAttachment(element: false) { view in
            if view.responds(to: NSSelectorFromString("setShowsLargeContentViewer:")) {
                view.showsLargeContentViewer = true
                view.largeContentTitle = view.accessibilityLabel
            }
        }
    }
}

extension ModifiedContent where Modifier == AccessibilityAttachmentModifier {
    nonisolated public func accessibilityZoomAction(
        _ handler: @escaping (AccessibilityZoomGestureAction) -> Void
    ) -> Self {
        return updatingAccessibility { view in
            view.accessibilityTraits.insert(.supportsZoom)
            view.zoom = handler
        }
    }

    nonisolated public func accessibilitySortPriority(_ priority: Double) -> Self {
        return updatingAccessibility(element: false) { $0.sortPriority = priority }
    }

    nonisolated public func accessibility(sortPriority: Double) -> Self {
        return accessibilitySortPriority(sortPriority)
    }

    nonisolated public func accessibility(selectionIdentifier: AnyHashable) -> Self {
        return accessibilityIdentifier(String(describing: selectionIdentifier))
    }

    nonisolated public func accessibilityScrollStatus(_ status: some StringProtocol, isEnabled: Bool = true) -> Self {
        return updatingAccessibility(enabled: isEnabled, element: false) { $0.scrollStatus = String(status) }
    }

    nonisolated public func accessibilityTextContentType(_ textContentType: AccessibilityTextContentType) -> Self {
        return updatingAccessibility { view in
            if view.responds(to: NSSelectorFromString("setAccessibilityTextualContext:")) {
                view.accessibilityTextualContext = textContentType.context
            }
        }
    }
}
