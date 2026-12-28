// What can be put on a map: `MapContent`, its builder, and the ways to group and repeat it.
//
// Used by programs that fill a `Map`, and by the map view, which gathers the elements.
// Uses SwiftUI's `ForEach` and `Group`, which hold map content too.
//
// Main parts, in order: the protocol, gathering elements, empty and erased content, choices and
// tuples, SwiftUI's groups, and the builder.

@_exported import MapKit
import Foundation
@_spi(Kits) import SwiftUI

@preconcurrency @MainActor public protocol MapContent {
    associatedtype Body: MapContent
    @MapContentBuilder @MainActor @preconcurrency var body: Self.Body { get }
    @MainActor @preconcurrency static func _makeMapContent(
        content: _GraphValue<Self>, inputs: _MapContentInputs
    ) -> _MapContentOutputs
    @MainActor @preconcurrency static func _mapContentCount(inputs: _MapContentInputs) -> Int?
}

public struct _MapContentInputs {}

public struct _MapContentOutputs {
    var elements: [MapElement] = []
}

extension MapContent {
    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<Self>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: mapElements(content.kitValue))
    }

    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return nil
    }
}

extension MapContent where Body == Never {
    @MainActor @preconcurrency public var body: Never { return fatalError("This map content has no body") }
}

/// Content that knows its elements itself; other content is made of its body.
@MainActor protocol MapLeaf {
    var elements: [MapElement] { get }
}

/// Everything `content` puts on the map, in order.
@MainActor func mapElements<Content: MapContent>(_ content: Content) -> [MapElement] {
    if let leaf = content as? any MapLeaf { return leaf.elements }
    if Content.Body.self == Never.self { return [] }
    return mapElements(content.body)
}

extension Never {
    public typealias MapContentValue = Never
}

extension Never: MapContent {
    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return 0
    }
}

@MainActor @preconcurrency public struct EmptyMapContent: MapContent, MapLeaf {
    @MainActor @preconcurrency public init() {}

    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<EmptyMapContent>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs()
    }

    public typealias Body = Never
    var elements: [MapElement] { return [] }
}

extension EmptyMapContent: Sendable {}

@MainActor @preconcurrency public struct AnyMapContent: MapContent, MapLeaf {
    private let made: @MainActor () -> [MapElement]

    @MainActor @preconcurrency public init<Content: MapContent>(_ base: Content) {
        made = { mapElements(base) }
    }

    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<AnyMapContent>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: content.kitValue.elements)
    }

    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return nil
    }

    public typealias Body = Never
    var elements: [MapElement] { return made() }
}

extension AnyMapContent: Sendable {}

@frozen public struct _ConditionalMapContent<TrueContent, FalseContent> {
    @usableFromInline
    @frozen internal enum Storage {
        case trueContent(TrueContent)
        case falseContent(FalseContent)
    }

    @usableFromInline internal let storage: Storage

    @usableFromInline
    internal init(trueContent: TrueContent, falseType: FalseContent.Type) { storage = .trueContent(trueContent) }

    @usableFromInline
    internal init(falseContent: FalseContent, trueType: TrueContent.Type) { storage = .falseContent(falseContent) }
}

extension _ConditionalMapContent: MapContent, MapLeaf where TrueContent: MapContent, FalseContent: MapContent {
    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<_ConditionalMapContent<TrueContent, FalseContent>>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: content.kitValue.elements)
    }

    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return nil
    }

    public typealias Body = Never

    var elements: [MapElement] {
        switch storage {
        case .trueContent(let content): return mapElements(content)
        case .falseContent(let content): return mapElements(content)
        }
    }
}

@frozen @MainActor @preconcurrency public struct TupleMapContent<T>: MapContent, MapLeaf {
    @MainActor @preconcurrency public var value: T

    @inlinable @MainActor @preconcurrency internal init(_ value: T) { self.value = value }

    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<TupleMapContent<T>>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: content.kitValue.elements)
    }

    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return nil
    }

    public typealias Body = Never

    var elements: [MapElement] {
        return Mirror(reflecting: value).children.flatMap { child -> [MapElement] in
            guard let part = child.value as? any MapContent else { return [] }
            return opened(part)
        }
    }
}

extension TupleMapContent: Sendable {}

@MainActor private func opened<Content: MapContent>(_ content: Content) -> [MapElement] {
    return mapElements(content)
}

extension Optional: MapContent where Wrapped: MapContent {
    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<Wrapped?>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: content.kitValue.map { mapElements($0) } ?? [])
    }

    public typealias Body = Never
}

extension Optional: MapLeaf where Wrapped: MapContent {
    var elements: [MapElement] { return map { mapElements($0) } ?? [] }
}

// MARK: SwiftUI's groups

extension Group: MapContent where Content: MapContent {
    public init(@MapContentBuilder content: () -> Content) {
        self.init(kitContent: content())
    }

    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<Group<Content>>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: mapElements(content.kitValue.kitContent))
    }

    @MainActor @preconcurrency public static func _mapContentCount(inputs: _MapContentInputs) -> Int? {
        return nil
    }
}

extension Group: MapLeaf where Content: MapContent {
    var elements: [MapElement] { return mapElements(kitContent) }
}

public protocol DynamicMapContent: MapContent {
    associatedtype Data: Collection
    var data: Self.Data { get }
}

extension ForEach: MapContent where Content: MapContent {
    @MainActor @preconcurrency public static func _makeMapContent(
        content: _GraphValue<ForEach<Data, ID, Content>>, inputs: _MapContentInputs
    ) -> _MapContentOutputs {
        return _MapContentOutputs(elements: repeated(content.kitValue))
    }

    public typealias Body = Never
}

extension ForEach: DynamicMapContent where Content: MapContent {}

extension ForEach: MapLeaf where Content: MapContent {
    var elements: [MapElement] { return repeated(self) }
}

/// The elements of each value, known by its identifier, which also serves as its tag.
@MainActor private func repeated<Data, ID, Content: MapContent>(_ list: ForEach<Data, ID, Content>) -> [MapElement] {
    return list.data.flatMap { value -> [MapElement] in
        let identifier = AnyHashable(list.kitIdentifier(value))
        return mapElements(list.content(value)).enumerated().map { offset, element in
            var element = element
            element.identity = [identifier, AnyHashable(offset)] + element.identity
            if element.tag == nil { element.tag = identifier }
            return element
        }
    }
}

extension ForEach where Content: MapContent {
    @MainActor public init(_ data: Data, @MapContentBuilder content: @escaping (Data.Element) -> Content)
    where ID == Data.Element.ID, Data.Element: Identifiable {
        self.init(kitData: data, identifier: { $0.id }, content: content)
    }

    @MainActor public init(
        _ data: Data, id: KeyPath<Data.Element, ID>, @MapContentBuilder content: @escaping (Data.Element) -> Content
    ) {
        self.init(kitData: data, identifier: { $0[keyPath: id] }, content: content)
    }

    @_semantics("swiftui.requires_constant_range")
    @MainActor public init(_ data: Range<Int>, @MapContentBuilder content: @escaping (Int) -> Content)
    where Data == Range<Int>, ID == Int {
        self.init(kitData: data, identifier: { $0 }, content: content)
    }
}

// MARK: The builder

@resultBuilder public struct MapContentBuilder {
    @_alwaysEmitIntoClient public static func buildExpression<Content>(_ content: Content) -> Content
    where Content: MapContent {
        content
    }

    @_alwaysEmitIntoClient public static func buildBlock() -> EmptyMapContent {
        EmptyMapContent()
    }

    @_alwaysEmitIntoClient public static func buildBlock<C>(_ content: C) -> C where C: MapContent {
        content
    }

    @_alwaysEmitIntoClient public static func buildIf<Content>(_ content: Content?) -> Content?
    where Content: MapContent {
        content
    }

    @_alwaysEmitIntoClient public static func buildEither<TrueContent, FalseContent>(
        first: TrueContent
    ) -> _ConditionalMapContent<TrueContent, FalseContent> where TrueContent: MapContent, FalseContent: MapContent {
        _ConditionalMapContent(trueContent: first, falseType: FalseContent.self)
    }

    @_alwaysEmitIntoClient public static func buildEither<TrueContent, FalseContent>(
        second: FalseContent
    ) -> _ConditionalMapContent<TrueContent, FalseContent> where TrueContent: MapContent, FalseContent: MapContent {
        _ConditionalMapContent(falseContent: second, trueType: TrueContent.self)
    }

    @_alwaysEmitIntoClient public static func buildLimitedAvailability(
        _ content: any MapContent
    ) -> some MapContent {
        AnyMapContent(content)
    }

    @_disfavoredOverload @_alwaysEmitIntoClient public static func buildBlock<each Content>(
        _ content: repeat each Content
    ) -> TupleMapContent<(repeat each Content)> where repeat each Content: MapContent {
        TupleMapContent((repeat each content))
    }
}
