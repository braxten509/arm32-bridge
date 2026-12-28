// The settings a mark takes: its sizes, how it stacks and how lines run between points.
//
// Used by the marks, their modifiers and the drawing of them.
// Uses nothing else of this library.
//
// Main parts, in order: MarkStackingMethod, MarkDimension, MarkDimensions, InterpolationMethod.

import Foundation
import SwiftUI

/// How marks that share a place on the axis are piled up.
@frozen
public struct MarkStackingMethod: Equatable {
    @usableFromInline let storage: Storage

    @usableFromInline
    @frozen
    enum Storage: Hashable {
        case standard
        case normalized
        case center
        case unstacked
    }

    @inlinable init(_ storage: Storage) { self.storage = storage }

    @inlinable public static var standard: MarkStackingMethod { .init(.standard) }
    @inlinable public static var normalized: MarkStackingMethod { .init(.normalized) }
    @inlinable public static var center: MarkStackingMethod { .init(.center) }
    @inlinable public static var unstacked: MarkStackingMethod { .init(.unstacked) }
}

extension MarkStackingMethod: CustomStringConvertible {
    public var description: String { "\(storage)" }
}

extension MarkStackingMethod: Sendable {}
extension MarkStackingMethod: BitwiseCopyable {}
extension MarkStackingMethod.Storage: Sendable {}
extension MarkStackingMethod.Storage: BitwiseCopyable {}

/// How wide or high a mark is.
@frozen
public struct MarkDimension: ExpressibleByFloatLiteral, ExpressibleByIntegerLiteral {
    public typealias IntegerLiteralType = Int
    public typealias FloatLiteralType = Double

    @usableFromInline let storage: Storage

    @usableFromInline
    @frozen
    enum Storage {
        case automatic
        case fixed(CGFloat)
        case ratio(CGFloat)
        case inset(CGFloat)
    }

    @inlinable init(_ storage: Storage) { self.storage = storage }

    @inlinable public static var automatic: MarkDimension { return .init(.automatic) }
    @inlinable public static func ratio(_ value: CGFloat) -> MarkDimension { return .init(.ratio(value)) }
    @inlinable public static func inset(_ value: CGFloat) -> MarkDimension { return .init(.inset(value)) }
    @inlinable public static func fixed(_ value: CGFloat) -> MarkDimension { return .init(.fixed(value)) }
    @inlinable public init(floatLiteral value: Double) { self = .fixed(CGFloat(value)) }
    @inlinable public init(integerLiteral value: Int) { self = .fixed(CGFloat(value)) }
}

extension MarkDimension: CustomStringConvertible {
    public var description: String { "\(storage)" }
}

extension MarkDimension: Sendable {}
extension MarkDimension: BitwiseCopyable {}
extension MarkDimension.Storage: Sendable {}
extension MarkDimension.Storage: BitwiseCopyable {}

/// A mark's size in a vectorized plot: the same for all, or read from each element.
public struct MarkDimensions<DataElement>: ExpressibleByFloatLiteral, ExpressibleByIntegerLiteral {
    public typealias IntegerLiteralType = Int
    public typealias FloatLiteralType = Double

    let resolve: (DataElement) -> MarkDimension

    init(resolve: @escaping (DataElement) -> MarkDimension) {
        self.resolve = resolve
    }

    public static var automatic: MarkDimensions<DataElement> { .init(resolve: { _ in .automatic }) }
    public static func ratio(_ value: CGFloat) -> MarkDimensions<DataElement> {
        .init(resolve: { _ in .ratio(value) })
    }
    public static func inset(_ value: CGFloat) -> MarkDimensions<DataElement> {
        .init(resolve: { _ in .inset(value) })
    }
    public static func fixed(_ value: CGFloat) -> MarkDimensions<DataElement> {
        .init(resolve: { _ in .fixed(value) })
    }
    public static func ratio(_ keyPath: KeyPath<DataElement, CGFloat>) -> MarkDimensions<DataElement> {
        .init(resolve: { .ratio($0[keyPath: keyPath]) })
    }
    public static func inset(_ keyPath: KeyPath<DataElement, CGFloat>) -> MarkDimensions<DataElement> {
        .init(resolve: { .inset($0[keyPath: keyPath]) })
    }
    public static func fixed(_ keyPath: KeyPath<DataElement, CGFloat>) -> MarkDimensions<DataElement> {
        .init(resolve: { .fixed($0[keyPath: keyPath]) })
    }

    @inlinable public init(floatLiteral value: Double) { self = .fixed(CGFloat(value)) }
    @inlinable public init(integerLiteral value: Int) { self = .fixed(CGFloat(value)) }
}

/// The way a line or an area runs from one point to the next.
@frozen
public struct InterpolationMethod {
    @usableFromInline let storage: Storage

    @usableFromInline
    @frozen
    enum Storage {
        case linear
        case cardinal(tension: CGFloat)
        case catmullRom(alpha: CGFloat)
        case step(transition: CGFloat)
        case monotone
    }

    @inlinable init(_ storage: Storage) { self.storage = storage }

    @inlinable public static var linear: InterpolationMethod { .init(.linear) }
    @inlinable public static var cardinal: InterpolationMethod { .init(.cardinal(tension: 0)) }
    @inlinable public static func cardinal(tension: CGFloat) -> InterpolationMethod {
        .init(.cardinal(tension: tension))
    }
    @inlinable public static var catmullRom: InterpolationMethod { .init(.catmullRom(alpha: 0.5)) }
    @inlinable public static func catmullRom(alpha: CGFloat) -> InterpolationMethod {
        .init(.catmullRom(alpha: alpha))
    }
    @inlinable public static var monotone: InterpolationMethod { .init(.monotone) }
    @inlinable public static var stepStart: InterpolationMethod { .init(.step(transition: 0)) }
    @inlinable public static var stepCenter: InterpolationMethod { .init(.step(transition: 0.5)) }
    @inlinable public static var stepEnd: InterpolationMethod { .init(.step(transition: 1)) }
}

extension InterpolationMethod: CustomStringConvertible {
    public var description: String { "\(storage)" }
}

extension InterpolationMethod: Sendable {}
extension InterpolationMethod: BitwiseCopyable {}
extension InterpolationMethod.Storage: Sendable {}
extension InterpolationMethod.Storage: BitwiseCopyable {}
