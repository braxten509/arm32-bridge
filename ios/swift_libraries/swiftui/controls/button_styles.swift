// Gives a button its border, size, tint, and pressed appearance.
//
// Used by the built-in primitive button styles.
// Uses shape paths for borders and the shared button press surface.
//
// Main parts, in order: border shapes, button appearance, and built-in styles.

import CoreGraphics
import UIKit

public struct ButtonBorderShape: Equatable, Sendable, InsettableShape {
    private enum Kind: Equatable, Sendable { case automatic, capsule, rounded, circle }
    private let kind: Kind
    private let radius: CGFloat?

    public static let automatic = Self(kind: .automatic, radius: nil)
    public static let capsule = Self(kind: .capsule, radius: nil)
    public static let roundedRectangle = Self(kind: .rounded, radius: nil)
    public static let circle = Self(kind: .circle, radius: nil)

    public static func roundedRectangle(radius: CGFloat) -> Self {
        return Self(kind: .rounded, radius: radius)
    }

    nonisolated public func path(in rect: CGRect) -> Path {
        let shortest = max(0, min(rect.size.width, rect.size.height))
        switch kind {
        case .circle:
            return Path(ellipseIn: CGRect(rect.middle.x - shortest / 2, rect.middle.y - shortest / 2,
                                          shortest, shortest))
        case .capsule:
            return Path(roundedRect: rect, cornerRadius: shortest / 2)
        case .automatic, .rounded:
            return Path(roundedRect: rect, cornerRadius: min(shortest / 2, max(0, radius ?? 8)))
        }
    }

    nonisolated public func inset(by amount: CGFloat) -> some InsettableShape {
        return _Inset(amount: amount)
    }

    @frozen @usableFromInline
    internal struct _Inset: InsettableShape {
        @usableFromInline var amount: CGFloat
        @usableFromInline init(amount: CGFloat) { self.amount = amount }

        @usableFromInline nonisolated func path(in rect: CGRect) -> Path {
            let width = max(0, rect.size.width - amount * 2)
            let height = max(0, rect.size.height - amount * 2)
            return ButtonBorderShape.automatic.path(in: CGRect(rect.left + amount, rect.top + amount, width, height))
        }

        @usableFromInline nonisolated var layoutDirectionBehavior: LayoutDirectionBehavior { return .fixed }

        @usableFromInline var animatableData: CGFloat {
            get { return amount }
            set { amount = newValue }
        }

        @usableFromInline nonisolated func inset(by amount: CGFloat) -> Self {
            return Self(amount: self.amount + amount)
        }
    }
}

private struct ButtonBorderSetting: EnvironmentKey {
    static let defaultValue = ButtonBorderShape.automatic
}

extension EnvironmentValues {
    public var _buttonBorderShape: ButtonBorderShape { return installedButtonBorderShape }
    public var _accessibilityShowButtonShapes: Bool { return accessibilityShowButtonShapes }

    fileprivate var installedButtonBorderShape: ButtonBorderShape {
        get { self[ButtonBorderSetting.self] }
        set { self[ButtonBorderSetting.self] = newValue }
    }
}

extension View {
    nonisolated public func buttonBorderShape(_ shape: ButtonBorderShape) -> some View {
        return environment(\.installedButtonBorderShape, shape)
    }
}

enum ButtonTreatment {
    case automatic, plain, borderless, bordered, prominent, glass, glassProminent, card, link
}

private struct ButtonAppearance: View {
    let configuration: PrimitiveButtonStyleConfiguration
    let treatment: ButtonTreatment
    let tint: Color?
    var fillOpacity: Double? = nil

    @Environment(\._buttonBorderShape) private var border
    @Environment(\.buttonSizing) private var sizing
    @Environment(\.controlSize) private var size
    @Environment(\.isEnabled) private var enabled
    @Environment(\.accessibilityShowButtonShapes) private var outlines

    private var fills: Bool {
        switch treatment {
        case .bordered, .prominent, .glass, .glassProminent, .card: return true
        default: return outlines && treatment == .automatic
        }
    }

    var body: some View {
        PressableControl(action: { configuration.trigger() }) { pressed in
            let prominent = treatment == .prominent || treatment == .glassProminent
            let color = AnyShapeStyle(tint ?? (configuration.role == .destructive ? .red : .accentColor))
            let inherited = configuration.role == .destructive || tint != nil
                ? color : AnyShapeStyle(TintShapeStyle())
            let ink = prominent ? AnyShapeStyle(Color.white) : inherited
            let shape = border == .automatic && (treatment == .glass || treatment == .glassProminent)
                ? ButtonBorderShape.capsule : border
            let styled = configuration.label.foregroundStyle(treatment == .plain
                ? AnyShapeStyle(ForegroundStyle()) : ink)
            if fills {
                styled
                    .padding(.horizontal, size.buttonHeight / 3)
                    .frame(minWidth: shape == .circle ? size.buttonHeight : nil,
                           maxWidth: sizing == .flexible ? .infinity : nil, minHeight: size.buttonHeight)
                    .background {
                        shape.fill(inherited.opacity(fillOpacity ?? (prominent ? 1 : 0.13)))
                    }
                    .opacity(!enabled ? 0.45 : pressed ? 0.65 : 1)
            } else {
                styled
                    .frame(maxWidth: sizing == .flexible ? .infinity : nil)
                    .opacity(!enabled ? 0.45 : pressed ? 0.45 : 1)
            }
        }
    }
}

@frozen public struct LinkShapeStyle: ShapeStyle {
    public init() {}
    public func _apply(to shape: inout _ShapeStyle_Shape) {
        TintShapeStyle()._apply(to: &shape)
    }
}

nonisolated public struct DefaultButtonStyle: PrimitiveButtonStyle {
    nonisolated public init() {}
    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ButtonAppearance(configuration: configuration, treatment: .automatic, tint: nil)
    }
}

extension PrimitiveButtonStyle where Self == DefaultButtonStyle {
    nonisolated public static var automatic: Self { return Self() }
}

nonisolated public struct PlainButtonStyle: PrimitiveButtonStyle {
    nonisolated public init() {}
    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ButtonAppearance(configuration: configuration, treatment: .plain, tint: nil)
    }
}

extension PrimitiveButtonStyle where Self == PlainButtonStyle {
    @MainActor @preconcurrency public static var plain: Self { return Self() }
}

nonisolated public struct BorderlessButtonStyle: PrimitiveButtonStyle {
    nonisolated public init() {}
    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ButtonAppearance(configuration: configuration, treatment: .borderless, tint: nil)
    }
}

extension PrimitiveButtonStyle where Self == BorderlessButtonStyle {
    nonisolated public static var borderless: Self { return Self() }
}

nonisolated public struct BorderedButtonStyle: PrimitiveButtonStyle {
    private let tint: Color?
    nonisolated public init() { tint = nil }
    nonisolated public init(tint: Color) { self.tint = tint }
    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ButtonAppearance(configuration: configuration, treatment: .bordered, tint: tint)
    }
}

extension PrimitiveButtonStyle where Self == BorderedButtonStyle {
    nonisolated public static var bordered: Self { return Self() }
}

nonisolated public struct BorderedProminentButtonStyle: PrimitiveButtonStyle {
    nonisolated public init() {}
    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ButtonAppearance(configuration: configuration, treatment: .prominent, tint: nil)
    }
}

extension PrimitiveButtonStyle where Self == BorderedProminentButtonStyle {
    nonisolated public static var borderedProminent: Self { return Self() }
}

public struct Glass: Equatable, Sendable {
    fileprivate enum Kind: Equatable, Sendable { case regular, clear, identity }
    fileprivate var kind: Kind
    fileprivate var color: Color?
    fileprivate var respondsToTouch = false

    public static var regular: Self { return Self(kind: .regular) }
    public static var clear: Self { return Self(kind: .clear) }
    public static var identity: Self { return Self(kind: .identity) }

    public func tint(_ color: Color?) -> Self {
        var glass = self
        glass.color = color
        return glass
    }

    public func interactive(_ isEnabled: Bool = true) -> Self {
        var glass = self
        glass.respondsToTouch = isEnabled
        return glass
    }
}

nonisolated public struct GlassButtonStyle: PrimitiveButtonStyle {
    private let glass: Glass

    nonisolated public init() { self.init(.regular) }
    nonisolated public init(_ glass: Glass) { self.glass = glass }

    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ButtonAppearance(
            configuration: configuration, treatment: glass.kind == .identity ? .plain : .glass,
            tint: glass.color, fillOpacity: glass.kind == .clear ? 0.06 : nil)
    }
}

extension PrimitiveButtonStyle where Self == GlassButtonStyle {
    nonisolated public static var glass: Self { return Self() }
    nonisolated public static func glass(_ glass: Glass) -> Self { return Self(glass) }
}

nonisolated public struct GlassProminentButtonStyle: PrimitiveButtonStyle {
    nonisolated public init() {}
    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ButtonAppearance(configuration: configuration, treatment: .glassProminent, tint: nil)
    }
}

extension PrimitiveButtonStyle where Self == GlassProminentButtonStyle {
    @MainActor @preconcurrency public static var glassProminent: Self { return Self() }
}

nonisolated public struct CardButtonStyle: PrimitiveButtonStyle {
    nonisolated public init() {}
    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ButtonAppearance(configuration: configuration, treatment: .card, tint: nil)
    }
}

extension PrimitiveButtonStyle where Self == CardButtonStyle {
    @MainActor @preconcurrency public static var card: Self { return Self() }
}

nonisolated public struct LinkButtonStyle: PrimitiveButtonStyle {
    nonisolated public init() {}
    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ButtonAppearance(configuration: configuration, treatment: .link, tint: nil)
    }
}

extension PrimitiveButtonStyle where Self == LinkButtonStyle {
    @MainActor @preconcurrency public static var link: Self { return Self() }
}
