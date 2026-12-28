// What can be put inside a three dimensional chart, and how the chart gathers it.
//
// Used by programs' own 3D content, by the 3D marks and by Chart3D.
// Uses the holders of content_builders.swift.
//
// Main parts, in order: Chart3DContent, the gathered solid, the holders, the builder, modifiers.

import Foundation
import Spatial
import SwiftUI
import simd

/// Something that draws in a three dimensional chart.
@preconcurrency @MainActor
public protocol Chart3DContent {
    associatedtype Body: Chart3DContent
    @Chart3DContentBuilder @MainActor @preconcurrency var body: Body { get }

    static func _makeChart3DContent(
        content: _GraphValue<Self>, inputs: _Chart3DContentInputs
    ) -> _Chart3DContentOutputs
}

public struct _Chart3DContentInputs {}
public struct _Chart3DContentOutputs {}

extension Chart3DContent {
    public static func _makeChart3DContent(
        content: _GraphValue<Self>, inputs: _Chart3DContentInputs
    ) -> _Chart3DContentOutputs {
        return _Chart3DContentOutputs()
    }

    public static func _chart3DContentCount(inputs: _Chart3DContentInputs) -> Int? { nil }
}

extension Chart3DContent where Body == Never {
    public var body: Never { fatalError("\(Self.self) has no body") }
}

/// One thing to draw in the cube.
struct Solid {
    enum Kind { case point, rectangle, rule, surface }

    var kind: Kind
    var x: Channel?
    var y: Channel?
    var z: Channel?
    /// The height of a surface over the floor.
    var function: (@Sendable (Double, Double) -> Double)?
    var names: (x: Text, y: Text, z: Text)?
    var style: AnyShapeStyle?
    var styleBy: Channel?
    var surfaceStyle: _Chart3DResolvedSurfaceStyle?
    var symbol: BasicChart3DSymbolShape.Form?
    var rotation: Rotation3D?
    var size: CGFloat?
    var metalness: Double?
    var roughness: Double?
    var opacity: Double?

    init(_ kind: Kind) { self.kind = kind }
}

/// This library's own 3D content says what it is made of.
@MainActor
protocol SolidDescribing {
    var solids: [Solid] { get }
}

@MainActor
func solids<Content: Chart3DContent>(of content: Content) -> [Solid] {
    if let own = content as? any SolidDescribing { return own.solids }
    if Content.Body.self == Never.self { return [] }
    return solids(of: content.body)
}

extension Never: Chart3DContent {}

extension Optional: Chart3DContent where Wrapped: Chart3DContent {}
extension Optional: SolidDescribing where Wrapped: Chart3DContent {
    var solids: [Solid] { map { Charts.solids(of: $0) } ?? [] }
}

extension BuilderEmpty: Chart3DContent {}
extension BuilderEmpty: SolidDescribing {
    var solids: [Solid] { [] }
}

extension BuilderConditional: Chart3DContent where TrueContent: Chart3DContent, FalseContent: Chart3DContent {}
extension BuilderConditional: SolidDescribing where TrueContent: Chart3DContent, FalseContent: Chart3DContent {
    var solids: [Solid] {
        switch storage {
        case .trueContent(let shown): return Charts.solids(of: shown)
        case .falseContent(let shown): return Charts.solids(of: shown)
        }
    }
}

extension BuilderTuple: Chart3DContent where repeat each T: Chart3DContent {}
extension BuilderTuple: SolidDescribing where repeat each T: Chart3DContent {
    var solids: [Solid] {
        var all: [Solid] = []
        for part in repeat each elements { all += Charts.solids(of: part) }
        return all
    }
}

extension ForEach: Chart3DContent where Content: Chart3DContent {}
extension ForEach: SolidDescribing where Content: Chart3DContent {
    var solids: [Solid] {
        var all: [Solid] = []
        for element in data { all += Charts.solids(of: content(element)) }
        return all
    }
}

extension ForEach where Content: Chart3DContent {
    @_disfavoredOverload
    nonisolated public init(
        _ data: Data, @Chart3DContentBuilder content: @escaping (Data.Element) -> Content
    ) where ID == Data.Element.ID, Data.Element: Identifiable {
        self = chartRows(data, id: \Data.Element.id, content: content)
    }

    @_disfavoredOverload
    nonisolated public init(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @Chart3DContentBuilder content: @escaping (Data.Element) -> Content
    ) {
        self = chartRows(data, id: id, content: content)
    }
}

/// Builds 3D chart content out of the statements of a closure.
@resultBuilder
public struct Chart3DContentBuilder {
    @_alwaysEmitIntoClient
    public static func buildExpression<Content: Chart3DContent>(_ expression: Content) -> Content { expression }

    @_alwaysEmitIntoClient public static func buildBlock() -> some Chart3DContent { BuilderEmpty() }

    @_alwaysEmitIntoClient
    public static func buildBlock<Content: Chart3DContent>(_ components: Content) -> Content { components }

    @_alwaysEmitIntoClient @_disfavoredOverload
    public static func buildBlock<each Content: Chart3DContent>(
        _ content: repeat each Content
    ) -> some Chart3DContent {
        BuilderTuple(elements: (repeat each content))
    }

    @_alwaysEmitIntoClient
    public static func buildLimitedAvailability<Content: Chart3DContent>(
        _ components: Content
    ) -> some Chart3DContent {
        components
    }

    @_alwaysEmitIntoClient
    public static func buildOptional<Content: Chart3DContent>(_ component: Content) -> Content { component }

    @_alwaysEmitIntoClient
    public static func buildEither<C1: Chart3DContent, C2: Chart3DContent>(
        first component: C1
    ) -> BuilderConditional<C1, C2> {
        BuilderConditional<C1, C2>(storage: .trueContent(component))
    }

    @_alwaysEmitIntoClient
    public static func buildEither<C1: Chart3DContent, C2: Chart3DContent>(
        second component: C2
    ) -> BuilderConditional<C1, C2> {
        BuilderConditional<C1, C2>(storage: .falseContent(component))
    }
}

/// How a modifier of 3D content says what it does.
public protocol _Chart3DContentModifier {
    associatedtype Body: _Chart3DContentModifier
    var body: Body { get }

    static func _makeChart3DContent(
        modifier: _GraphValue<Self>, inputs: _Chart3DContentInputs,
        body: @escaping (_Chart3DContentInputs) -> _Chart3DContentOutputs
    ) -> _Chart3DContentOutputs
    static func _chart3DContentCount(
        inputs: _Chart3DContentInputs, body: @escaping (_Chart3DContentInputs) -> Int?
    ) -> Int?
}

extension _Chart3DContentModifier {
    public static func _makeChart3DContent(
        modifier: _GraphValue<Self>, inputs: _Chart3DContentInputs,
        body: @escaping (_Chart3DContentInputs) -> _Chart3DContentOutputs
    ) -> _Chart3DContentOutputs {
        return body(inputs)
    }

    public static func _chart3DContentCount(
        inputs: _Chart3DContentInputs, body: @escaping (_Chart3DContentInputs) -> Int?
    ) -> Int? {
        return body(inputs)
    }
}

extension _Chart3DContentModifier where Body == Never {
    public var body: Never { fatalError("\(Self.self) has no body") }
}

extension Never: _Chart3DContentModifier {}

/// The one kind of change this library makes to solids.
struct SolidChange: _Chart3DContentModifier {
    typealias Body = Never
    let change: (inout Solid) -> Void
}

/// The solids of some content with a modifier's change made to them.
@MainActor
private func changed(_ solids: [Solid], by modifier: Any) -> [Solid] {
    var all = solids
    if let changing = modifier as? SolidChange {
        for index in all.indices { changing.change(&all[index]) }
    }
    return all
}

extension Chart3DContent {
    /// Whether styles by value are taken from the whole plot, not from each solid's own bounds.
    nonisolated public func alignsMarkStylesWithPlotArea(_ aligns: Bool = true) -> some Chart3DContent {
        changingSolids { _ in }
    }

    nonisolated public func opacity(_ value: Double) -> some Chart3DContent {
        changingSolids { $0.opacity = $0.opacity ?? value }
    }
}

extension ModifiedContent: Chart3DContent where Content: Chart3DContent, Modifier: _Chart3DContentModifier {
    public var body: Never { fatalError("modified 3D content has no body") }
}

extension ModifiedContent: SolidDescribing where Content: Chart3DContent, Modifier: _Chart3DContentModifier {
    var solids: [Solid] { changed(Charts.solids(of: content), by: modifier) }
}

extension Chart3DContent {
    @usableFromInline
    func modifier<M: _Chart3DContentModifier>(_ modifier: M) -> some Chart3DContent {
        return ChangedSolids(content: self, modifier: modifier)
    }

    nonisolated func changingSolids(_ change: @escaping (inout Solid) -> Void) -> ChangedSolids<Self> {
        return ChangedSolids(content: self, modifier: SolidChange(change: change))
    }
}

struct ChangedSolids<Content: Chart3DContent>: Chart3DContent, SolidDescribing {
    typealias Body = Never
    let content: Content
    let modifier: any _Chart3DContentModifier

    nonisolated init(content: Content, modifier: any _Chart3DContentModifier) {
        self.content = content
        self.modifier = modifier
    }

    var solids: [Solid] { changed(Charts.solids(of: content), by: modifier) }
}
