// Sets the appearance and behavior of lists and their rows.
//
// Used by list views and by programs that style a list.
// Uses environment values and row traits.
//
// Main parts, in order: row settings, section settings, and row modifiers.

import CoreGraphics

struct MinimumListRowHeight: EnvironmentKey { static let defaultValue: CGFloat = 44 }
struct MinimumListHeaderHeight: EnvironmentKey { static let defaultValue: CGFloat? = nil }
struct PlainListSectionSpacing: EnvironmentKey { static let defaultValue: CGFloat? = nil }
struct ListRowSpacingKey: EnvironmentKey { static let defaultValue: CGFloat? = nil }
struct ListSectionIndexVisibility: EnvironmentKey { static let defaultValue = Visibility.automatic }

extension EnvironmentValues {
    public var defaultMinListRowHeight: CGFloat {
        get { self[MinimumListRowHeight.self] }
        set { self[MinimumListRowHeight.self] = newValue }
    }

    public var defaultMinListHeaderHeight: CGFloat? {
        get { self[MinimumListHeaderHeight.self] }
        set { self[MinimumListHeaderHeight.self] = newValue }
    }

    public var _plainListSectionSpacing: CGFloat? {
        get { self[PlainListSectionSpacing.self] }
        set { self[PlainListSectionSpacing.self] = newValue }
    }

    public var listRowSpacing: CGFloat? {
        get { self[ListRowSpacingKey.self] }
        set { self[ListRowSpacingKey.self] = newValue }
    }

    public var listSectionSpacing: ListSectionSpacing? {
        get { self[ListSectionSpacingKey.self] }
        set { self[ListSectionSpacingKey.self] = newValue }
    }
}

public struct ListItemTint: Sendable {
    let color: Color?
    let isPreferred: Bool

    public static func fixed(_ tint: Color) -> Self { Self(color: tint, isPreferred: false) }
    public static func preferred(_ tint: Color) -> Self { Self(color: tint, isPreferred: true) }
    public static let monochrome = Self(color: nil, isPreferred: false)
}

public struct ListSectionSpacing: Sendable {
    let length: CGFloat?
    public static let `default` = Self(length: nil)
    public static let compact = Self(length: 8)
    public static func custom(_ spacing: CGFloat) -> Self { Self(length: max(spacing, 0)) }
}

struct ListSectionSpacingKey: EnvironmentKey { static let defaultValue: ListSectionSpacing? = nil }

@usableFromInline
struct ListSectionSpacingTraitKey: _ViewTraitKey {
    @usableFromInline static var defaultValue: ListSectionSpacing? { nil }
}

@usableFromInline
struct ListRowInsetsTraitKey: _ViewTraitKey {
    @usableFromInline static var defaultValue: EdgeInsets? { nil }
}

struct PartialListRowInsets: _ViewTraitKey {
    static let defaultValue: [Edge: CGFloat] = [:]
}

@usableFromInline
struct ListRowBackgroundTraitKey: _ViewTraitKey {
    @usableFromInline static var defaultValue: AnyView? { nil }
}

@usableFromInline
struct ClipsListRowBackgroundTraitKey: _ViewTraitKey {
    @usableFromInline static var defaultValue: Bool { true }
}

@usableFromInline
struct ListRowBackgroundHighlightTraitKey: _ViewTraitKey {
    @usableFromInline static var defaultValue: Bool { true }
}

@usableFromInline
struct ListItemTintTraitKey: _ViewTraitKey {
    @usableFromInline static var defaultValue: ListItemTint? { nil }
}

@usableFromInline
struct ListItemReuseIdentifierTrait: _ViewTraitKey {
    @usableFromInline static var defaultValue: String { "ListCell" }
}

@usableFromInline
struct ShouldExpandAllTraitKey: _ViewTraitKey {
    @usableFromInline static var defaultValue: Bool { false }
}

@usableFromInline
struct TypeSelectEquivalentKey: _ViewTraitKey {
    @usableFromInline static var defaultValue: Text? { nil }
}

@usableFromInline
enum SectionIndexLabel {
    case text(Text)
    case image(Image)

    var view: AnyView {
        switch self {
        case let .text(text): return AnyView(text)
        case let .image(image): return AnyView(image)
        }
    }
}

@usableFromInline
struct SectionIndexLabelKey: _ViewTraitKey {
    @usableFromInline static var defaultValue: SectionIndexLabel? { nil }
}

struct ListSeparators {
    let edges: VerticalEdge.Set
    let visibility: Visibility?
    let tint: Color?
}

struct RowSeparators: _ViewTraitKey { static let defaultValue: [ListSeparators] = [] }
struct SectionSeparators: _ViewTraitKey { static let defaultValue: [ListSeparators] = [] }

private nonisolated struct SeparatorModifier<Key: _ViewTraitKey>: ViewModifier where Key.Value == [ListSeparators] {
    let separator: ListSeparators
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return body(_Graph(), inputs).changing { item in
            var changed = item
            changed.traits[ObjectIdentifier(Key.self)] = Kept(value: item.trait(Key.self) + [modifier.value.separator])
            return changed
        }
    }
}

extension View {
    nonisolated public func listRowInsets(_ insets: EdgeInsets?) -> some View {
        return _trait(ListRowInsetsTraitKey.self, insets)
    }

    nonisolated public func listRowInsets(_ edges: Edge.Set = .all, _ length: CGFloat?) -> some View {
        let values = length.map { amount in
            Dictionary(uniqueKeysWithValues: Edge.allCases.filter { edges.contains(Edge.Set($0)) }.map { ($0, amount) })
        } ?? [:]
        return _trait(PartialListRowInsets.self, values)
    }

    nonisolated public func listRowBackground<Background: View>(_ view: Background?) -> some View {
        return _trait(ListRowBackgroundTraitKey.self, view.map(AnyView.init))
    }

    nonisolated public func listRowSpacing(_ spacing: CGFloat?) -> some View {
        return environment(\.listRowSpacing, spacing)
    }

    nonisolated public func listSectionSpacing(_ spacing: ListSectionSpacing) -> some View {
        return _trait(ListSectionSpacingTraitKey.self, spacing).environment(\.listSectionSpacing, spacing)
    }

    nonisolated public func listSectionSpacing(_ spacing: CGFloat) -> some View {
        return listSectionSpacing(.custom(spacing))
    }

    nonisolated public func listSectionIndexVisibility(_ visibility: Visibility) -> some View {
        return environment(\.[setting: SettingKind<ListSectionIndexVisibility>()], visibility)
    }

    nonisolated public func sectionIndexLabel(_ label: Text?) -> some View {
        let index = label.map(SectionIndexLabel.text)
        return _trait(SectionIndexLabelKey.self, index).containerValue(\.listSectionIndexLabel, index)
    }

    nonisolated public func sectionIndexLabel<Title: StringProtocol>(_ label: Title?) -> some View {
        return sectionIndexLabel(label.map { Text($0) })
    }

    nonisolated public func listRowSeparator(_ visibility: Visibility, edges: VerticalEdge.Set = .all) -> some View {
        return modifier(SeparatorModifier<RowSeparators>(
            separator: ListSeparators(edges: edges, visibility: visibility, tint: nil)))
    }

    nonisolated public func listRowSeparatorTint(_ color: Color?, edges: VerticalEdge.Set = .all) -> some View {
        return modifier(SeparatorModifier<RowSeparators>(
            separator: ListSeparators(edges: edges, visibility: nil, tint: color)))
    }

    nonisolated public func listSectionSeparator(
        _ visibility: Visibility, edges: VerticalEdge.Set = .all
    ) -> some View {
        return modifier(SeparatorModifier<SectionSeparators>(
            separator: ListSeparators(edges: edges, visibility: visibility, tint: nil)))
    }

    nonisolated public func listSectionSeparatorTint(_ color: Color?, edges: VerticalEdge.Set = .all) -> some View {
        return modifier(SeparatorModifier<SectionSeparators>(
            separator: ListSeparators(edges: edges, visibility: nil, tint: color)))
    }

    nonisolated public func listItemTint(_ tint: ListItemTint?) -> some View {
        return _trait(ListItemTintTraitKey.self, tint)
    }

    nonisolated public func listItemTint(_ tint: Color?) -> some View {
        return listItemTint(tint.map(ListItemTint.fixed))
    }

    nonisolated public func deleteDisabled(_ isDisabled: Bool) -> some View {
        return _trait(IsDeleteDisabledTraitKey.self, isDisabled)
    }

    nonisolated public func moveDisabled(_ isDisabled: Bool) -> some View {
        return _trait(IsMoveDisabledTraitKey.self, isDisabled)
    }

    nonisolated public func selectionDisabled(_ isDisabled: Bool = true) -> some View {
        return _trait(IsSelectionEnabledTraitKey.self, !isDisabled)
    }
}
