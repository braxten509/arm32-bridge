// Places a shaped glass surface behind a view.
//
// Used by views and containers with glass effects.
// Uses backdrop materials, matched geometry, and view transitions.
//
// Main parts, in order: appearance, shape, container settings, and drawing modifiers.

import CoreGraphics

public struct Glass: Equatable, Sendable {
    enum Kind: Equatable, Sendable { case regular, clear, identity }

    let kind: Kind
    var color: Color?
    var isInteractive = false

    public static var regular: Self { return Self(kind: .regular) }
    public static var clear: Self { return Self(kind: .clear) }
    public static var identity: Self { return Self(kind: .identity) }

    public static func == (first: Self, second: Self) -> Bool {
        return first.kind == second.kind && first.color == second.color && first.isInteractive == second.isInteractive
    }

    public func tint(_ color: Color?) -> Self {
        var glass = self
        glass.color = color
        return glass
    }

    public func interactive(_ isEnabled: Bool = true) -> Self {
        var glass = self
        glass.isInteractive = isEnabled
        return glass
    }
}

public struct DefaultGlassEffectShape: Shape {
    nonisolated public init() {}
    nonisolated public static var role: ShapeRole { return .fill }
    nonisolated public var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }

    nonisolated public func path(in rect: CGRect) -> Path { return Capsule().path(in: rect) }

    nonisolated public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize {
        return proposal.replacingUnspecifiedDimensions()
    }
}

public struct GlassEffectTransition: Sendable {
    enum Kind: Sendable { case matchedGeometry, materialize, identity }

    let kind: Kind

    public static var matchedGeometry: Self { return Self(kind: .matchedGeometry) }
    public static var materialize: Self { return Self(kind: .materialize) }
    public static var identity: Self { return Self(kind: .identity) }
}



@MainActor @preconcurrency
public struct GlassEffectContainer<Content: View>: View {
    private let spacing: CGFloat?
    private let content: Content

    public init(spacing: CGFloat? = nil, @ViewBuilder content: () -> Content) {
        self.spacing = spacing
        self.content = content()
    }

    public var body: some View {
        return content.modifier(GlassContainerModifier(spacing: spacing))
    }
}

private struct GlassSurface<Outline: Shape>: ViewModifier {
    let glass: Glass
    let outline: Outline

    @Environment(\.[setting: SettingKind<GlassRegistryKey>()]) private var anchoredRegistry
    @Environment(\.[setting: SettingKind<GlassUnionKey>()]) private var union
    @GestureState private var isPressed = false

    @ViewBuilder
    func body(content: Content) -> some View {
        if glass.kind == .identity {
            content
        } else if glass.isInteractive {
            surface(content)
                .simultaneousGesture(
                    DragGesture(minimumDistance: 0).updating($isPressed) { _, pressed, _ in pressed = true })
        } else {
            surface(content)
        }
    }

    @ViewBuilder private func surface(_ content: Content) -> some View {
        if let anchoredRegistry {
            content.modifier(
                GlassPlacement(glass: glass, outline: outline, registry: anchoredRegistry, union: union,
                               isPressed: isPressed))
        } else {
            content.background {
                outline.fill(glass.kind == .clear ? Material.ultraThin : Material.thin)
                    .overlay {
                        if let tint = glass.color { outline.fill(tint.opacity(0.35)) }
                        if isPressed { outline.fill(Color.white.opacity(0.22)) }
                    }
                    .overlay {
                        outline.strokeBorderForGlass(
                            LinearGradient(
                                colors: [.white.opacity(0.48), .white.opacity(0.12), .white.opacity(0.28)],
                                startPoint: .top, endPoint: .bottom))
                    }
                    .allowsHitTesting(false)
            }
        }
    }
}

private extension Shape {
    nonisolated func strokeBorderForGlass<Paint: ShapeStyle>(_ paint: Paint) -> some View {
        return _ShapeView(shape: _StrokedShape(shape: self, style: StrokeStyle(lineWidth: 1)), style: paint)
            .clipShape(self)
    }
}

private struct GlassIdentity: ViewModifier {
    let id: AnyHashable?
    let namespace: Namespace.ID

    @ViewBuilder
    func body(content: Content) -> some View {
        if let id {
            content.matchedGeometryEffect(id: id, in: namespace)
        } else {
            content
        }
    }
}

extension View {
    nonisolated public func glassEffect(
        _ glass: Glass = .regular, in shape: some Shape = DefaultGlassEffectShape()
    ) -> some View {
        return modifier(GlassSurface(glass: glass, outline: shape))
    }

    nonisolated public func glassEffectID<ID: Hashable & Sendable>(
        _ id: ID?, in namespace: Namespace.ID
    ) -> some View {
        return modifier(GlassIdentity(id: id.map { AnyHashable($0) }, namespace: namespace))
    }

    @MainActor @preconcurrency
    public func glassEffectUnion<ID: Hashable>(id: ID?, namespace: Namespace.ID) -> some View {
        let key = id.map { GlassUnionID(namespace: namespace, value: AnyHashable($0)) }
        return environment(\.[setting: SettingKind<GlassUnionKey>()], key)
    }

    @MainActor @preconcurrency
    public func glassEffectTransition(_ transition: GlassEffectTransition) -> some View {
        let animation: AnyTransition
        switch transition.kind {
        case .matchedGeometry: animation = .opacity
        case .materialize: animation = .scale(scale: 0.9).combined(with: .opacity)
        case .identity: animation = .identity
        }
        return self.transition(animation)
    }
}
