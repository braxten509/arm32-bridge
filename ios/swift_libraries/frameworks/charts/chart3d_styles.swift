// How 3D content looks: colours, surface styles, symbols and materials.
//
// Used by programs on 3D content; read by the drawing of chart3d_scene.swift.
// Uses the solids of chart3d_content.swift.
//
// Main parts, in order: surface styles, symbol shapes, the modifiers.

import Foundation
import Spatial
import SwiftUI

/// What a surface style comes to.
public struct _Chart3DResolvedSurfaceStyle {
    var gradient: Gradient?
    var range: ClosedRange<CGFloat>?
    var isByNormal = false
}

/// How a surface is coloured.
public protocol Chart3DSurfaceStyle: Hashable {
    func _resolve() -> _Chart3DResolvedSurfaceStyle
}

/// Colours by height or by the way the surface faces.
public struct BasicChart3DSurfaceStyle: Chart3DSurfaceStyle {
    var gradient: Gradient?
    var range: ClosedRange<CGFloat>?
    var isByNormal = false

    public func _resolve() -> _Chart3DResolvedSurfaceStyle {
        return _Chart3DResolvedSurfaceStyle(gradient: gradient, range: range, isByNormal: isByNormal)
    }
}

extension Chart3DSurfaceStyle where Self == BasicChart3DSurfaceStyle {
    public static var heightBased: BasicChart3DSurfaceStyle { BasicChart3DSurfaceStyle() }

    public static func heightBased(_ gradient: Gradient, yRange: ClosedRange<CGFloat>? = nil) -> Self {
        return BasicChart3DSurfaceStyle(gradient: gradient, range: yRange)
    }

    public static func heightBased(yRange: ClosedRange<CGFloat>) -> Self {
        return BasicChart3DSurfaceStyle(range: yRange)
    }

    public static var normalBased: BasicChart3DSurfaceStyle { BasicChart3DSurfaceStyle(isByNormal: true) }
}

/// The body a point of a 3D chart is drawn as.
public protocol Chart3DSymbolShape {}

public struct BasicChart3DSymbolShape: Chart3DSymbolShape {
    enum Form { case sphere, cylinder, cone, cube }
    var form: Form
}

extension Chart3DSymbolShape where Self == BasicChart3DSymbolShape {
    public static var sphere: BasicChart3DSymbolShape { .init(form: .sphere) }
    public static var cylinder: BasicChart3DSymbolShape { .init(form: .cylinder) }
    public static var cone: BasicChart3DSymbolShape { .init(form: .cone) }
    public static var cube: BasicChart3DSymbolShape { .init(form: .cube) }
}

extension Chart3DContent {
    @_disfavoredOverload
    nonisolated public func foregroundStyle(_ style: some ShapeStyle) -> some Chart3DContent {
        changingSolids { if $0.style == nil && $0.styleBy == nil { $0.style = AnyShapeStyle(style) } }
    }

    nonisolated public func foregroundStyle(_ surfaceStyle: some Chart3DSurfaceStyle) -> some Chart3DContent {
        changingSolids { if $0.surfaceStyle == nil { $0.surfaceStyle = surfaceStyle._resolve() } }
    }

    @_disfavoredOverload
    nonisolated public func foregroundStyle<D: Plottable>(by value: PlottableValue<D>) -> some Chart3DContent {
        changingSolids { if $0.style == nil && $0.styleBy == nil { $0.styleBy = value.channel } }
    }

    nonisolated public func metalness(_ ratio: Double) -> some Chart3DContent {
        changingSolids { $0.metalness = $0.metalness ?? ratio }
    }

    nonisolated public func roughness(_ ratio: Double) -> some Chart3DContent {
        changingSolids { $0.roughness = $0.roughness ?? ratio }
    }

    nonisolated public func symbol<S: Chart3DSymbolShape>(_ symbol: S) -> some Chart3DContent {
        let form = (symbol as? BasicChart3DSymbolShape)?.form
        return changingSolids { $0.symbol = $0.symbol ?? form }
    }

    nonisolated public func symbolRotation(_ rotation: Rotation3D) -> some Chart3DContent {
        changingSolids { $0.rotation = $0.rotation ?? rotation }
    }

    @_disfavoredOverload
    nonisolated public func symbolSize(_ size: CGFloat) -> some Chart3DContent {
        changingSolids { $0.size = $0.size ?? size }
    }
}
