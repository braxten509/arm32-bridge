// Ready-made bins for histograms: of numbers and of stretches of the calendar.
//
// Used by programs that group their data before drawing it.
// Uses the nice steps of tick_steps.swift.
//
// Main parts, in order: ChartBinRange, NumberBins, DateBins.

import Foundation
import SwiftUI

/// One bin: from its lower bound up to, but not with, its upper bound.
public struct ChartBinRange<Bound: Comparable>: RangeExpression {
    public let lowerBound: Bound
    public let upperBound: Bound
    var isLast = false

    public func contains(_ element: Bound) -> Bool {
        return element >= lowerBound && (element < upperBound || (isLast && element == upperBound))
    }

    public func relative<C: Collection>(to collection: C) -> Range<Bound> where Bound == C.Index {
        return lowerBound..<upperBound
    }
}

/// Bins of numbers that follow one after another.
public struct NumberBins<Value: Numeric & Comparable> {
    public private(set) var thresholds: [Value]

    public init(thresholds: [Value]) { self.thresholds = thresholds.sorted() }

    public init(size: Value, range: ClosedRange<Value>) where Value: BinaryFloatingPoint {
        thresholds = steppedThresholds(Double(size), Double(range.lowerBound), Double(range.upperBound))
            .map { Value($0) }
    }

    public init(size: Value, range: ClosedRange<Value>) where Value: BinaryInteger {
        thresholds = wholeThresholds(
            steppedThresholds(Double(size), Double(range.lowerBound), Double(range.upperBound)), range)
    }

    public init(range: ClosedRange<Value>, count: Int) where Value: BinaryFloatingPoint {
        let low = Double(range.lowerBound), high = Double(range.upperBound)
        thresholds = evenThresholds(low, high, Swift.min(Swift.max(count, 1), mostBins)).map { Value($0) }
    }

    public init(range: ClosedRange<Value>, count: Int) where Value: BinaryInteger {
        let low = Double(range.lowerBound), high = Double(range.upperBound)
        let bins = Swift.min(Swift.max(count, 1), mostBins)
        let size = Swift.max(((high - low) / Double(bins)).rounded(.up), 1)
        thresholds = wholeThresholds((0...bins).map { low + size * Double($0) }, range)
    }

    public init(range: ClosedRange<Value>, desiredCount: Int = 10, minimumStride: Value = 0)
    where Value: BinaryFloatingPoint {
        thresholds = niceThresholds(
            Double(range.lowerBound), Double(range.upperBound), desiredCount, Double(minimumStride)
        ).map { Value($0) }
    }

    public init(range: ClosedRange<Value>, desiredCount: Int = 10, minimumStride: Value = 0)
    where Value: BinaryInteger {
        thresholds = wholeThresholds(
            niceThresholds(
                Double(range.lowerBound), Double(range.upperBound), desiredCount,
                Swift.max(Double(minimumStride), 1)), range)
    }

    public init(data: [Value], desiredCount: Int? = nil, minimumStride: Value = 0)
    where Value: BinaryFloatingPoint {
        let low = data.min() ?? 0, high = data.max() ?? 0
        let wanted = desiredCount ?? defaultBinCount(data.count)
        thresholds = niceThresholds(Double(low), Double(high), wanted, Double(minimumStride)).map { Value($0) }
    }

    public init(data: [Value], desiredCount: Int? = nil, minimumStride: Value = 0) where Value: BinaryInteger {
        let low = data.min() ?? 0, high = data.max() ?? 0
        let wanted = desiredCount ?? defaultBinCount(data.count)
        thresholds = wholeThresholds(
            niceThresholds(Double(low), Double(high), wanted, Swift.max(Double(minimumStride), 1)),
            low...Swift.max(low, high))
    }

    public subscript(position: Int) -> ChartBinRange<Value> {
        return ChartBinRange(lowerBound: thresholds[position], upperBound: thresholds[position + 1],
                             isLast: position == endIndex - 1)
    }

    public func index(for value: Value) -> Int {
        let after = thresholds.firstIndex { $0 > value } ?? thresholds.count
        return Swift.min(Swift.max(after - 1, 0), Swift.max(endIndex - 1, 0))
    }

    public func index(after i: Int) -> Int { i + 1 }
    public var startIndex: Int { 0 }
    public var endIndex: Int { Swift.max(thresholds.count - 1, 0) }
}

extension NumberBins: Collection {
    public typealias Element = ChartBinRange<Value>
    public typealias Index = Int
    public typealias Indices = DefaultIndices<NumberBins<Value>>
    public typealias Iterator = IndexingIterator<NumberBins<Value>>
    public typealias SubSequence = Slice<NumberBins<Value>>
}

extension NumberBins: Equatable {}

/// The most bins made: a width far too small for its range would otherwise fill the memory.
private let mostBins = 10_000

private func evenThresholds(_ low: Double, _ high: Double, _ bins: Int) -> [Double] {
    // Weighted from both ends, so that a range wider than the largest number does not become endless.
    return (0...bins).map { low * (1 - Double($0) / Double(bins)) + high * (Double($0) / Double(bins)) }
}

private func steppedThresholds(_ size: Double, _ low: Double, _ high: Double) -> [Double] {
    guard size > 0, high >= low else { return [low, high] }
    let wanted = ((high - low) / size - 1e-9).rounded(.up)
    guard wanted <= Double(mostBins) else { return evenThresholds(low, high, mostBins) }
    let count = Swift.max(Int(wanted), 1)
    return (0...count).map { low + Double($0) * size }
}

/// The thresholds as whole numbers of the bins' own type.
///
/// A round step may pass what the type holds (260 in a `UInt8`); the bins then end with the range.
private func wholeThresholds<Value: BinaryInteger>(_ values: [Double], _ range: ClosedRange<Value>) -> [Value] {
    var result: [Value] = []
    for value in values {
        let fitting = Value(exactly: value.rounded())
        let whole = fitting ?? (value < Double(range.lowerBound) ? range.lowerBound : range.upperBound)
        if result.last != whole { result.append(whole) }
    }
    if result.count < 2 { result.append(range.upperBound) }
    return result
}

private func niceThresholds(_ low: Double, _ high: Double, _ desired: Int, _ smallest: Double) -> [Double] {
    guard high > low else { return [low, low + Swift.max(smallest, 1)] }
    let step = Swift.max(niceStep(high - low, intervals: Swift.max(desired, 1)), smallest)
    var first = (low / step).rounded(.down) * step
    var result = [first]
    while first < high - step * 1e-9, result.count < 10_000 {
        first += step
        result.append(first)
    }
    return result
}

/// Sturges' rule, the usual choice when nothing is asked for.
private func defaultBinCount(_ values: Int) -> Int {
    return values < 2 ? 1 : Int(Swift._log2(Double(values)).rounded(.up)) + 1
}

/// Bins of time that follow one after another.
public struct DateBins {
    public private(set) var thresholds: [Date]

    public init(thresholds: [Date]) { self.thresholds = thresholds.sorted() }

    public init(timeInterval: TimeInterval, range: ClosedRange<Date>) {
        thresholds = steppedThresholds(
            timeInterval, range.lowerBound.timeIntervalSinceReferenceDate,
            range.upperBound.timeIntervalSinceReferenceDate
        ).map { Date(timeIntervalSinceReferenceDate: $0) }
    }

    public init(
        unit: Calendar.Component, by stride: Int = 1, range: ClosedRange<Date>,
        calendar: Calendar = .autoupdatingCurrent
    ) {
        thresholds = calendarThresholds(range, DateStep(unit: unit, count: Swift.max(stride, 1)), calendar)
    }

    public init(range: ClosedRange<Date>, desiredCount: Int = 10, calendar: Calendar = .autoupdatingCurrent) {
        let step = DateStep.nice(range.upperBound.timeIntervalSince(range.lowerBound),
                                 intervals: Swift.max(desiredCount, 1))
        thresholds = calendarThresholds(range, step, calendar)
    }

    public init(data: [Date], desiredCount: Int? = nil, calendar: Calendar = .autoupdatingCurrent) {
        let low = data.min() ?? Date(), high = data.max() ?? low
        self.init(range: low...high, desiredCount: desiredCount ?? defaultBinCount(data.count), calendar: calendar)
    }

    public subscript(position: Int) -> ChartBinRange<Date> {
        return ChartBinRange(lowerBound: thresholds[position], upperBound: thresholds[position + 1],
                             isLast: position == endIndex - 1)
    }

    public func index(for value: Date) -> Int {
        let after = thresholds.firstIndex { $0 > value } ?? thresholds.count
        return Swift.min(Swift.max(after - 1, 0), Swift.max(endIndex - 1, 0))
    }

    public func index(after i: Int) -> Int { i + 1 }
    public var startIndex: Int { 0 }
    public var endIndex: Int { Swift.max(thresholds.count - 1, 0) }
}

extension DateBins: Collection {
    public typealias Element = ChartBinRange<Date>
    public typealias Index = Int
    public typealias Indices = DefaultIndices<DateBins>
    public typealias Iterator = IndexingIterator<DateBins>
    public typealias SubSequence = Slice<DateBins>
}

extension DateBins: Equatable {}

/// Calendar boundaries that enclose a range.
private func calendarThresholds(_ range: ClosedRange<Date>, _ step: DateStep, _ calendar: Calendar) -> [Date] {
    var current = step.anchor(range.lowerBound, calendar)
    var result = [current]
    while current <= range.upperBound, result.count < 10_000 {
        guard let next = step.after(current, calendar), next > current else { break }
        current = next
        result.append(current)
    }
    return result
}
