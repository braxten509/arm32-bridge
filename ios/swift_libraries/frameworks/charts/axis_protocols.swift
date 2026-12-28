// What an axis is made of: the protocols of axis content and axis marks, their holders and builders.
//
// Used by AxisMarks and the grid lines, ticks and labels, and by the chart's axis modifiers.
// Uses the holders of content_builders.swift and the specs of axis_marks.swift.
//
// Main parts, in order: AxisContent, its holders and builder, AxisMark, its holders and builder.

import Foundation
import SwiftUI

/// Something that describes an axis.
@_typeEraser(AnyAxisContent)
public protocol AxisContent {
    static func _makeAxisContent(_ content: Self, _ inputs: _AxisContentInputs) -> _AxisContentOutputs
}

public struct _AxisContentInputs {}
public struct _AxisContentOutputs {}

/// This library's own axis content says what it draws.
protocol AxisDescribing {
    var axisSpecs: [AxisMarksSpec] { get }
}

/// The same for the marks on an axis.
protocol AxisMarkDescribing {
    func pieces() -> [AxisPiece]
}

func axisSpecs(of content: Any) -> [AxisMarksSpec] {
    return (content as? any AxisDescribing)?.axisSpecs ?? []
}

func axisPieces(of mark: Any) -> [AxisPiece] {
    return (mark as? any AxisMarkDescribing)?.pieces() ?? []
}

extension AxisContent {
    public static func _makeAxisContent(_ content: Self, _ inputs: _AxisContentInputs) -> _AxisContentOutputs {
        return _AxisContentOutputs()
    }

    @usableFromInline
    static var conformanceToAxisContent: UnsafeRawPointer {
        return unsafeBitCast(Self.self as Any.Type, to: UnsafeRawPointer.self)
    }
}

extension Never: AxisContent {}

/// Any axis content behind one type.
@frozen
public struct AnyAxisContent: AxisContent {
    @usableFromInline let storage: any AxisContent

    @inlinable public init(_ content: any AxisContent) { storage = content }
    @inlinable public init(erasing content: some AxisContent) { self.init(content) }
}

extension AnyAxisContent: AxisDescribing {
    var axisSpecs: [AxisMarksSpec] { Charts.axisSpecs(of: storage) }
}

extension Optional: AxisContent where Wrapped: AxisContent {}
extension Optional: AxisDescribing {
    var axisSpecs: [AxisMarksSpec] { map { Charts.axisSpecs(of: $0) } ?? [] }
}

extension BuilderConditional: AxisContent where TrueContent: AxisContent, FalseContent: AxisContent {}
extension BuilderConditional: AxisDescribing {
    var axisSpecs: [AxisMarksSpec] {
        switch storage {
        case .trueContent(let shown): return Charts.axisSpecs(of: shown)
        case .falseContent(let shown): return Charts.axisSpecs(of: shown)
        }
    }
}

extension BuilderEmpty: AxisContent {}
extension BuilderEmpty: AxisDescribing {
    var axisSpecs: [AxisMarksSpec] { [] }
}

extension BuilderPair: AxisContent where T0: AxisContent, T1: AxisContent {
    @inlinable nonisolated init(_ first: T0, _ second: T1) {
        self.first = first
        self.firstConformance = T0.conformanceToAxisContent
        self.second = second
        self.secondConformance = T1.conformanceToAxisContent
    }
}
extension BuilderPair: AxisDescribing {
    var axisSpecs: [AxisMarksSpec] { Charts.axisSpecs(of: first) + Charts.axisSpecs(of: second) }
}

extension BuilderTuple: AxisContent where repeat each T: AxisContent {}
extension BuilderTuple: AxisDescribing {
    var axisSpecs: [AxisMarksSpec] {
        var all: [AxisMarksSpec] = []
        for part in repeat each elements { all += Charts.axisSpecs(of: part) }
        return all
    }
}

/// Builds axis content out of the statements of a closure.
@resultBuilder
public struct AxisContentBuilder {
    @_alwaysEmitIntoClient public static func buildBlock() -> some AxisContent { BuilderEmpty() }

    @_alwaysEmitIntoClient
    public static func buildPartialBlock<T: AxisContent>(first content: T) -> T { content }

    @_alwaysEmitIntoClient
    public static func buildPartialBlock(
        accumulated: some AxisContent, next: some AxisContent
    ) -> some AxisContent {
        BuilderPair(accumulated, next)
    }

    @_alwaysEmitIntoClient public static func buildBlock<T: AxisContent>(_ content: T) -> T { content }

    @_alwaysEmitIntoClient @_disfavoredOverload
    public static func buildBlock<each T: AxisContent>(_ content: repeat each T) -> some AxisContent {
        BuilderTuple(elements: (repeat each content))
    }

    @_alwaysEmitIntoClient public static func buildIf<T: AxisContent>(_ content: T?) -> T? { content }

    @_alwaysEmitIntoClient
    public static func buildEither<T1: AxisContent, T2: AxisContent>(first: T1) -> BuilderConditional<T1, T2> {
        .init(storage: .trueContent(first))
    }

    @_alwaysEmitIntoClient
    public static func buildEither<T1: AxisContent, T2: AxisContent>(second: T2) -> BuilderConditional<T1, T2> {
        .init(storage: .falseContent(second))
    }

    @_alwaysEmitIntoClient
    public static func buildLimitedAvailability<Content: AxisContent>(_ content: Content) -> AnyAxisContent {
        AnyAxisContent(content)
    }

    @_alwaysEmitIntoClient
    public static func buildExpression<Content: AxisContent>(_ content: Content) -> Content { content }
}

/// Something drawn at one value of an axis.
@_typeEraser(AnyAxisMark)
public protocol AxisMark {
    static func _layoutAxisMark(_ content: Self, _ inputs: _AxisMarkLayoutInputs)
    static func _renderAxisMark(_ content: Self, _ inputs: _AxisMarkRenderInputs) -> _AxisMarkRenderOutputs
    static func _collectAxisMark(_ content: Self, _ inputs: _AxisMarkCollectInputs) -> _AxisMarkCollectOutputs
}

public struct _AxisMarkCollectInputs {}
public struct _AxisMarkCollectOutputs {}
public struct _AxisMarkLayoutInputs {}
public struct _AxisMarkRenderInputs {}
public struct _AxisMarkRenderOutputs {}

extension AxisMark {
    public static func _layoutAxisMark(_ content: Self, _ inputs: _AxisMarkLayoutInputs) {}

    public static func _renderAxisMark(
        _ content: Self, _ inputs: _AxisMarkRenderInputs
    ) -> _AxisMarkRenderOutputs {
        return _AxisMarkRenderOutputs()
    }

    public static func _collectAxisMark(
        _ content: Self, _ inputs: _AxisMarkCollectInputs
    ) -> _AxisMarkCollectOutputs {
        return _AxisMarkCollectOutputs()
    }

    @usableFromInline
    static var conformanceToAxisMark: UnsafeRawPointer {
        return unsafeBitCast(Self.self as Any.Type, to: UnsafeRawPointer.self)
    }
}

extension Never: AxisMark {}

/// Any axis mark behind one type.
@frozen
public struct AnyAxisMark: AxisMark {
    @usableFromInline let storage: any AxisMark

    @inlinable public init(_ content: any AxisMark) { storage = content }
    @inlinable public init(erasing content: some AxisMark) { self.init(content) }
}

extension AnyAxisMark: AxisMarkDescribing {
    func pieces() -> [AxisPiece] { axisPieces(of: storage) }
}

extension Optional: AxisMark where Wrapped: AxisMark {}
extension Optional: AxisMarkDescribing {
    func pieces() -> [AxisPiece] { map { axisPieces(of: $0) } ?? [] }
}

extension BuilderEmpty: AxisMark {}
extension BuilderEmpty: AxisMarkDescribing {
    func pieces() -> [AxisPiece] { [] }
}

extension BuilderConditional: AxisMark where TrueContent: AxisMark, FalseContent: AxisMark {}
extension BuilderConditional: AxisMarkDescribing {
    func pieces() -> [AxisPiece] {
        switch storage {
        case .trueContent(let shown): return axisPieces(of: shown)
        case .falseContent(let shown): return axisPieces(of: shown)
        }
    }
}

extension BuilderPair: AxisMark where T0: AxisMark, T1: AxisMark {
    @inlinable nonisolated init(_ first: T0, _ second: T1) {
        self.first = first
        self.firstConformance = T0.conformanceToAxisMark
        self.second = second
        self.secondConformance = T1.conformanceToAxisMark
    }
}
extension BuilderPair: AxisMarkDescribing {
    func pieces() -> [AxisPiece] { axisPieces(of: first) + axisPieces(of: second) }
}

extension BuilderTuple: AxisMark where repeat each T: AxisMark {}
extension BuilderTuple: AxisMarkDescribing {
    func pieces() -> [AxisPiece] {
        var all: [AxisPiece] = []
        for part in repeat each elements { all += axisPieces(of: part) }
        return all
    }
}

/// Builds axis marks out of the statements of a closure.
@resultBuilder
public struct AxisMarkBuilder {
    @_alwaysEmitIntoClient public static func buildBlock() -> some AxisMark { BuilderEmpty() }

    @_alwaysEmitIntoClient
    public static func buildPartialBlock<T: AxisMark>(first content: T) -> T { return content }

    @_alwaysEmitIntoClient
    public static func buildPartialBlock(accumulated: some AxisMark, next: some AxisMark) -> some AxisMark {
        BuilderPair(accumulated, next)
    }

    @_alwaysEmitIntoClient public static func buildBlock<T: AxisMark>(_ content: T) -> T { content }

    @_alwaysEmitIntoClient @_disfavoredOverload
    public static func buildBlock<each T: AxisMark>(_ content: repeat each T) -> some AxisMark {
        BuilderTuple(elements: (repeat each content))
    }

    @_alwaysEmitIntoClient public static func buildIf<T: AxisMark>(_ content: T?) -> T? { return content }

    @_alwaysEmitIntoClient
    public static func buildEither<T1: AxisMark, T2: AxisMark>(first: T1) -> BuilderConditional<T1, T2> {
        return .init(storage: .trueContent(first))
    }

    @_alwaysEmitIntoClient
    public static func buildEither<T1: AxisMark, T2: AxisMark>(second: T2) -> BuilderConditional<T1, T2> {
        return .init(storage: .falseContent(second))
    }

    @_alwaysEmitIntoClient
    public static func buildLimitedAvailability<Content: AxisMark>(_ content: Content) -> AnyAxisMark {
        return AnyAxisMark(content)
    }

    @_alwaysEmitIntoClient
    public static func buildExpression<Content: AxisMark>(_ content: Content) -> Content { content }
}
