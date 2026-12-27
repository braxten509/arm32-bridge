// Describes the marks and labels attached to a slider track.
//
// Used by slider initializers and slider tick builders.
// Uses view erasure for marks that carry a program-defined label.
//
// Main parts, in order: individual ticks, builder results, and repeated ticks.

import Foundation

public protocol SliderTickContent<Value> {
    associatedtype Value: BinaryFloatingPoint
    associatedtype Body: RandomAccessCollection where Body.Element == SliderTick<Value>
    var body: Body { get }
}

public struct SliderTick<Value: BinaryFloatingPoint>: SliderTickContent, Identifiable, Comparable {
    public typealias Body = [SliderTick<Value>]

    public struct ID: Hashable {
        let value: Value
    }

    let value: Value
    let label: AnyView?

    public init(_ value: Value) { (self.value, label) = (value, nil) }

    public init(_ value: Value, @ViewBuilder label: () -> some View) {
        (self.value, self.label) = (value, AnyView(label()))
    }

    public init(_ title: LocalizedStringKey, _ value: Value) { self.init(value) { Text(title) } }
    public init(_ title: LocalizedStringResource, _ value: Value) {
        self.init(value) { Text(verbatim: String(localized: title)) }
    }

    @_disfavoredOverload public init<Title: StringProtocol>(_ title: Title, _ value: Value) {
        self.init(value) { Text(title) }
    }

    public var body: Body { return [self] }
    public var id: ID { return ID(value: value) }

    public static func < (lhs: Self, rhs: Self) -> Bool { return lhs.value < rhs.value }
    public static func == (lhs: Self, rhs: Self) -> Bool { return lhs.value == rhs.value }
}

@frozen public struct TupleSliderTickContent<Value: BinaryFloatingPoint, Content>: SliderTickContent {
    public typealias TicksCollection = [SliderTick<Value>]
    public typealias Body = TicksCollection
    public var value: Content

    @usableFromInline internal init(_ value: Content) { self.value = value }

    public var body: Body {
        return Mirror(reflecting: value).children.flatMap { child in
            guard let content = child.value as? any SliderTickContent<Value> else { return Body() }
            return Array(content.body)
        }
    }
}

@resultBuilder public struct SliderTickBuilder<Value: BinaryFloatingPoint> {
    public static func buildBlock() -> some SliderTickContent<Value> {
        return TupleSliderTickContent<Value, Void>(())
    }

    public static func buildBlock(_ content: some SliderTickContent<Value>) -> some SliderTickContent<Value> {
        return content
    }

    public static func buildExpression(_ content: some SliderTickContent<Value>) -> some SliderTickContent<Value> {
        return content
    }

    public static func buildIf<Content: SliderTickContent>(_ content: Content?) -> Content?
    where Content.Value == Value {
        return content
    }

    public static func buildEither<First: SliderTickContent, Second: SliderTickContent>(first: First)
        -> _ConditionalContent<First, Second> where First.Value == Value, First.Body == Second.Body {
        return .init(storage: .trueContent(first))
    }

    public static func buildEither<First: SliderTickContent, Second: SliderTickContent>(second: Second)
        -> _ConditionalContent<First, Second> where First.Value == Value, First.Body == Second.Body {
        return .init(storage: .falseContent(second))
    }

    public static func buildBlock<Part0, Part1>(
        _ part0: Part0,
        _ part1: Part1
    ) -> some SliderTickContent<Value>
    where Part0: SliderTickContent, Part0.Value == Value,
          Part1: SliderTickContent, Part1.Value == Value {
        return TupleSliderTickContent<Value, (Part0, Part1)>((part0, part1))
    }

    public static func buildBlock<Part0, Part1, Part2>(
        _ part0: Part0,
        _ part1: Part1,
        _ part2: Part2
    ) -> some SliderTickContent<Value>
    where Part0: SliderTickContent, Part0.Value == Value,
          Part1: SliderTickContent, Part1.Value == Value,
          Part2: SliderTickContent, Part2.Value == Value {
        return TupleSliderTickContent<Value, (Part0, Part1, Part2)>((part0, part1, part2))
    }

    public static func buildBlock<Part0, Part1, Part2, Part3>(
        _ part0: Part0,
        _ part1: Part1,
        _ part2: Part2,
        _ part3: Part3
    ) -> some SliderTickContent<Value>
    where Part0: SliderTickContent, Part0.Value == Value,
          Part1: SliderTickContent, Part1.Value == Value,
          Part2: SliderTickContent, Part2.Value == Value,
          Part3: SliderTickContent, Part3.Value == Value {
        return TupleSliderTickContent<Value, (Part0, Part1, Part2, Part3)>((part0, part1, part2, part3))
    }

    public static func buildBlock<Part0, Part1, Part2, Part3, Part4>(
        _ part0: Part0,
        _ part1: Part1,
        _ part2: Part2,
        _ part3: Part3,
        _ part4: Part4
    ) -> some SliderTickContent<Value>
    where Part0: SliderTickContent, Part0.Value == Value,
          Part1: SliderTickContent, Part1.Value == Value,
          Part2: SliderTickContent, Part2.Value == Value,
          Part3: SliderTickContent, Part3.Value == Value,
          Part4: SliderTickContent, Part4.Value == Value {
        return TupleSliderTickContent<Value, (Part0, Part1, Part2, Part3, Part4)>((part0, part1, part2, part3, part4))
    }

    public static func buildBlock<Part0, Part1, Part2, Part3, Part4, Part5>(
        _ part0: Part0,
        _ part1: Part1,
        _ part2: Part2,
        _ part3: Part3,
        _ part4: Part4,
        _ part5: Part5
    ) -> some SliderTickContent<Value>
    where Part0: SliderTickContent, Part0.Value == Value,
          Part1: SliderTickContent, Part1.Value == Value,
          Part2: SliderTickContent, Part2.Value == Value,
          Part3: SliderTickContent, Part3.Value == Value,
          Part4: SliderTickContent, Part4.Value == Value,
          Part5: SliderTickContent, Part5.Value == Value {
        return TupleSliderTickContent<Value, (Part0, Part1, Part2, Part3, Part4, Part5)>(
            (part0, part1, part2, part3, part4, part5)
        )
    }

    public static func buildBlock<Part0, Part1, Part2, Part3, Part4, Part5, Part6>(
        _ part0: Part0,
        _ part1: Part1,
        _ part2: Part2,
        _ part3: Part3,
        _ part4: Part4,
        _ part5: Part5,
        _ part6: Part6
    ) -> some SliderTickContent<Value>
    where Part0: SliderTickContent, Part0.Value == Value,
          Part1: SliderTickContent, Part1.Value == Value,
          Part2: SliderTickContent, Part2.Value == Value,
          Part3: SliderTickContent, Part3.Value == Value,
          Part4: SliderTickContent, Part4.Value == Value,
          Part5: SliderTickContent, Part5.Value == Value,
          Part6: SliderTickContent, Part6.Value == Value {
        return TupleSliderTickContent<Value, (Part0, Part1, Part2, Part3, Part4, Part5, Part6)>(
            (part0, part1, part2, part3, part4, part5, part6)
        )
    }

    public static func buildBlock<Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7>(
        _ part0: Part0,
        _ part1: Part1,
        _ part2: Part2,
        _ part3: Part3,
        _ part4: Part4,
        _ part5: Part5,
        _ part6: Part6,
        _ part7: Part7
    ) -> some SliderTickContent<Value>
    where Part0: SliderTickContent, Part0.Value == Value,
          Part1: SliderTickContent, Part1.Value == Value,
          Part2: SliderTickContent, Part2.Value == Value,
          Part3: SliderTickContent, Part3.Value == Value,
          Part4: SliderTickContent, Part4.Value == Value,
          Part5: SliderTickContent, Part5.Value == Value,
          Part6: SliderTickContent, Part6.Value == Value,
          Part7: SliderTickContent, Part7.Value == Value {
        return TupleSliderTickContent<Value, (Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7)>(
            (part0, part1, part2, part3, part4, part5, part6, part7)
        )
    }

    public static func buildBlock<Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8>(
        _ part0: Part0,
        _ part1: Part1,
        _ part2: Part2,
        _ part3: Part3,
        _ part4: Part4,
        _ part5: Part5,
        _ part6: Part6,
        _ part7: Part7,
        _ part8: Part8
    ) -> some SliderTickContent<Value>
    where Part0: SliderTickContent, Part0.Value == Value,
          Part1: SliderTickContent, Part1.Value == Value,
          Part2: SliderTickContent, Part2.Value == Value,
          Part3: SliderTickContent, Part3.Value == Value,
          Part4: SliderTickContent, Part4.Value == Value,
          Part5: SliderTickContent, Part5.Value == Value,
          Part6: SliderTickContent, Part6.Value == Value,
          Part7: SliderTickContent, Part7.Value == Value,
          Part8: SliderTickContent, Part8.Value == Value {
        return TupleSliderTickContent<Value, (Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8)>(
            (part0, part1, part2, part3, part4, part5, part6, part7, part8)
        )
    }

    public static func buildBlock<Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9>(
        _ part0: Part0,
        _ part1: Part1,
        _ part2: Part2,
        _ part3: Part3,
        _ part4: Part4,
        _ part5: Part5,
        _ part6: Part6,
        _ part7: Part7,
        _ part8: Part8,
        _ part9: Part9
    ) -> some SliderTickContent<Value>
    where Part0: SliderTickContent, Part0.Value == Value,
          Part1: SliderTickContent, Part1.Value == Value,
          Part2: SliderTickContent, Part2.Value == Value,
          Part3: SliderTickContent, Part3.Value == Value,
          Part4: SliderTickContent, Part4.Value == Value,
          Part5: SliderTickContent, Part5.Value == Value,
          Part6: SliderTickContent, Part6.Value == Value,
          Part7: SliderTickContent, Part7.Value == Value,
          Part8: SliderTickContent, Part8.Value == Value,
          Part9: SliderTickContent, Part9.Value == Value {
        return TupleSliderTickContent<Value, (Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9)>(
            (part0, part1, part2, part3, part4, part5, part6, part7, part8, part9)
        )
    }
}

extension _ConditionalContent: SliderTickContent
where TrueContent: SliderTickContent, FalseContent: SliderTickContent, TrueContent.Body == FalseContent.Body {
    public typealias Value = TrueContent.Value

    public var body: TrueContent.Body {
        switch storage {
        case let .trueContent(value): return value.body
        case let .falseContent(value): return value.body
        }
    }
}

extension Optional: SliderTickContent where Wrapped: SliderTickContent {
    public typealias TicksCollection = [SliderTick<Wrapped.Value>]
    // An optional gesture has a `Value` and a `Body` of its own.
    @_implements(SliderTickContent, Value) public typealias _TickValue = Wrapped.Value
    @_implements(SliderTickContent, Body) public typealias _TickBody = TicksCollection

    public var body: TicksCollection {
        guard let value = self else { return [] }
        return Array(value.body)
    }
}

public struct SliderTickContentForEach<Data: RandomAccessCollection, ID: Hashable, Content: SliderTickContent>:
    SliderTickContent
{
    public typealias Value = Content.Value
    public typealias Body = [SliderTick<Value>]

    private let data: Data
    private let content: (Data.Element) -> Content

    nonisolated public init(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @SliderTickBuilder<Value> content: @escaping (Data.Element) -> Content
    ) where Data.Element == Value {
        (self.data, self.content) = (data, content)
    }

    nonisolated public init(
        _ data: Data, @SliderTickBuilder<Value> content: @escaping (Data.Element) -> Content
    ) where Data.Element == Value, Value: Identifiable, ID == Value.ID {
        (self.data, self.content) = (data, content)
    }

    nonisolated public init(
        _ data: Range<Int>, @SliderTickBuilder<Value> content: @escaping (Int) -> Content
    ) where Data == Range<Int>, ID == Int {
        (self.data, self.content) = (data, content)
    }

    public var body: Body { return data.flatMap { content($0).body } }
}
