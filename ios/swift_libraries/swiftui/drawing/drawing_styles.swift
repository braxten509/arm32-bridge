// Supplies drawing styles and passes them down to shapes and other views.
//
// Used by styled fills, backgrounds and overlays.
// Uses environment settings and UIKit blur styles.
//
// Main parts, in order: blend modes, materials, environment styles, and view modifiers.

import CoreGraphics
import UIKit

public enum BlendMode: Hashable, Sendable {
    case normal, multiply, screen, overlay, darken, lighten, colorDodge, colorBurn, softLight, hardLight
    case difference, exclusion, hue, saturation, color, luminosity, sourceAtop, destinationOver, destinationOut
    case plusDarker, plusLighter

    var coreGraphics: CGBlendMode {
        switch self {
        case .normal: return .normal
        case .multiply: return .multiply
        case .screen: return .screen
        case .overlay: return .overlay
        case .darken: return .darken
        case .lighten: return .lighten
        case .colorDodge: return .colorDodge
        case .colorBurn: return .colorBurn
        case .softLight: return .softLight
        case .hardLight: return .hardLight
        case .difference: return .difference
        case .exclusion: return .exclusion
        case .hue: return .hue
        case .saturation: return .saturation
        case .color: return .color
        case .luminosity: return .luminosity
        case .sourceAtop: return .sourceAtop
        case .destinationOver: return .destinationOver
        case .destinationOut: return .destinationOut
        case .plusDarker: return .plusDarker
        case .plusLighter: return .plusLighter
        }
    }

    var filterName: String? {
        switch self {
        case .normal: return nil
        case .sourceAtop: return "sourceAtop"
        case .destinationOver: return "destOver"
        case .destinationOut: return "destOut"
        case .plusDarker: return "plusD"
        case .plusLighter: return "plusL"
        default: return String(describing: self) + "BlendMode"
        }
    }
}

public enum ColorRenderingMode: Hashable, Sendable {
    case nonLinear, linear, extendedLinear
}

public enum ColorSchemeContrast: Hashable, CaseIterable, Sendable {
    case standard, increased
}

public struct MaterialActiveAppearance: Equatable, Sendable {
    private let value: Int
    public static let automatic = Self(value: 0)
    public static let active = Self(value: 1)
    public static let matchWindow = Self(value: 2)
}

public struct Material: ShapeStyle, Sendable {
    private let thickness: Int
    private var appearance = MaterialActiveAppearance.automatic
    public static let ultraThin = Self(thickness: 0)
    public static let thin = Self(thickness: 1)
    public static let regular = Self(thickness: 2)
    public static let thick = Self(thickness: 3)
    public static let ultraThick = Self(thickness: 4)
    public static let bar = Self(thickness: 5)

    public func materialActiveAppearance(_ appearance: MaterialActiveAppearance) -> Material {
        var material = self
        material.appearance = appearance
        return material
    }

    public func _apply(to target: inout _ShapeStyle_Shape) {
        let light: [UIBlurEffect.Style] = [
            .systemUltraThinMaterialLight, .systemThinMaterialLight, .systemMaterialLight,
            .systemThickMaterialLight, .systemChromeMaterialLight, .systemChromeMaterialLight,
        ]
        let dark: [UIBlurEffect.Style] = [
            .systemUltraThinMaterialDark, .systemThinMaterialDark, .systemMaterialDark,
            .systemThickMaterialDark, .systemChromeMaterialDark, .systemChromeMaterialDark,
        ]
        target.paint.material = (target.environment.colorScheme == .dark ? dark : light)[thickness]
    }
}

extension ShapeStyle where Self == Material {
    public static var ultraThinMaterial: Material { return .ultraThin }
    public static var thinMaterial: Material { return .thin }
    public static var regularMaterial: Material { return .regular }
    public static var thickMaterial: Material { return .thick }
    public static var ultraThickMaterial: Material { return .ultraThick }
    public static var bar: Material { return Material.bar }
}

extension ShapeStyle {
    public func materialActiveAppearance(_ appearance: MaterialActiveAppearance) -> some ShapeStyle {
        return (self as? Material).map { AnyShapeStyle($0.materialActiveAppearance(appearance)) } ?? AnyShapeStyle(self)
    }
}

private struct DrawingForegroundKey: EnvironmentKey { static let defaultValue: [AnyShapeStyle] = [] }
private struct DrawingBackgroundKey: EnvironmentKey { static let defaultValue: AnyShapeStyle? = nil }
private struct DrawingTintKey: EnvironmentKey { static let defaultValue: AnyShapeStyle? = nil }

extension EnvironmentValues {
    var drawingForeground: [AnyShapeStyle] {
        get { return self[DrawingForegroundKey.self] }
        set { self[DrawingForegroundKey.self] = newValue }
    }
    var drawingBackground: AnyShapeStyle? {
        get { return self[DrawingBackgroundKey.self] }
        set { self[DrawingBackgroundKey.self] = newValue }
    }
    var drawingTint: AnyShapeStyle? {
        get { return self[DrawingTintKey.self] }
        set { self[DrawingTintKey.self] = newValue }
    }

    public var colorSchemeContrast: ColorSchemeContrast {
        return UIAccessibility.isDarkerSystemColorsEnabled ? .increased : .standard
    }
}

extension View {
    nonisolated public func foregroundStyle<Style: ShapeStyle>(_ style: Style) -> some View {
        return modifier(_ForegroundStyleModifier(style: style))
    }
    nonisolated public func foregroundStyle<Primary: ShapeStyle, Secondary: ShapeStyle>(
        _ primary: Primary, _ secondary: Secondary
    ) -> some View {
        return modifier(_ForegroundStyleModifier2(primary: primary, secondary: secondary))
    }
    nonisolated public func foregroundStyle<Primary: ShapeStyle, Secondary: ShapeStyle, Tertiary: ShapeStyle>(
        _ primary: Primary, _ secondary: Secondary, _ tertiary: Tertiary
    ) -> some View {
        return modifier(_ForegroundStyleModifier3(primary: primary, secondary: secondary, tertiary: tertiary))
    }
    nonisolated public func foregroundColor(_ color: Color?) -> some View {
        return modifier(_ForegroundColorModifier(color: color))
    }
    nonisolated public func backgroundStyle<Style: ShapeStyle>(_ style: Style) -> some View {
        return environment(\.drawingBackground, AnyShapeStyle(style))
    }
    nonisolated public func tint(_ tint: Color?) -> some View {
        return environment(\.drawingTint, tint.map { AnyShapeStyle($0) })
    }
    nonisolated public func tint<Style: ShapeStyle>(_ tint: Style?) -> some View {
        return environment(\.drawingTint, tint.map { AnyShapeStyle($0) })
    }
    nonisolated public func background(ignoresSafeAreaEdges edges: Edge.Set = .all) -> some View {
        return background(BackgroundStyle(), ignoresSafeAreaEdges: edges)
    }
    nonisolated public func background<Style: ShapeStyle>(
        _ style: Style, ignoresSafeAreaEdges edges: Edge.Set = .all
    ) -> some View {
        return modifier(_BackgroundStyleModifier(style: style, ignoresSafeAreaEdges: edges))
    }
    nonisolated public func overlay<Style: ShapeStyle>(
        _ style: Style, ignoresSafeAreaEdges edges: Edge.Set = .all
    ) -> some View {
        return modifier(_OverlayStyleModifier(style: style, ignoresSafeAreaEdges: edges))
    }
    nonisolated public func background<Style: ShapeStyle, Bounds: Shape>(
        _ style: Style, in shape: Bounds, fillStyle: FillStyle = FillStyle()
    ) -> some View {
        return modifier(_BackgroundShapeModifier(style: style, shape: shape, fillStyle: fillStyle))
    }
    nonisolated public func background<Style: ShapeStyle, Bounds: InsettableShape>(
        _ style: Style, in shape: Bounds, fillStyle: FillStyle = FillStyle()
    ) -> some View {
        return modifier(_InsettableBackgroundShapeModifier(style: style, shape: shape, fillStyle: fillStyle))
    }
    nonisolated public func background<Bounds: Shape>(
        in shape: Bounds, fillStyle: FillStyle = FillStyle()
    ) -> some View {
        return background(BackgroundStyle(), in: shape, fillStyle: fillStyle)
    }
    nonisolated public func background<Bounds: InsettableShape>(
        in shape: Bounds, fillStyle: FillStyle = FillStyle()
    ) -> some View {
        return background(BackgroundStyle(), in: shape, fillStyle: fillStyle)
    }
    nonisolated public func overlay<Style: ShapeStyle, Bounds: Shape>(
        _ style: Style, in shape: Bounds, fillStyle: FillStyle = FillStyle()
    ) -> some View {
        return modifier(_OverlayShapeModifier(style: style, shape: shape, fillStyle: fillStyle))
    }
}
