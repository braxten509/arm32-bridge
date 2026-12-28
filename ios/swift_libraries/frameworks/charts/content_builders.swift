// What the result builders of charts and axes hold several parts in, and the builder of chart content.
//
// Used by the program's own builder closures, whose code calls these, and by this library's collecting.
// Uses the protocols of chart_content.swift and axis_protocols.swift.
//
// Main parts, in order: the holders, their conformances as chart content, ChartContentBuilder, ViewBuilder's
// ways of building chart content.

import Foundation
import SwiftUI

@usableFromInline
@frozen
struct BuilderEmpty {
    @inlinable init() {}
}

/// One of two branches of an `if`.
@frozen
public struct BuilderConditional<TrueContent, FalseContent> {
    @usableFromInline
    @frozen
    enum Storage {
        case trueContent(TrueContent)
        case falseContent(FalseContent)
    }

    @usableFromInline let storage: Storage

    @inlinable init(storage: Storage) { self.storage = storage }
}

@usableFromInline
@frozen
struct BuilderPair<T0, T1> {
    @usableFromInline let first: T0
    @usableFromInline let firstConformance: UnsafeRawPointer
    @usableFromInline let second: T1
    @usableFromInline let secondConformance: UnsafeRawPointer
}

@usableFromInline
@frozen
struct BuilderTuple<each T> {
    @usableFromInline var elements: (repeat each T)
    @inlinable init(elements: (repeat each T)) { self.elements = elements }
}

extension BuilderEmpty: Sendable {}
extension BuilderEmpty: BitwiseCopyable {}

extension BuilderEmpty: ChartContent {
    @usableFromInline typealias Body = Never
    @usableFromInline var body: Never { fatalError("nothing has no body") }

    @usableFromInline
    static func _collectChartContent(
        content: BuilderEmpty, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs()
    }
}

extension BuilderConditional: ChartContent where TrueContent: ChartContent, FalseContent: ChartContent {
    public typealias Body = Never
    public static func _collectChartContent(
        content: BuilderConditional<TrueContent, FalseContent>, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        switch content.storage {
        case .trueContent(let shown): return _ChartContentCollectOutputs(marks: marks(of: shown))
        case .falseContent(let shown): return _ChartContentCollectOutputs(marks: marks(of: shown))
        }
    }
}

extension BuilderPair: ChartContent where T0: ChartContent, T1: ChartContent {
    @usableFromInline typealias Body = Never
    @usableFromInline var body: Never { fatalError("a pair has no body") }

    @inlinable nonisolated init(_ first: T0, _ second: T1) {
        self.first = first
        self.firstConformance = T0.conformanceToChartContent
        self.second = second
        self.secondConformance = T1.conformanceToChartContent
    }

    @usableFromInline
    static func _collectChartContent(
        content: BuilderPair<T0, T1>, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: marks(of: content.first) + marks(of: content.second))
    }
}

extension BuilderTuple: ChartContent where repeat each T: ChartContent {
    @usableFromInline typealias Body = Never
    @inlinable var body: Never { fatalError() }

    @usableFromInline
    static func _collectChartContent(
        content: BuilderTuple<repeat each T>, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        var all: [MarkRecord] = []
        for part in repeat each content.elements { all += marks(of: part) }
        return _ChartContentCollectOutputs(marks: all)
    }
}

/// Builds chart content out of the statements of a closure.
@resultBuilder
public struct ChartContentBuilder {
    @_alwaysEmitIntoClient public static func buildBlock() -> some ChartContent { BuilderEmpty() }

    @_alwaysEmitIntoClient
    public static func buildPartialBlock<T: ChartContent>(first content: T) -> T { return content }

    @_alwaysEmitIntoClient
    public static func buildPartialBlock(
        accumulated: some ChartContent, next: some ChartContent
    ) -> some ChartContent {
        return BuilderPair(accumulated, next)
    }

    @_alwaysEmitIntoClient public static func buildBlock<C: ChartContent>(_ content: C) -> C { return content }

    @_alwaysEmitIntoClient @_disfavoredOverload
    public static func buildBlock<each C: ChartContent>(_ content: repeat each C) -> some ChartContent {
        return BuilderTuple(elements: (repeat each content))
    }

    @_alwaysEmitIntoClient public static func buildIf<T: ChartContent>(_ content: T?) -> T? { return content }

    @_alwaysEmitIntoClient
    public static func buildEither<T1: ChartContent, T2: ChartContent>(first: T1) -> BuilderConditional<T1, T2> {
        return .init(storage: .trueContent(first))
    }

    @_alwaysEmitIntoClient
    public static func buildEither<T1: ChartContent, T2: ChartContent>(second: T2) -> BuilderConditional<T1, T2> {
        return .init(storage: .falseContent(second))
    }

    @_alwaysEmitIntoClient
    public static func buildLimitedAvailability(_ content: some ChartContent) -> AnyChartContent {
        AnyChartContent(content)
    }

    @_alwaysEmitIntoClient
    public static func buildExpression<Content: ChartContent>(_ content: Content) -> Content { content }
}

extension ViewBuilder {
    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func buildBlock() -> some ChartContent { BuilderEmpty() }

    @_alwaysEmitIntoClient @_disfavoredOverload
    public static func buildBlock<each C: ChartContent>(_ content: repeat each C) -> AnyChartContent {
        return buildTuple(repeat each content)
    }

    @_alwaysEmitIntoClient
    static func buildTuple<each C: ChartContent>(_ content: repeat each C) -> AnyChartContent {
        return AnyChartContent(BuilderTuple(elements: (repeat each content)))
    }

    @_alwaysEmitIntoClient
    static func buildPairs<each C: ChartContent>(_ content: repeat each C) -> AnyChartContent {
        var isEmpty = true
        var result = AnyChartContent(BuilderEmpty())
        for mark in repeat each content {
            if isEmpty {
                result = .init(mark)
                isEmpty = false
                continue
            }
            result = .init(BuilderPair(result, mark))
        }
        return result
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public static func buildLimitedAvailability(_ content: some ChartContent) -> AnyChartContent {
        AnyChartContent(content)
    }

    @_alwaysEmitIntoClient
    public static func buildEither<T1: ChartContent, T2: ChartContent>(first: T1) -> BuilderConditional<T1, T2> {
        return .init(storage: .trueContent(first))
    }

    @_alwaysEmitIntoClient
    public static func buildEither<T1: ChartContent, T2: ChartContent>(second: T2) -> BuilderConditional<T1, T2> {
        return .init(storage: .falseContent(second))
    }

    @_alwaysEmitIntoClient
    public static func buildEither(first: Never) -> _ConditionalContent<Never, Never> { fatalError() }

    @_alwaysEmitIntoClient
    public static func buildEither(second: Never) -> _ConditionalContent<Never, Never> { fatalError() }
}
