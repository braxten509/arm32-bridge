// Exposes view-built descriptions and actions to assistive tools.
//
// Used by accessibility modifiers that accept views or charts.
// Uses the layout engine and UIKit accessibility containers.
//
// Main parts, in order: reading a view, view modifiers, and chart storage.

import Accessibility
import UIKit

private func accessibilityParts<Content: View>(
    _ content: Content, in environment: EnvironmentValues, size: CGSize
) -> (UIView, [UIView]) {
    return onMain {
        let controller = UIHostingController(rootView: content)
        controller.environment = environment
        let root = controller.view!
        let measured = controller.measurePresentation(.unspecified)
        root.frame = CGRect(origin: .zero, size: CGSize(width: max(size.width, measured.width),
                                                        height: max(size.height, measured.height)))
        root.layoutIfNeeded()
        controller._render(seconds: 0)
        func elements(_ view: UIView) -> [UIView] {
            if view.isAccessibilityElement { return [view] }
            return view.subviews.flatMap(elements)
        }
        return (root, elements(root))
    }
}

private func spokenText<Content: View>(
    of content: Content, in environment: EnvironmentValues, size: CGSize
) -> String {
    let (_, parts) = accessibilityParts(content, in: environment, size: size)
    return parts.compactMap(\.accessibilityLabel).joined(separator: ", ")
}

/// Which label goes with which content.
struct LabeledPairKey: Hashable {
    let namespace: Namespace.ID
    let id: AnyHashable
}

/// The texts of the labels on the screen, and the contents that wait for them.
private var labeledPairs = (
    texts: [LabeledPairKey: String](), views: [LabeledPairKey: NSHashTable<AccessiblePartsView>]())

extension AccessiblePartsView {
    /// Gives the paired label's text to the controls inside that have none, or speaks it itself without controls.
    func speakPairedLabel() {
        guard let key = pairedLabel, let text = labeledPairs.texts[key], !text.isEmpty else { return }
        var found = false
        func give(_ view: UIView) {
            if view.isAccessibilityElement {
                if view.accessibilityLabel?.isEmpty ?? true { view.accessibilityLabel = text }
                found = true
                return
            }
            view.subviews.forEach(give)
        }
        subviews.forEach(give)
        if !found && (accessibilityLabel?.isEmpty ?? true) {
            isAccessibilityElement = true
            accessibilityLabel = text
        }
    }
}

extension AccessibilityActionCategory {
    public init(_ name: Text) { self.init(name._resolveText(in: EnvironmentValues())) }
    public init(_ nameKey: LocalizedStringKey) { self.init(Text(nameKey)) }
}

extension View {
    nonisolated public func accessibilityAction<Label: View>(
        action: @escaping () -> Void, @ViewBuilder label: () -> Label
    ) -> some View {
        let source = label()
        return accessibilityAttachment { view in
            let (_, parts) = accessibilityParts(source, in: view.readingEnvironment, size: view.bounds.size)
            let name = parts.compactMap(\.accessibilityLabel).joined(separator: ", ")
            if !name.isEmpty { view.actions.append((AccessibilityActionKind(mode: .named(name)), action)) }
        }
    }

    nonisolated public func accessibilityLabel<Content: View>(
        @ViewBuilder content: (PlaceholderContentView<Self>) -> Content
    ) -> some View {
        let original = ChangedContent()
        original.made = { _, inputs in make(self, "labeled", inputs) }
        let source = content(PlaceholderContentView<Self>(content: original))
        return accessibilityAttachment { view in
            let text = spokenText(of: source, in: view.readingEnvironment, size: view.bounds.size)
            if !text.isEmpty { view.accessibilityLabel = text }
        }
    }

    nonisolated public func accessibilityLabeledPair<ID: Hashable>(
        role: AccessibilityLabeledPairRole, id: ID, in namespace: Namespace.ID
    ) -> some View {
        let key = LabeledPairKey(namespace: namespace, id: AnyHashable(id))
        let source = self
        return accessibilityAttachment(element: false) { view in
            switch role {
            case .label:
                labeledPairs.texts[key] = spokenText(of: source, in: view.readingEnvironment, size: view.bounds.size)
                labeledPairs.views[key]?.allObjects.forEach { $0.speakPairedLabel() }
            case .content:
                let waiting = labeledPairs.views[key] ?? NSHashTable.weakObjects()
                waiting.add(view)
                labeledPairs.views[key] = waiting
                view.pairedLabel = key
                view.speakPairedLabel()
            }
        }
    }

    nonisolated public func accessibilityActions<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        return accessibilityActions(category: .default, content)
    }

    nonisolated public func accessibilityActions<Content: View>(
        category: AccessibilityActionCategory, @ViewBuilder _ content: () -> Content
    ) -> some View {
        let source = content()
        return accessibilityAttachment { view in
            let (_, parts) = accessibilityParts(source, in: view.readingEnvironment, size: view.bounds.size)
            for part in parts where part.accessibilityTraits.contains(.button) {
                guard let name = part.accessibilityLabel else { continue }
                view.actions.append((AccessibilityActionKind(mode: .named(name)), { _ = part.accessibilityActivate() }))
            }
        }
    }

    nonisolated public func accessibilityChildren<Content: View>(@ViewBuilder children: () -> Content) -> some View {
        let source = children()
        return accessibilityAttachment(element: false) { view in
            let (root, parts) = accessibilityParts(source, in: view.readingEnvironment, size: view.bounds.size)
            view.accessibilityContent = root
            view.accessibilityElements = parts
        }
    }

    nonisolated public func accessibilityShowsLargeContentViewer<Content: View>(
        @ViewBuilder _ largeContentView: () -> Content
    ) -> some View {
        let source = largeContentView()
        return accessibilityAttachment(element: false) { view in
            let (_, parts) = accessibilityParts(source, in: view.readingEnvironment, size: view.bounds.size)
            view.showsLargeContentViewer = true
            view.largeContentTitle = parts.compactMap(\.accessibilityLabel).joined(separator: ", ")
            view.largeContentImage = parts.compactMap { ($0 as? UIImageView)?.image }.first
        }
    }

    nonisolated public func accessibilityChartDescriptor<R: AXChartDescriptorRepresentable>(
        _ representable: R
    ) -> some View {
        return accessibilityAttachment { view in
            if let chart = view.accessibilityChartDescriptor {
                representable.updateChartDescriptor(chart)
            } else {
                view.accessibilityChartDescriptor = representable.makeChartDescriptor()
            }
            view.describesChart = true
        }
    }
}

extension AccessiblePartsView: AXChart {
    var accessibilityChartDescriptor: AXChartDescriptor? {
        get { return chartDescriptor }
        set { chartDescriptor = newValue }
    }
}

public struct _AccessibilityQuickActionStyle {
    let announcesPrompt: Bool
}

public protocol AccessibilityQuickActionStyle {
    static var _style: _AccessibilityQuickActionStyle { get }
}

public struct AccessibilityQuickActionPromptStyle: AccessibilityQuickActionStyle {
    @usableFromInline init() {}
    public static var _style: _AccessibilityQuickActionStyle { return .init(announcesPrompt: true) }
}

extension AccessibilityQuickActionStyle where Self == AccessibilityQuickActionPromptStyle {
    public static var prompt: Self { return Self() }
}

private struct QuickActionContent {
    let style: _AccessibilityQuickActionStyle
    let content: AnyView
    let isActive: Binding<Bool>?
}

private struct QuickActionSetting: EnvironmentKey { static let defaultValue: QuickActionContent? = nil }

extension View {
    nonisolated public func accessibilityQuickAction<Style: AccessibilityQuickActionStyle, Content: View>(
        style: Style, @ViewBuilder content: () -> Content
    ) -> some View {
        return environment(\.[setting: SettingKind<QuickActionSetting>()],
                           QuickActionContent(style: Style._style, content: AnyView(content()), isActive: nil))
    }

    nonisolated public func accessibilityQuickAction<Style: AccessibilityQuickActionStyle, Content: View>(
        style: Style, isActive: Binding<Bool>, @ViewBuilder content: () -> Content
    ) -> some View {
        return environment(\.[setting: SettingKind<QuickActionSetting>()],
                           QuickActionContent(style: Style._style, content: AnyView(content()), isActive: isActive))
    }
}
