// The ways to come and go that SwiftUI brings along.
//
// Used by programs, by name or through `AnyTransition`. Uses the effects of `geometry_effects.swift`.
//
// Main parts, in order: none and fading, moving, stretching, those made of two, and any modifier's.

import CoreGraphics

nonisolated public struct IdentityTransition: Transition {
    nonisolated public init() {}
    nonisolated public func body(content: Content, phase: TransitionPhase) -> Content { return content }
    public static let properties = TransitionProperties(hasMotion: false)
    nonisolated public func _makeContentTransition(transition: inout _Transition_ContentTransition) {}
}

nonisolated public struct OpacityTransition: Transition {
    nonisolated public init() {}
    nonisolated public func body(content: Content, phase: TransitionPhase) -> some View {
        return content.modifier(_OpacityEffect(opacity: phase.isIdentity ? 1 : 0))
    }
    public static let properties = TransitionProperties(hasMotion: false)
    nonisolated public func _makeContentTransition(transition: inout _Transition_ContentTransition) {}
}

nonisolated public struct OffsetTransition: Transition {
    public var offset: CGSize
    nonisolated public init(_ offset: CGSize) { self.offset = offset }
    nonisolated public func body(content: Content, phase: TransitionPhase) -> some View {
        return content.modifier(_OffsetEffect(offset: phase.isIdentity ? .zero : offset))
    }
    nonisolated public func _makeContentTransition(transition: inout _Transition_ContentTransition) {}
}

/// The old view blurs and shrinks away while the new one comes out of the same blur.
nonisolated public struct BlurReplaceTransition: Transition {
    public struct Configuration: Equatable, Sendable {
        fileprivate let growsBothWays: Bool
        /// The new one grows from below, the old one shrinks back.
        public static let downUp = Configuration(growsBothWays: false)
        /// The new one grows from below, the old one grows on.
        public static let upUp = Configuration(growsBothWays: true)
    }

    public var configuration: Configuration
    nonisolated public init(configuration: Configuration) { self.configuration = configuration }
    nonisolated public func _makeContentTransition(transition: inout _Transition_ContentTransition) {}
    nonisolated public func body(content: Content, phase: TransitionPhase) -> some View {
        let isLarge = configuration.growsBothWays && phase == .didDisappear
        return
            content
            .modifier(_ScaleEffect(scale: phase.isIdentity ? CGSize(width: 1, height: 1) : Self.scale(isLarge)))
            .modifier(_BlurEffect(radius: phase.isIdentity ? 0 : 10, opaque: false))
            .modifier(_OpacityEffect(opacity: phase.isIdentity ? 1 : 0))
    }
    nonisolated private static func scale(_ isLarge: Bool) -> CGSize {
        return isLarge ? CGSize(width: 1.2, height: 1.2) : CGSize(width: 0.8, height: 0.8)
    }
}

extension Transition where Self == BlurReplaceTransition {
    @export(implementation)
    public static func blurReplace(_ configuration: BlurReplaceTransition.Configuration = .downUp) -> Self {
        return .init(configuration: configuration)
    }
    @export(implementation)
    public static var blurReplace: Self { return .init(configuration: .downUp) }
}

/// Moves a view by parts of its own size.
struct OwnSizeOffset: GeometryEffect {
    var parts: UnitPoint
    typealias Body = Never
    nonisolated init(_ parts: UnitPoint) { self.parts = parts }
    nonisolated func effectValue(size: CGSize) -> ProjectionTransform {
        return ProjectionTransform(CGAffineTransform(moving: parts.x * size.width, parts.y * size.height))
    }
    nonisolated var animatableData: UnitPoint.AnimatableData {
        get { return parts.animatableData }
        set { parts.animatableData = newValue }
    }

    /// Just past `edge` of its own place.
    nonisolated static func past(_ edge: Edge, _ isPast: Bool) -> OwnSizeOffset {
        guard isPast else { return OwnSizeOffset(.zero) }
        switch edge {
        case .top: return OwnSizeOffset(UnitPoint(x: 0, y: -1))
        case .bottom: return OwnSizeOffset(UnitPoint(x: 0, y: 1))
        case .leading: return OwnSizeOffset(UnitPoint(x: -1, y: 0))
        case .trailing: return OwnSizeOffset(UnitPoint(x: 1, y: 0))
        }
    }
}

extension Edge {
    var opposite: Edge {
        switch self {
        case .top: return .bottom
        case .bottom: return .top
        case .leading: return .trailing
        case .trailing: return .leading
        }
    }
}

nonisolated public struct MoveTransition: Transition {
    public var edge: Edge
    nonisolated public init(edge: Edge) { self.edge = edge }
    nonisolated public func body(content: Content, phase: TransitionPhase) -> some View {
        return content.modifier(OwnSizeOffset.past(edge, !phase.isIdentity))
    }
    nonisolated public func _makeContentTransition(transition: inout _Transition_ContentTransition) {}
}

/// In from the leading side, out at the trailing one.
nonisolated public struct SlideTransition: Transition {
    nonisolated public init() {}
    nonisolated public func body(content: Content, phase: TransitionPhase) -> some View {
        return content.modifier(OwnSizeOffset(UnitPoint(x: CGFloat(phase.value), y: 0)))
    }
}

nonisolated public struct PushTransition: Transition {
    public var edge: Edge
    nonisolated public init(edge: Edge) { self.edge = edge }
    nonisolated public func body(content: Content, phase: TransitionPhase) -> some View {
        let side = phase == .didDisappear ? edge.opposite : edge
        return content.modifier(OwnSizeOffset.past(side, !phase.isIdentity))
            .modifier(_OpacityEffect(opacity: phase.isIdentity ? 1 : 0))
    }
    nonisolated public func _makeContentTransition(transition: inout _Transition_ContentTransition) {}
}

nonisolated public struct ScaleTransition: Transition {
    public var scale: Double
    public var anchor: UnitPoint
    nonisolated public init(_ scale: Double, anchor: UnitPoint = .center) {
        self.scale = scale
        self.anchor = anchor
    }
    nonisolated public func body(content: Content, phase: TransitionPhase) -> some View {
        let scale = phase.isIdentity ? 1 : CGFloat(scale)
        return content.modifier(_ScaleEffect(scale: CGSize(width: scale, height: scale), anchor: anchor))
    }
    nonisolated public func _makeContentTransition(transition: inout _Transition_ContentTransition) {}
}

nonisolated public struct AsymmetricTransition<Insertion: Transition, Removal: Transition>: Transition {
    public var insertion: Insertion
    public var removal: Removal
    nonisolated public init(insertion: Insertion, removal: Removal) {
        self.insertion = insertion
        self.removal = removal
    }
    nonisolated public func body(content: Content, phase: TransitionPhase) -> some View {
        let inside = insertion.apply(content: content, phase: phase == .willAppear ? phase : .identity)
        return removal.apply(content: inside, phase: phase == .didDisappear ? phase : .identity)
    }
    public static var properties: TransitionProperties {
        return TransitionProperties(hasMotion: Insertion.properties.hasMotion || Removal.properties.hasMotion)
    }
    nonisolated public func _makeContentTransition(transition: inout _Transition_ContentTransition) {}
}

/// Goes from one form of a program's modifier to another.
struct ModifierTransition<Changer: ViewModifier>: Transition {
    let active: Changer
    let identity: Changer
    func body(content: Content, phase: TransitionPhase) -> some View {
        return content.modifier(phase.isIdentity ? identity : active)
    }
}

extension Transition where Self == IdentityTransition {
    @export(implementation)
    nonisolated public static var identity: IdentityTransition { return Self() }
}

extension Transition where Self == OpacityTransition {
    @export(implementation)
    public static var opacity: OpacityTransition { return Self() }
}

extension Transition where Self == OffsetTransition {
    @export(implementation)
    public static func offset(_ offset: CGSize) -> Self { return Self(offset) }
    @export(implementation)
    public static func offset(x: CGFloat = 0, y: CGFloat = 0) -> Self { return Self(CGSize(width: x, height: y)) }
}

extension Transition where Self == MoveTransition {
    @export(implementation)
    public static func move(edge: Edge) -> Self { return Self(edge: edge) }
}

extension Transition where Self == SlideTransition {
    @export(implementation)
    public static var slide: SlideTransition { return Self() }
}

extension Transition where Self == PushTransition {
    @export(implementation)
    public static func push(from edge: Edge) -> Self { return Self(edge: edge) }
}

extension Transition where Self == ScaleTransition {
    @export(implementation)
    public static var scale: ScaleTransition { return Self(1e-5) }
    @export(implementation)
    public static func scale(_ scale: Double, anchor: UnitPoint = .center) -> Self {
        return Self(scale, anchor: anchor)
    }
}
