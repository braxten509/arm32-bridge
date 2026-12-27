// Describes the items that a toolbar will show.
//
// Used by toolbar builders and navigation pages.
// Uses the view tree to make bar contents alongside the page.
//
// Main parts, in order: toolbar records, content protocols, individual items, groups, and menus.

public struct _ToolbarInputs {
    var environment: EnvironmentValues
}

public struct _ToolbarOutputs {
    var items: [NavigationToolbarItem]
}

public struct _ToolbarItemList {
    var items: [NavigationToolbarItem] = []
}

enum NavigationToolbarKind {
    case view(AnyView, separate: Bool)
    case spacer(SpacerSizing)
    case titleMenu(AnyView)
    case overflow(AnyView)
    case system(ToolbarDefaultItemKind)
}

struct NavigationToolbarItem {
    let placement: ToolbarItemPlacement
    let kind: NavigationToolbarKind
    var identity: String? = nil
    var shown = true
    var margins = true
    var priority = ToolbarItemVisibilityPriority.automatic
    var customization = ToolbarCustomizationBehavior.default
    var background = Visibility.automatic
    var axis = ToolbarItemAxisBehavior.automatic
    var transitionSource: MatchedPlaceKey?
}

@preconcurrency @MainActor
public protocol ToolbarContent {
    associatedtype Body: ToolbarContent = Never
    @ToolbarContentBuilder var body: Body { get }
    nonisolated static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs
    nonisolated static func _makeContent(
        content: _GraphValue<Self>, inputs: _GraphInputs, resolved: inout _ToolbarItemList
    )
}

public protocol CustomizableToolbarContent: ToolbarContent where Body: CustomizableToolbarContent {}

extension ToolbarContent {
    nonisolated public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        return onMain {
            let made = content.value.body
            return Body._makeToolbar(content: _GraphValue(made), inputs: inputs)
        }
    }

    nonisolated public static func _makeContent(
        content: _GraphValue<Self>, inputs: _GraphInputs, resolved: inout _ToolbarItemList
    ) {
        resolved.items += _makeToolbar(content: content, inputs: _ToolbarInputs(environment: inputs.environment)).items
    }
}

extension ToolbarContent where Body == Never {
    public var body: Never { return fatalError("A toolbar leaf has no body") }
}

extension Never: ToolbarContent, CustomizableToolbarContent {
    nonisolated public static func _makeToolbar(
        content: _GraphValue<Never>, inputs: _ToolbarInputs
    ) -> _ToolbarOutputs {
        switch content.value {}
    }
}

extension EmptyView: ToolbarContent {
    nonisolated public static func _makeToolbar(
        content: _GraphValue<EmptyView>, inputs: _ToolbarInputs
    ) -> _ToolbarOutputs { return _ToolbarOutputs(items: []) }
}

nonisolated public struct ToolbarItem<ID, Content: View>: ToolbarContent {
    public typealias Body = Never
    private let identity: ID
    private let placement: ToolbarItemPlacement
    private let visible: Bool
    private let content: Content

    private init(identity: ID, placement: ToolbarItemPlacement, visible: Bool, content: Content) {
        self.identity = identity
        self.placement = placement
        self.visible = visible
        self.content = content
    }

    public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        let item = content.value
        return _ToolbarOutputs(items: [
            NavigationToolbarItem(placement: item.placement, kind: .view(AnyView(item.content), separate: false),
                                  identity: item.identity as? String, shown: item.visible)
        ])
    }

    public static func _makeContent(
        content: _GraphValue<Self>, inputs: _GraphInputs, resolved: inout _ToolbarItemList
    ) {
        resolved.items += _makeToolbar(content: content, inputs: .init(environment: inputs.environment)).items
    }
}

extension ToolbarItem: Identifiable where ID: Hashable {
    nonisolated public var id: ID { return identity }
}

extension ToolbarItem where ID == Void {
    nonisolated public init(placement: ToolbarItemPlacement = .automatic, @ViewBuilder content: () -> Content) {
        self.init(identity: (), placement: placement, visible: true, content: content())
    }
}

extension ToolbarItem: CustomizableToolbarContent where ID == String {
    nonisolated public init(
        id: String, placement: ToolbarItemPlacement = .automatic, showsByDefault: Bool,
        @ViewBuilder content: () -> Content
    ) {
        self.init(identity: id, placement: placement, visible: showsByDefault, content: content())
    }

    nonisolated public init(
        id: String, placement: ToolbarItemPlacement = .automatic, @ViewBuilder content: () -> Content
    ) {
        self.init(id: id, placement: placement, showsByDefault: true, content: content)
    }
}

nonisolated public struct ToolbarItemGroup<Content: View>: ToolbarContent {
    public typealias Body = Never
    private let placement: ToolbarItemPlacement
    private let content: Content

    public init(placement: ToolbarItemPlacement = .automatic, @ViewBuilder content: () -> Content) {
        self.placement = placement
        self.content = content()
    }

    public init<Items: View, Label: View>(
        placement: ToolbarItemPlacement = .automatic, @ViewBuilder content: () -> Items,
        @ViewBuilder label: () -> Label
    ) where Content == LabeledToolbarItemGroupContent<Items, Label> {
        self.placement = placement
        self.content = LabeledToolbarItemGroupContent(content: content(), label: label())
    }

    public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        let group = content.value
        return _ToolbarOutputs(items: [
            NavigationToolbarItem(placement: group.placement, kind: .view(AnyView(group.content), separate: true))
        ])
    }

    public static func _makeContent(
        content: _GraphValue<Self>, inputs: _GraphInputs, resolved: inout _ToolbarItemList
    ) {
        resolved.items += _makeToolbar(content: content, inputs: .init(environment: inputs.environment)).items
    }
}

nonisolated public struct LabeledToolbarItemGroupContent<Content: View, Label: View>: View {
    let content: Content
    let label: Label
    public var body: some View { return content }
}

nonisolated public struct ToolbarSpacer: ToolbarContent, CustomizableToolbarContent {
    public typealias Body = Never
    private let sizing: SpacerSizing
    private let placement: ToolbarItemPlacement

    public init(_ sizing: SpacerSizing = .flexible, placement: ToolbarItemPlacement = .automatic) {
        self.sizing = sizing
        self.placement = placement
    }

    public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        let spacer = content.value
        return _ToolbarOutputs(
            items: [NavigationToolbarItem(placement: spacer.placement, kind: .spacer(spacer.sizing))]
        )
    }
}

nonisolated public struct ToolbarTitleMenu<Content: View>: ToolbarContent, CustomizableToolbarContent {
    public typealias Body = Never
    private let content: Content

    public init() where Content == EmptyView { self.content = EmptyView() }
    public init(@ViewBuilder content: () -> Content) { self.content = content() }

    public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        return _ToolbarOutputs(items: [
            NavigationToolbarItem(placement: .principal, kind: .titleMenu(AnyView(content.value.content)))
        ])
    }
}

nonisolated public struct ToolbarOverflowMenu<Content: View>: ToolbarContent, CustomizableToolbarContent {
    public typealias Body = Never
    private let content: Content

    public init(@ViewBuilder content: () -> Content) { self.content = content() }

    public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        return _ToolbarOutputs(items: [
            NavigationToolbarItem(placement: .topBarTrailing, kind: .overflow(AnyView(content.value.content)))
        ])
    }
}

nonisolated public struct DefaultToolbarItem: ToolbarContent {
    private let kind: ToolbarDefaultItemKind
    private let placement: ToolbarItemPlacement

    public init(kind: ToolbarDefaultItemKind, placement: ToolbarItemPlacement = .automatic) {
        self.kind = kind
        self.placement = placement
    }

    public var body: some ToolbarContent { return DefaultToolbarEntry(kind: kind, placement: placement) }
}

private nonisolated struct DefaultToolbarEntry: ToolbarContent {
    typealias Body = Never
    let kind: ToolbarDefaultItemKind
    let placement: ToolbarItemPlacement
    static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        let item = content.value
        return _ToolbarOutputs(items: [NavigationToolbarItem(placement: item.placement, kind: .system(item.kind))])
    }
}

nonisolated public struct ToolbarCommands: Commands {
    public init() {}
    public var body: some Commands { return EmptyCommands() }
}
