// Carries the label, badge, and rules for a tab to its container.
//
// Used by tab views and tab content modifiers.
// Uses view traits so wrappers preserve a tab's settings.
//
// Main parts, in order: tab traits, labeled content, and label modifiers.

import Foundation
import UIKit

struct TabMetadata {
    var title: Text?
    var image: Image?
    var badge: Text?
    var role: TabRole?
    var content: AnyView?
    var id: String?
    var isHidden = false
    var isDisabled = false
    var placement = TabPlacement.automatic
    var visibility: [AdaptableTabBarPlacement: Visibility] = [:]
    var behavior: [AdaptableTabBarPlacement: TabCustomizationBehavior] = [:]
    var accessibilityLabel: Text?
    var accessibilityHint: Text?
    var accessibilityValue: Text?
    var accessibilityIdentifier: String?
    var accessibilityInputLabels: [Text]?
    var help: Text?
    var section: Text?
    var sectionExpansion = TabSectionExpansion.automatic
    var sectionActions: AnyView?
}

struct TabMetadataKey: _ViewTraitKey { static let defaultValue = TabMetadata() }

nonisolated struct TabPanel<Selection: Hashable, Label: View>: View {
    let content: AnyView
    let selection: Selection?
    let label: Label
    let role: TabRole?
    typealias Body = Never

    static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        let value = view.value
        var metadata = TabMetadata()
        metadata.title = presentationLabelPart(Text.self, in: value.label)
        metadata.image = presentationLabelPart(Image.self, in: value.label)
        if value.role == .search, metadata.title == nil { metadata.title = Text("Search") }
        if value.role == .search, metadata.image == nil { metadata.image = Image(systemName: "magnifyingglass") }
        metadata.content = value.content
        metadata.role = value.role
        var item = Item(size: { _ in .zero }, place: { _, _, _ in })
        item.traits[ObjectIdentifier(TabMetadataKey.self)] = Kept(value: metadata)
        if let selection = value.selection {
            item.traits[ObjectIdentifier(TagValueTraitKey<Selection>.self)] =
                Kept(value: TagValueTraitKey<Selection>.Value.tagged(selection))
        }
        return _ViewOutputs(items: { [item] })
    }
}

nonisolated struct SetTabMetadata: ViewModifier {
    let change: (inout TabMetadata) -> Void
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let change = modifier.value.change
        return body(_Graph(), inputs).changing { part in
            var part = part
            var metadata = part.trait(TabMetadataKey.self)
            change(&metadata)
            part.traits[ObjectIdentifier(TabMetadataKey.self)] = Kept(value: metadata)
            return part
        }
    }
}

extension View {
    nonisolated public func tabItem<Label: View>(@ViewBuilder _ label: () -> Label) -> some View {
        let value = label()
        let title = presentationLabelPart(Text.self, in: value)
        let image = presentationLabelPart(Image.self, in: value)
        return modifier(SetTabMetadata {
            $0.title = title
            $0.image = image
        })
    }

    /// The mark a tab shows; `badge` in `lists/list_badges.swift` sets it together with a row's.
    nonisolated func tabBadge(_ badge: Text?) -> some View {
        return modifier(SetTabMetadata { $0.badge = badge })
    }
}

private nonisolated struct ModifiedTabContent<Content: TabContent>: TabContent {
    let content: Content
    let change: (inout TabMetadata) -> Void
    let transform: (AnyView) -> AnyView
    typealias TabValue = Content.TabValue

    var body: Self { return self }
    var _identifiedView: some View {
        return content._identifiedView.modifier(SetTabMetadata { metadata in
            change(&metadata)
            metadata.content = metadata.content.map(transform)
        })
    }
}

extension TabContent {
    nonisolated func changeTab(_ change: @escaping (inout TabMetadata) -> Void) -> some TabContent<TabValue> {
        return ModifiedTabContent(content: self, change: change, transform: { $0 })
    }

    nonisolated func transformTab(_ transform: @escaping (AnyView) -> AnyView) -> some TabContent<TabValue> {
        return ModifiedTabContent(content: self, change: { _ in }, transform: transform)
    }

    nonisolated public func badge(_ count: Int) -> some TabContent<TabValue> {
        return badge(count == 0 ? nil as Text? : Text(verbatim: String(count)))
    }

    nonisolated public func badge(_ key: LocalizedStringKey) -> some TabContent<TabValue> {
        return badge(Text(key))
    }

    nonisolated public func badge(_ label: Text?) -> some TabContent<TabValue> {
        return changeTab { $0.badge = label }
    }

    nonisolated public func badge<S: StringProtocol>(_ label: S) -> some TabContent<TabValue> {
        return badge(Text(verbatim: String(label)))
    }

    nonisolated public func customizationID(_ id: String) -> some TabContent<TabValue> {
        return changeTab { $0.id = id }
    }

    nonisolated public func customizationBehavior(
        _ behavior: TabCustomizationBehavior, for placements: AdaptableTabBarPlacement...
    ) -> some TabContent<TabValue> {
        return changeTab { tab in
            for placement in placements { tab.behavior[placement] = behavior }
        }
    }

    nonisolated public func defaultVisibility(
        _ visibility: Visibility, for placements: AdaptableTabBarPlacement...
    ) -> some TabContent<TabValue> {
        return changeTab { tab in
            for placement in placements { tab.visibility[placement] = visibility }
        }
    }

    nonisolated public func hidden(_ hidden: Bool = true) -> some TabContent<TabValue> {
        return changeTab { $0.isHidden = hidden }
    }

    nonisolated public func disabled(_ disabled: Bool) -> some TabContent<TabValue> {
        return changeTab { $0.isDisabled = disabled }
    }

    nonisolated public func tabPlacement(_ placement: TabPlacement) -> some TabContent<TabValue> {
        return changeTab { $0.placement = placement }
    }

    nonisolated public func defaultSectionExpansion(_ expansion: TabSectionExpansion) -> some TabContent<TabValue> {
        return changeTab { $0.sectionExpansion = expansion }
    }

    nonisolated public func sectionActions<Content: View>(
        @ViewBuilder content: () -> Content
    ) -> some TabContent<TabValue> {
        let actions = AnyView(content())
        return changeTab { $0.sectionActions = actions }
    }

    nonisolated public func help(_ text: Text) -> some TabContent<TabValue> {
        return changeTab { $0.help = text }
    }

    nonisolated public func help(_ textKey: LocalizedStringKey) -> some TabContent<TabValue> {
        return help(Text(textKey))
    }

    nonisolated public func help(_ textResource: LocalizedStringResource) -> some TabContent<TabValue> {
        return help(Text(verbatim: String(localized: textResource)))
    }

    nonisolated public func help<S: StringProtocol>(_ text: S) -> some TabContent<TabValue> {
        return help(Text(verbatim: String(text)))
    }

    nonisolated public func popover<Content: View>(
        isPresented: Binding<Bool>, attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds),
        arrowEdge: Edge? = nil, @ViewBuilder content: @escaping () -> Content
    ) -> some TabContent<TabValue> {
        return transformTab {
            AnyView($0.popoverCore(
                isPresented: isPresented, attachmentAnchor: attachmentAnchor,
                arrowEdges: arrowEdge.map(Edge.Set.init), isDetachable: false, content: content))
        }
    }

    nonisolated public func popover<Item: Identifiable, Content: View>(
        item: Binding<Item?>, attachmentAnchor: PopoverAttachmentAnchor = .rect(.bounds),
        arrowEdge: Edge? = nil, @ViewBuilder content: @escaping (Item) -> Content
    ) -> some TabContent<TabValue> {
        return transformTab {
            AnyView($0.popoverCore(
                item: item, attachmentAnchor: attachmentAnchor,
                arrowEdges: arrowEdge.map(Edge.Set.init), content: content))
        }
    }
}
