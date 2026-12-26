// Symbol settings choose the picture name and how its colors are shown.
//
// Used by Image and views containing symbols.
// Uses the shared environment for settings that apply to several views.
//
// Main parts, in order: symbol options, environment values, and view modifiers.

public struct SymbolVariants: Hashable, Sendable {
    private let shape: String?
    private let filled: Bool
    private let crossed: Bool

    private init(shape: String? = nil, filled: Bool = false, crossed: Bool = false) {
        (self.shape, self.filled, self.crossed) = (shape, filled, crossed)
    }

    public static let none = SymbolVariants()
    public static let circle = SymbolVariants(shape: "circle")
    public static let square = SymbolVariants(shape: "square")
    public static let rectangle = SymbolVariants(shape: "rectangle")
    public static let fill = SymbolVariants(filled: true)
    public static let slash = SymbolVariants(crossed: true)

    public var circle: Self { adding(.circle) }
    public var square: Self { adding(.square) }
    public var rectangle: Self { adding(.rectangle) }
    public var fill: Self { adding(.fill) }
    public var slash: Self { adding(.slash) }

    public func contains(_ other: Self) -> Bool {
        (other.shape == nil || other.shape == shape) && (!other.filled || filled) && (!other.crossed || crossed)
    }

    func adding(_ other: Self) -> Self {
        Self(shape: other.shape ?? shape, filled: other.filled || filled, crossed: other.crossed || crossed)
    }

    func applying(to name: String) -> String {
        var parts = name.split(separator: ".").map(String.init)
        if crossed && !parts.contains("slash") { parts.append("slash") }
        if let shape, !parts.contains(shape) { parts.append(shape) }
        if filled && !parts.contains("fill") { parts.append("fill") }
        return parts.joined(separator: ".")
    }
}

public struct SymbolRenderingMode: Equatable, Sendable {
    private let value: Int
    public static let monochrome = Self(value: 0)
    public static let multicolor = Self(value: 1)
    public static let hierarchical = Self(value: 2)
    public static let palette = Self(value: 3)
}

public struct SymbolColorRenderingMode: Equatable, Sendable {
    private let value: Int
    public static let flat = Self(value: 0)
    public static let gradient = Self(value: 1)
}

public struct SymbolVariableValueMode: Equatable, Sendable {
    private let value: Int
    public static let color = Self(value: 0)
    public static let draw = Self(value: 1)
}

private struct SymbolVariantsKey: EnvironmentKey { static let defaultValue = SymbolVariants.none }
private struct SymbolRenderingKey: EnvironmentKey { static let defaultValue: SymbolRenderingMode? = nil }
private struct SymbolColorKey: EnvironmentKey { static let defaultValue: SymbolColorRenderingMode? = nil }
private struct SymbolVariableKey: EnvironmentKey { static let defaultValue: SymbolVariableValueMode? = nil }
private struct ImageScaleKey: EnvironmentKey { static let defaultValue = Image.Scale.medium }
private struct PictureMirroringKey: EnvironmentKey { static let defaultValue = false }

extension EnvironmentValues {
    public var symbolVariants: SymbolVariants {
        get { self[SymbolVariantsKey.self] }
        set { self[SymbolVariantsKey.self] = newValue }
    }
    public var symbolRenderingMode: SymbolRenderingMode? {
        get { self[SymbolRenderingKey.self] }
        set { self[SymbolRenderingKey.self] = newValue }
    }
    public var symbolColorRenderingMode: SymbolColorRenderingMode? {
        get { self[SymbolColorKey.self] }
        set { self[SymbolColorKey.self] = newValue }
    }
    public var symbolVariableValueMode: SymbolVariableValueMode? {
        get { self[SymbolVariableKey.self] }
        set { self[SymbolVariableKey.self] = newValue }
    }
    public var imageScale: Image.Scale {
        get { self[ImageScaleKey.self] }
        set { self[ImageScaleKey.self] = newValue }
    }
    var mirrorsPicture: Bool {
        get { self[PictureMirroringKey.self] }
        set { self[PictureMirroringKey.self] = newValue }
    }
}

extension View {
    nonisolated public func symbolVariant(_ variant: SymbolVariants) -> some View {
        modifier(
            _EnvironmentKeyTransformModifier(keyPath: \.symbolVariants) {
                $0 = variant == .none ? .none : $0.adding(variant)
            })
    }
    nonisolated public func symbolRenderingMode(_ mode: SymbolRenderingMode?) -> some View {
        environment(\.symbolRenderingMode, mode)
    }
    nonisolated public func symbolColorRenderingMode(_ mode: SymbolColorRenderingMode?) -> some View {
        environment(\.symbolColorRenderingMode, mode)
    }
    nonisolated public func symbolVariableValueMode(_ mode: SymbolVariableValueMode?) -> some View {
        environment(\.symbolVariableValueMode, mode)
    }
    nonisolated public func imageScale(_ scale: Image.Scale) -> some View { environment(\.imageScale, scale) }
    nonisolated public func flipsForRightToLeftLayoutDirection(_ enabled: Bool) -> some View {
        environment(\.mirrorsPicture, enabled)
    }
}
