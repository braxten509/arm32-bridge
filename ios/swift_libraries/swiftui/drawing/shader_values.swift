// Identifies Metal functions and stores the values supplied to them.
//
// Used by views and canvases that use a shader.
// Uses library sources, drawing colors, and image values.
//
// Main parts, in order: library references, function names, and arguments.

import CoreGraphics
import Foundation

@dynamicMemberLookup
public struct ShaderLibrary: Equatable, @unchecked Sendable {
    enum Source: Hashable {
        case bundle(Bundle)
        case data(Data)
        case url(URL)
    }

    let source: Source

    public static let `default` = ShaderLibrary.bundle(.main)

    public static func == (first: Self, second: Self) -> Bool { return first.source == second.source }

    private init(source: Source) { self.source = source }
    public static func bundle(_ bundle: Bundle) -> Self { return Self(source: .bundle(bundle)) }
    public init(data: Data) { self.init(source: .data(data)) }
    public init(url: URL) { self.init(source: .url(url)) }

    public static subscript(dynamicMember name: String) -> ShaderFunction {
        return Self.default[dynamicMember: name]
    }

    public subscript(dynamicMember name: String) -> ShaderFunction {
        return ShaderFunction(library: self, name: name)
    }
}

@dynamicCallable
public struct ShaderFunction: Equatable, Sendable {
    public var library: ShaderLibrary
    public var name: String

    public static func == (first: Self, second: Self) -> Bool {
        return first.library == second.library && first.name == second.name
    }

    public init(library: ShaderLibrary, name: String) {
        self.library = library
        self.name = name
    }

    public func dynamicallyCall(withArguments arguments: [Shader.Argument]) -> Shader {
        return Shader(function: self, arguments: arguments)
    }
}

public struct Shader: Equatable, Sendable {
    public struct Argument: Equatable, Sendable {
        enum Value: Equatable, Sendable {
            case floats([Float])
            case floatArray([Float])
            case bounds
            case color(Color)
            case colorArray([Color])
            case image(Image)
            case data(Data)
        }

        let value: Value

        public static func == (first: Self, second: Self) -> Bool { return first.value == second.value }

        @usableFromInline static func _float(_ value: Float) -> Self { return Self(value: .floats([value])) }
        @usableFromInline static func _float2(_ x: Float, _ y: Float) -> Self {
            return Self(value: .floats([x, y]))
        }
        @usableFromInline static func _float3(_ x: Float, _ y: Float, _ z: Float) -> Self {
            return Self(value: .floats([x, y, z]))
        }
        @usableFromInline static func _float4(_ x: Float, _ y: Float, _ z: Float, _ w: Float) -> Self {
            return Self(value: .floats([x, y, z, w]))
        }

        public static func float<Number: BinaryFloatingPoint>(_ value: Number) -> Self {
            return _float(Float(value))
        }
        public static func float2<Number: BinaryFloatingPoint>(_ x: Number, _ y: Number) -> Self {
            return _float2(Float(x), Float(y))
        }
        public static func float3<Number: BinaryFloatingPoint>(_ x: Number, _ y: Number, _ z: Number) -> Self {
            return _float3(Float(x), Float(y), Float(z))
        }
        public static func float4<Number: BinaryFloatingPoint>(
            _ x: Number, _ y: Number, _ z: Number, _ w: Number
        ) -> Self {
            return _float4(Float(x), Float(y), Float(z), Float(w))
        }

        public static func float2(_ point: CGPoint) -> Self { return float2(point.x, point.y) }
        public static func float2(_ size: CGSize) -> Self { return float2(size.width, size.height) }
        public static func float2(_ vector: CGVector) -> Self { return float2(vector.dx, vector.dy) }
        public static func floatArray(_ array: [Float]) -> Self { return Self(value: .floatArray(array)) }
        public static var boundingRect: Self { return Self(value: .bounds) }
        public static func color(_ color: Color) -> Self { return Self(value: .color(color)) }
        public static func colorArray(_ array: [Color]) -> Self { return Self(value: .colorArray(array)) }
        public static func image(_ image: Image) -> Self { return Self(value: .image(image)) }
        public static func data(_ data: Data) -> Self { return Self(value: .data(data)) }
    }

    public struct UsageType: Hashable, Sendable {
        enum Kind: Hashable, Sendable { case shapeStyle, colorEffect, distortionEffect, layerEffect }
        let kind: Kind

        public static func == (first: Self, second: Self) -> Bool { return first.kind == second.kind }

        public static let shapeStyle = Self(kind: .shapeStyle)
        public static let colorEffect = Self(kind: .colorEffect)
        public static let distortionEffect = Self(kind: .distortionEffect)
        public static let layerEffect = Self(kind: .layerEffect)
    }

    public var function: ShaderFunction
    public var arguments: [Argument]
    public var dithersColor = false

    public static func == (first: Self, second: Self) -> Bool {
        return first.function == second.function && first.arguments == second.arguments
            && first.dithersColor == second.dithersColor
    }

    public init(function: ShaderFunction, arguments: [Argument]) {
        self.function = function
        self.arguments = arguments
    }
}
