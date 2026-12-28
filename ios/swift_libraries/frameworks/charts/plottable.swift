// What a chart can put on an axis: numbers, texts, dates and a program's own types made of them.
//
// Used by every mark, scale and axis of this library, and by programs that declare a plottable type.
// Uses Foundation.
//
// Main parts, in order: the two protocols, PlotValue (what the engine works with), the plain types.
@_exported import SwiftUI

import Foundation
import SwiftUI

/// A value that can be drawn in a chart, by way of one of the plain types.
public protocol Plottable {
    associatedtype PrimitivePlottable: PrimitivePlottableProtocol
    var primitivePlottable: PrimitivePlottable { get }
    init?(primitivePlottable: PrimitivePlottable)
}

/// The plain types: numbers, `String` and `Date`.
public protocol PrimitivePlottableProtocol: Plottable where Self == Self.PrimitivePlottable {
    static var _primitivePlottableKind: _PrimitivePlottableKind<Self> { get }
}

extension PrimitivePlottableProtocol {
    public var primitivePlottable: Self { self }
    public init?(primitivePlottable: Self.PrimitivePlottable) { self = primitivePlottable }
}

/// How a plain type goes into the chart's own values and back out of them.
public struct _PrimitivePlottableKind<Value: PrimitivePlottableProtocol> {
    let plotted: (Value) -> PlotValue
    let read: (PlotValue) -> Value?
    var isWhole = false
}

extension Plottable where Self: RawRepresentable, Self.RawValue == String {
    public var primitivePlottable: String { rawValue }
    public init?(primitivePlottable: Self.RawValue) { self.init(rawValue: primitivePlottable) }
}

/// One value on an axis, as the chart works with it.
enum PlotValue: Hashable {
    case number(Double)
    case date(Date)
    case category(String)

    /// Where it stands on a numeric line; categories have no place there.
    var number: Double? {
        switch self {
        case .number(let value): return value
        case .date(let value): return value.timeIntervalSinceReferenceDate
        case .category: return nil
        }
    }

    var name: String {
        switch self {
        case .number(let value): return value.formatted(FloatingPointFormatStyle<Double>())
        case .date(let value): return value.formatted(date: .abbreviated, time: .shortened)
        case .category(let value): return value
        }
    }
}

/// The engine's value for anything plottable.
func plotValue<Value: Plottable>(_ value: Value) -> PlotValue {
    return Value.PrimitivePlottable._primitivePlottableKind.plotted(value.primitivePlottable)
}

/// Whether the plain type under a plottable type has no fractions.
func isWholeValue<Value: Plottable>(_ type: Value.Type) -> Bool {
    return Value.PrimitivePlottable._primitivePlottableKind.isWhole
}

/// A value of the program's type again, when the engine's value can be one.
func typedValue<Value: Plottable>(_ value: PlotValue, as type: Value.Type) -> Value? {
    guard let plain = Value.PrimitivePlottable._primitivePlottableKind.read(value) else { return nil }
    return Value(primitivePlottable: plain)
}

private func floatingKind<Value: BinaryFloatingPoint & PrimitivePlottableProtocol>(
    _ type: Value.Type
) -> _PrimitivePlottableKind<Value> {
    return _PrimitivePlottableKind<Value>(
        plotted: { .number(Double($0)) },
        read: { value in value.number.map { Value($0) } })
}

private func wholeKind<Value: FixedWidthInteger & PrimitivePlottableProtocol>(
    _ type: Value.Type
) -> _PrimitivePlottableKind<Value> {
    return _PrimitivePlottableKind<Value>(
        plotted: { .number(Double($0)) },
        read: { value in value.number.flatMap { Value(exactly: $0.rounded()) } },
        isWhole: true)
}

extension Never: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = Never
    public static var _primitivePlottableKind: _PrimitivePlottableKind<Never> {
        _PrimitivePlottableKind<Never>(plotted: { _ in fatalError() }, read: { _ in nil })
    }
    public var primitivePlottable: Never { fatalError() }
    public init?(primitivePlottable: Never) { fatalError() }
}

extension Double: Plottable, PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = Double
    public static var _primitivePlottableKind: _PrimitivePlottableKind<Double> { floatingKind(Double.self) }
}

extension Float: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = Float
    public static var _primitivePlottableKind: _PrimitivePlottableKind<Float> { floatingKind(Float.self) }
}

#if !((os(macOS) || targetEnvironment(macCatalyst)) && arch(x86_64))
extension Float16: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = Float16
    public static var _primitivePlottableKind: _PrimitivePlottableKind<Float16> { floatingKind(Float16.self) }
}
#endif

extension String: Plottable, PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = String
    public static var _primitivePlottableKind: _PrimitivePlottableKind<String> {
        _PrimitivePlottableKind<String>(plotted: { .category($0) }, read: { $0.name })
    }
}

extension Date: Plottable, PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = Date
    public static var _primitivePlottableKind: _PrimitivePlottableKind<Date> {
        _PrimitivePlottableKind<Date>(
            plotted: { .date($0) },
            read: { value in
                switch value {
                case .date(let date): return date
                case .number(let seconds): return Date(timeIntervalSinceReferenceDate: seconds)
                case .category: return nil
                }
            })
    }
}

extension Decimal: Plottable {
    public typealias PrimitivePlottable = Double
    public var primitivePlottable: Double { NSDecimalNumber(decimal: self).doubleValue }
    public init?(primitivePlottable: Double) { self.init(primitivePlottable) }
}

extension Int: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = Int
    public static var _primitivePlottableKind: _PrimitivePlottableKind<Int> { wholeKind(Int.self) }
    public var primitivePlottable: Int { self }
    public init?(primitivePlottable: Int) { self = primitivePlottable }
}

extension Int8: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = Int8
    public static var _primitivePlottableKind: _PrimitivePlottableKind<Int8> { wholeKind(Int8.self) }
}

extension Int16: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = Int16
    public static var _primitivePlottableKind: _PrimitivePlottableKind<Int16> { wholeKind(Int16.self) }
    public var primitivePlottable: Int16 { self }
    public init?(primitivePlottable: Int16) { self = primitivePlottable }
}

extension Int32: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = Int32
    public static var _primitivePlottableKind: _PrimitivePlottableKind<Int32> { wholeKind(Int32.self) }
}

extension Int64: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = Int64
    public static var _primitivePlottableKind: _PrimitivePlottableKind<Int64> { wholeKind(Int64.self) }
    public var primitivePlottable: Int64 { self }
    public init?(primitivePlottable: Int64) { self = primitivePlottable }
}

extension UInt: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = UInt
    public static var _primitivePlottableKind: _PrimitivePlottableKind<UInt> { wholeKind(UInt.self) }
}

extension UInt8: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = UInt8
    public static var _primitivePlottableKind: _PrimitivePlottableKind<UInt8> { wholeKind(UInt8.self) }
    public var primitivePlottable: UInt8 { self }
    public init?(primitivePlottable: UInt8) { self = primitivePlottable }
}

extension UInt16: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = UInt16
    public static var _primitivePlottableKind: _PrimitivePlottableKind<UInt16> { wholeKind(UInt16.self) }
}

extension UInt32: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = UInt32
    public static var _primitivePlottableKind: _PrimitivePlottableKind<UInt32> { wholeKind(UInt32.self) }
}

extension UInt64: PrimitivePlottableProtocol {
    public typealias PrimitivePlottable = UInt64
    public static var _primitivePlottableKind: _PrimitivePlottableKind<UInt64> { wholeKind(UInt64.self) }
}
