// What can be put inside a chart, and how the chart gathers the marks out of it.
//
// Used by every mark and plot, by programs' own chart content and by the chart view.
// Uses MarkRecord of mark_record.swift.
//
// Main parts, in order: the protocols, their inputs and outputs, containers that only pass content on.

import Foundation
import SwiftUI

/// Something that draws marks in a chart.
@_typeEraser(AnyChartContent)
@preconcurrency @MainActor
public protocol ChartContent {
    associatedtype Body: ChartContent
    @ChartContentBuilder @MainActor @preconcurrency var body: Body { get }

    static func _layoutChartContent(_ content: Self, _ inputs: _ChartContentLayoutInputs)
    static func _renderChartContent(
        _ content: Self, _ inputs: _ChartContentRenderInputs
    ) -> _ChartContentRenderOutputs
    static func _makeChartContent(
        content: _GraphValue<Self>, inputs: _ChartContentInputs
    ) -> _ChartContentOutputs
    static func _chartContentCount(inputs: _ChartContentInputs) -> Int?
    static func _collectChartContent(
        content: Self, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs
}

/// Chart content made from one element of a collection after another.
public protocol VectorizedChartContent<DataElement>: ChartContent {
    associatedtype DataElement
}

public struct _ChartContentLayoutInputs {}
public struct _ChartContentRenderInputs {}
public struct _ChartContentRenderOutputs {}
public struct _ChartContentInputs {}
public struct _ChartContentOutputs {}
public struct _ChartContentCollectInputs {}

public struct _ChartContentCollectOutputs {
    var marks: [MarkRecord] = []
}

extension ChartContent {
    public static func _layoutChartContent(_ content: Self, _ inputs: _ChartContentLayoutInputs) {}

    public static func _renderChartContent(
        _ content: Self, _ inputs: _ChartContentRenderInputs
    ) -> _ChartContentRenderOutputs {
        return _ChartContentRenderOutputs()
    }

    public static func _makeChartContent(
        content: _GraphValue<Self>, inputs: _ChartContentInputs
    ) -> _ChartContentOutputs {
        return _ChartContentOutputs()
    }

    public static func _chartContentCount(inputs: _ChartContentInputs) -> Int? { nil }

    /// A program's own content is what its body says.
    public static func _collectChartContent(
        content: Self, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return Body._collectChartContent(content: content.body, inputs: inputs)
    }

    /// The builders keep this beside each part; this library asks the part itself.
    @usableFromInline
    nonisolated static var conformanceToChartContent: UnsafeRawPointer {
        return unsafeBitCast(Self.self as Any.Type, to: UnsafeRawPointer.self)
    }
}

extension ChartContent where Body == Never {
    public var body: Never { fatalError("\(Self.self) has no body") }
}

/// The marks of any content.
@MainActor
func marks<Content: ChartContent>(of content: Content) -> [MarkRecord] {
    return Content._collectChartContent(content: content, inputs: _ChartContentCollectInputs()).marks
}

/// Content that is its marks already.
struct MarkList: ChartContent {
    typealias Body = Never
    var records: [MarkRecord]

    static func _collectChartContent(
        content: MarkList, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: content.records)
    }
}

extension Never: ChartContent {
    public static func _collectChartContent(
        content: Never, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        fatalError("There is no such content.")
    }
}

extension EmptyView: ChartContent {
    public static func _collectChartContent(
        content: EmptyView, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs()
    }
}

extension Optional: ChartContent where Wrapped: ChartContent {
    public var body: Never { fatalError("optional content has no body") }

    public static func _collectChartContent(
        content: Wrapped?, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: content.map { marks(of: $0) } ?? [])
    }
}

extension _ConditionalContent: ChartContent where TrueContent: ChartContent, FalseContent: ChartContent {
    public var body: Never { fatalError("conditional content has no body") }

    public static func _collectChartContent(
        content: _ConditionalContent<TrueContent, FalseContent>, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        switch content.storage {
        case .trueContent(let shown): return _ChartContentCollectOutputs(marks: marks(of: shown))
        case .falseContent(let shown): return _ChartContentCollectOutputs(marks: marks(of: shown))
        }
    }
}

extension TupleContent: ChartContent where repeat each Content: ChartContent {
    public static func _collectChartContent(
        content: TupleContent<repeat each Content>, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        var all: [MarkRecord] = []
        for part in repeat each content.content { all += marks(of: part) }
        return _ChartContentCollectOutputs(marks: all)
    }
}

extension ForEach: ChartContent where Content: ChartContent {
    public var body: Never { fatalError("repeated content has no body") }

    public static func _collectChartContent(
        content: ForEach<Data, ID, Content>, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        var all: [MarkRecord] = []
        for element in content.data { all += marks(of: content.content(element)) }
        return _ChartContentCollectOutputs(marks: all)
    }
}

extension ForEach where ID == Data.Element.ID, Content: ChartContent, Data.Element: Identifiable {
    @usableFromInline
    nonisolated init(_ data: Data, @ChartContentBuilder content: @escaping (Data.Element) -> Content) {
        self = chartRows(data, id: \Data.Element.id, content: content)
    }
}

extension ForEach where Content: ChartContent {
    @usableFromInline
    nonisolated init(
        _ data: Data, id: KeyPath<Data.Element, ID>, @ChartContentBuilder content: @escaping (Data.Element) -> Content
    ) {
        self = chartRows(data, id: id, content: content)
    }
}

/// A row that shows nothing, which stands in while a ForEach of marks is made.
private struct NoRow: View {
    var body: EmptyView { EmptyView() }
}

/// A ForEach over chart content, which SwiftUI offers for views alone.
///
/// A ForEach names its content type only in what its closure returns, so it can be made for a view, take
/// that type's name and then be given its real closure.
func chartRows<Data: RandomAccessCollection, ID: Hashable, Content>(
    _ data: Data, id: KeyPath<Data.Element, ID>, content: @escaping (Data.Element) -> Content
) -> ForEach<Data, ID, Content> {
    let plain = ForEach<Data, ID, NoRow>(data, id: id) { _ in NoRow() }
    var rows = unsafeBitCast(plain, to: ForEach<Data, ID, Content>.self)
    rows.content = content
    return rows
}

/// A group of marks that modifiers change together.
public struct Plot<Content: ChartContent>: ChartContent {
    public typealias Body = Never
    let content: Content

    nonisolated public init(@ChartContentBuilder content: () -> Content) { self.content = content() }

    public static func _collectChartContent(
        content: Plot<Content>, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: marks(of: content.content))
    }
}

/// Any chart content behind one type.
@frozen
public struct AnyChartContent: ChartContent {
    public typealias Body = Never
    @usableFromInline let storage: any ChartContent

    @inlinable nonisolated public init(_ content: any ChartContent) { self.storage = content }
    @inlinable nonisolated public init(erasing content: some ChartContent) { self.init(content) }

    public static func _collectChartContent(
        content: AnyChartContent, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return _ChartContentCollectOutputs(marks: marks(of: content.storage))
    }
}

/// How a modifier of chart content says what it does.
public protocol _ChartContentModifier {
    associatedtype Body: _ChartContentModifier
    var body: Body { get }

    static func _makeChartContent(
        modifier: _GraphValue<Self>, inputs: _ChartContentInputs,
        body: @escaping (_ChartContentInputs) -> _ChartContentOutputs
    ) -> _ChartContentOutputs
    static func _collectChartContent(
        modifier: Self, inputs: _ChartContentCollectInputs,
        body: (_ChartContentCollectInputs) -> _ChartContentCollectOutputs
    ) -> _ChartContentCollectOutputs
}

extension _ChartContentModifier {
    public static func _makeChartContent(
        modifier: _GraphValue<Self>, inputs: _ChartContentInputs,
        body: @escaping (_ChartContentInputs) -> _ChartContentOutputs
    ) -> _ChartContentOutputs {
        return body(inputs)
    }

    public static func _collectChartContent(
        modifier: Self, inputs: _ChartContentCollectInputs,
        body: (_ChartContentCollectInputs) -> _ChartContentCollectOutputs
    ) -> _ChartContentCollectOutputs {
        return body(inputs)
    }
}

extension _ChartContentModifier where Body == Never {
    public var body: Never { fatalError("\(Self.self) has no body") }
}

extension Never: _ChartContentModifier {}

/// The one kind of change this library makes to marks.
struct MarkChange: _ChartContentModifier {
    typealias Body = Never
    let change: (inout MarkRecord) -> Void

    static func _collectChartContent(
        modifier: MarkChange, inputs: _ChartContentCollectInputs,
        body: (_ChartContentCollectInputs) -> _ChartContentCollectOutputs
    ) -> _ChartContentCollectOutputs {
        var outputs = body(inputs)
        for index in outputs.marks.indices { modifier.change(&outputs.marks[index]) }
        return outputs
    }
}

@usableFromInline
@MainActor
struct ChartModifiedContent<Content, Modifier> {
    @usableFromInline var content: Content
    @usableFromInline var modifier: Modifier

    @usableFromInline
    init(content: Content, modifier: Modifier) {
        self.content = content
        self.modifier = modifier
    }
}

extension ChartModifiedContent: ChartContent where Content: ChartContent, Modifier: _ChartContentModifier {
    @usableFromInline typealias Body = Never

    @usableFromInline
    static func _collectChartContent(
        content: ChartModifiedContent<Content, Modifier>, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        return Modifier._collectChartContent(modifier: content.modifier, inputs: inputs) { _ in
            _ChartContentCollectOutputs(marks: marks(of: content.content))
        }
    }
}

extension ChartContent {
    @usableFromInline
    func modifier<M: _ChartContentModifier>(_ modifier: M) -> ChartModifiedContent<Self, M> {
        return ChartModifiedContent(content: self, modifier: modifier)
    }

    /// Changes every mark of this content.
    nonisolated func changingMarks(_ change: @escaping (inout MarkRecord) -> Void) -> ChangedContent<Self> {
        return ChangedContent(content: self, change: change)
    }
}

/// Content with a change to its marks.
struct ChangedContent<Content: ChartContent>: ChartContent {
    typealias Body = Never
    let content: Content
    let change: (inout MarkRecord) -> Void

    nonisolated init(content: Content, change: @escaping (inout MarkRecord) -> Void) {
        self.content = content
        self.change = change
    }

    static func _collectChartContent(
        content: ChangedContent<Content>, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        var all = marks(of: content.content)
        for index in all.indices { content.change(&all[index]) }
        return _ChartContentCollectOutputs(marks: all)
    }
}

/// Vectorized content with a change that may read each mark's own element.
struct ChangedVectorizedContent<Content: VectorizedChartContent>: VectorizedChartContent {
    typealias Body = Never
    typealias DataElement = Content.DataElement
    let content: Content
    let change: (inout MarkRecord, Content.DataElement) -> Void

    nonisolated init(content: Content, change: @escaping (inout MarkRecord, Content.DataElement) -> Void) {
        self.content = content
        self.change = change
    }

    static func _collectChartContent(
        content: ChangedVectorizedContent<Content>, inputs: _ChartContentCollectInputs
    ) -> _ChartContentCollectOutputs {
        var all = marks(of: content.content)
        for index in all.indices {
            if let element = all[index].element as? Content.DataElement { content.change(&all[index], element) }
        }
        return _ChartContentCollectOutputs(marks: all)
    }
}

extension VectorizedChartContent {
    nonisolated func changingElements(
        _ change: @escaping (inout MarkRecord, DataElement) -> Void
    ) -> ChangedVectorizedContent<Self> {
        return ChangedVectorizedContent(content: self, change: change)
    }
}
