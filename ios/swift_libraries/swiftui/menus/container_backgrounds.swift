// Passes background views to the navigation container that owns their space.
//
// Used by navigation pages and split views.
// Uses preferences so the background can also cover the page's safe area.
//
// Main parts, in order: placements, background values, and page drawing.

public struct ContainerBackgroundPlacement: Hashable, Sendable {
    private let kind: Int
    public static let navigation = Self(kind: 0)
    public static let navigationSplitView = Self(kind: 1)
    /// The background of a widget, which WidgetKit names `.widget`.
    public static var _gamebridgeWidget: Self { return Self(kind: 2) }
    /// The background of an entity's card, which _AppIntents_SwiftUI names `.cardSnippet`.
    public static var _gamebridgeCardSnippet: Self { return Self(kind: 3) }

    private init(kind: Int) { self.kind = kind }

    /// A place of a kit beside SwiftUI; `number` is 4 or more and its own.
    @_spi(Kits) public init(number: Int) { kind = number }
}

@usableFromInline
internal struct ContainerBackgroundTraitKey: _ViewTraitKey {
    @usableFromInline internal static var defaultValue: AnyView? { return nil }
}

struct NavigationBackgroundKey: PreferenceKey {
    static let defaultValue: [ContainerBackgroundPlacement: AnyView] = [:]

    static func reduce(value: inout Value, nextValue: () -> Value) {
        value.merge(nextValue(), uniquingKeysWith: { first, _ in first })
    }
}

extension View {
    nonisolated public func containerBackground<Style: ShapeStyle>(
        _ style: Style, for container: ContainerBackgroundPlacement
    ) -> some View {
        return containerBackground(for: container) { Rectangle().fill(style) }
    }

    nonisolated public func containerBackground<Content: View>(
        for container: ContainerBackgroundPlacement, alignment: Alignment = .center,
        @ViewBuilder content: () -> Content
    ) -> some View {
        let background = AnyView(content().frame(maxWidth: .infinity, maxHeight: .infinity, alignment: alignment))
        return preference(key: NavigationBackgroundKey.self, value: [container: background])
            ._trait(ContainerBackgroundTraitKey.self, background)
    }

    nonisolated func navigationContainerBackground(inSplit: Bool) -> some View {
        return backgroundPreferenceValue(NavigationBackgroundKey.self) { backgrounds in
            if let background = backgrounds[.navigation] ?? (inSplit ? backgrounds[.navigationSplitView] : nil) {
                background.ignoresSafeArea()
            }
        }
    }
}
