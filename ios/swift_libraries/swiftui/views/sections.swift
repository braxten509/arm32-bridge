// Views that belong together, with one above and one below them.
//
// Used by lists, forms, pickers and lazy stacks, which each show sections in their own way; elsewhere the views just
// follow one another.
//
// Main parts, in order: `SectionMark`, by which a holder tells sections apart, `Section`, the ways to make one, and how
// its views are made.

/// What a program says of a whole section, from outside of it.
final class SectionValues {
    private(set) var change: (inout ContainerValues) -> Void = { _ in }

    /// The one that `node` keeps, now with this change.
    static func kept(_ node: Node, _ change: @escaping (inout ContainerValues) -> Void) -> SectionValues {
        let values = node.kept["section values"] as? SectionValues ?? SectionValues()
        node.kept["section values"] = values
        values.change = change
        return values
    }
}

/// One section, for as long as it is there.
final class SectionMark {
    let number: Int
    fileprivate(set) var values: [SectionValues] = []
    /// Whether its content is shown, where a program lets people open and close it.
    fileprivate(set) var isExpanded: Binding<Bool>?

    init(_ number: Int) { self.number = number }

    var containerValues: ContainerValues {
        var all = ContainerValues()
        values.forEach { $0.change(&all) }
        return all
    }
}

enum SectionRole {
    case header
    case content
    case footer
}

struct SectionPlace {
    let mark: SectionMark
    let role: SectionRole
}

public struct Section<Parent, Content, Footer> {
    // In this order and number, as programs put sections together themselves.
    let header: Parent
    let content: Content
    let footer: Footer
    let isExpanded: Binding<Bool>?
}

extension Section {
    @usableFromInline
    internal static func create(
        isExpanded: Binding<Bool>? = nil, content: Content, header: Parent, footer: Footer
    ) -> Section<Parent, Content, Footer> {
        return Section(header: header, content: content, footer: footer, isExpanded: isExpanded)
    }
}

extension Section {
    @export(implementation)
    public init(
        @ViewBuilder content: () -> Content, @ViewBuilder header: () -> Parent, @ViewBuilder footer: () -> Footer
    ) { self = .create(content: content(), header: header(), footer: footer()) }
}

extension Section where Parent == EmptyView {
    @export(implementation)
    public init(@ViewBuilder content: () -> Content, @ViewBuilder footer: () -> Footer) {
        self = .create(content: content(), header: EmptyView(), footer: footer())
    }
}

extension Section where Footer == EmptyView {
    @export(implementation)
    public init(@ViewBuilder content: () -> Content, @ViewBuilder header: () -> Parent) {
        self = .create(content: content(), header: header(), footer: EmptyView())
    }

    @_silgen_name(
        "$s7SwiftUI7SectionVA2A9EmptyViewVRs0_rlE10isExpanded7content6headerACyxq_AEGAA7BindingVySbG_q_yXExyXEtcfC")
    public init(
        isExpanded: Binding<Bool>, @ViewBuilder content: () -> Content, @ViewBuilder header: () -> Parent
    ) { self = .create(isExpanded: isExpanded, content: content(), header: header(), footer: EmptyView()) }
}

extension Section where Parent == EmptyView, Footer == EmptyView {
    @export(implementation)
    public init(@ViewBuilder content: () -> Content) {
        self = .create(content: content(), header: EmptyView(), footer: EmptyView())
    }
}

// The same ways again under the names that older programs know, which ask for views.

extension Section where Parent == EmptyView, Content: View, Footer == EmptyView {
    @usableFromInline
    @_disfavoredOverload
    internal init(@ViewBuilder content: () -> Content) {
        self = .create(content: content(), header: EmptyView(), footer: EmptyView())
    }
}

extension Section where Parent: View, Content: View, Footer == EmptyView {
    @usableFromInline
    @_disfavoredOverload
    internal init(
        isExpanded: Binding<Bool>, @ViewBuilder content: () -> Content, @ViewBuilder header: () -> Parent
    ) { self = .create(isExpanded: isExpanded, content: content(), header: header(), footer: EmptyView()) }

    public init(header: Parent, @ViewBuilder content: () -> Content) {
        self = .create(content: content(), header: header, footer: EmptyView())
    }
}

extension Section where Parent: View, Content: View, Footer: View {
    public init(header: Parent, footer: Footer, @ViewBuilder content: () -> Content) {
        self = .create(content: content(), header: header, footer: footer)
    }
}

extension Section where Parent == EmptyView, Content: View, Footer: View {
    public init(footer: Footer, @ViewBuilder content: () -> Content) {
        self = .create(content: content(), header: EmptyView(), footer: footer)
    }
}

extension Section: View where Parent: View, Content: View, Footer: View {
    public typealias Body = Never

    nonisolated public static func _makeView(
        view: _GraphValue<Section<Parent, Content, Footer>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let section = view.value
        // The actions of a section stand as its last rows, and are not those of a section inside it.
        let actions = inputs.environment[SectionActionsKey.self]
        var inputs = inputs
        if actions != nil { inputs.environment[SectionActionsKey.self] = nil }
        return makeViewListSection(section.header, section.footer, inputs, isExpanded: section.isExpanded) {
            let content = listed(section.content, SectionRole.content, $0)
            guard let actions else { return content }
            return .joined([content, listed(actions, "actions", $0)])
        }
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? { return nil }
}

func makeViewListSection<Header: View, Footer: View>(
    _ header: Header, _ footer: Footer, _ inputs: _ViewInputs, isExpanded: Binding<Bool>? = nil,
    content: (_ViewInputs) -> _ViewOutputs
) -> _ViewOutputs {
    let mark = inputs.node.kept["mark"] as? SectionMark ?? SectionMark(inputs.node.number)
    inputs.node.kept["mark"] = mark
    (mark.values, mark.isExpanded) = (inputs.around.sectionValues, isExpanded)
    var inside = inputs
    inside.around.sectionValues = []
    func part(_ made: _ViewOutputs, _ role: SectionRole) -> _ViewOutputs {
        let place = SectionPlace(mark: mark, role: role)
        return _ViewOutputs(entries: { made.entries().placed(in: place) }, preferences: made.preferences)
    }
    let first = part(listed(header, SectionRole.header, inside), .header).changing {
        $0.saying(IsSectionHeaderTraitKey.self)
    }
    let middle = part(content(inside), .content).changing { $0.saying(IsSectionedTraitKey.self) }
    let last = part(listed(footer, SectionRole.footer, inside), .footer).changing {
        $0.saying(IsSectionFooterTraitKey.self)
    }
    return .joined([first, middle, last])
}

extension Section: ListShaped { static var isList: Bool { return true } }

extension Item {
    fileprivate func saying<Key: _ViewTraitKey>(_ key: Key.Type) -> Item where Key.Value == Bool {
        var changed = self
        changed.traits[ObjectIdentifier(key)] = Kept(value: true)
        return changed
    }
}

@usableFromInline
package struct IsSectionedTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Bool { return false }
}

@usableFromInline
package struct IsSectionHeaderTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Bool { return false }
}

@usableFromInline
package struct IsSectionFooterTraitKey: _ViewTraitKey {
    @inlinable
    package static var defaultValue: Bool { return false }
}

@usableFromInline
internal struct UseCompactSectionSpacingTraitKey: _ViewTraitKey {
    @inlinable
    internal static var defaultValue: Bool { return false }
}

/// Whether the parts of an outline are open.
@usableFromInline
internal enum ExpansionState: CustomStringConvertible {
    case expanded
    case collapsed
    case unspecified

    @usableFromInline
    internal var description: String {
        switch self {
        case .expanded: return "expanded"
        case .collapsed: return "collapsed"
        case .unspecified: return "unspecified"
        }
    }
}

extension Section where Parent == Text, Content: View, Footer == EmptyView {
    public init(_ titleKey: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self = .create(content: content(), header: Text(titleKey), footer: EmptyView())
    }
    @_disfavoredOverload
    public init<Title: StringProtocol>(_ title: Title, @ViewBuilder content: () -> Content) {
        self = .create(content: content(), header: Text(title), footer: EmptyView())
    }
    public init(_ titleKey: LocalizedStringKey, isExpanded: Binding<Bool>, @ViewBuilder content: () -> Content) {
        self = .create(isExpanded: isExpanded, content: content(), header: Text(titleKey), footer: EmptyView())
    }
    @_disfavoredOverload
    public init<Title: StringProtocol>(
        _ title: Title, isExpanded: Binding<Bool>, @ViewBuilder content: () -> Content
    ) { self = .create(isExpanded: isExpanded, content: content(), header: Text(title), footer: EmptyView()) }
}

private struct SectionActionsKey: EnvironmentKey { static let defaultValue: AnyView? = nil }

extension View {
    nonisolated public func sectionActions<Actions: View>(@ViewBuilder content: () -> Actions) -> some View {
        return environment(\.[setting: SettingKind<SectionActionsKey>()], AnyView(content()))
    }
}
