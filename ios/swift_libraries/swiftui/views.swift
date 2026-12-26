// SwiftUI's `View`, and the views that only hold others: groups, choices, lists and layers.
//
// Used by every program's views and by `UIHostingController`. Uses `Node` to keep what was made, and
// `Item` for its place on the screen.
//
// Main parts, in order: `View`, `ViewBuilder`, views without a picture of their own, layers, lists,
// plain colors and `GeometryReader`.

import UIKit

@preconcurrency
@MainActor
public protocol View {
    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs
    nonisolated static func _makeViewList(view: _GraphValue<Self>, inputs: _ViewListInputs) -> _ViewListOutputs
    nonisolated static func _viewListCount(inputs: _ViewListCountInputs) -> Int?
    associatedtype Body: View
    @ViewBuilder
    var body: Body { get }
}

extension View {
    /// Makes a program's own view: its properties are connected, then its body is made below it.
    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            var connected = view.value
            node.isPicky = true
            connectProperties(of: &connected, to: node)
            return make(node.reading { connected.body }, 0, inputs)
        }
    }

    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return _ViewListOutputs() }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? { return nil }
}

extension View where Body == Never {
    public var body: Never { fatalError("\(Self.self) has no body") }
}

extension Never: View {
    public typealias Body = Never
    public var body: Never { fatalError("nothing is no view") }
}

@resultBuilder
public struct ViewBuilder {
    public static func buildBlock() -> EmptyView { return EmptyView() }
    public static func buildBlock<Content: View>(_ content: Content) -> Content { return content }
    public static func buildBlock<Part0: View, Part1: View>(
        _ part0: Part0, _ part1: Part1
    ) -> TupleView<(Part0, Part1)> { return .init((part0, part1)) }
    public static func buildBlock<Part0: View, Part1: View, Part2: View>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2
    ) -> TupleView<(Part0, Part1, Part2)> { return .init((part0, part1, part2)) }
    public static func buildBlock<Part0: View, Part1: View, Part2: View, Part3: View>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3
    ) -> TupleView<(Part0, Part1, Part2, Part3)> { return .init((part0, part1, part2, part3)) }
    public static func buildBlock<Part0: View, Part1: View, Part2: View, Part3: View, Part4: View>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4
    ) -> TupleView<(Part0, Part1, Part2, Part3, Part4)> { return .init((part0, part1, part2, part3, part4)) }
    public static func buildBlock<Part0: View, Part1: View, Part2: View, Part3: View, Part4: View, Part5: View>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5
    ) -> TupleView<(Part0, Part1, Part2, Part3, Part4, Part5)> { return .init((part0, part1, part2, part3, part4, part5)) }
    public static func buildBlock<Part0: View, Part1: View, Part2: View, Part3: View, Part4: View, Part5: View, Part6: View>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6
    ) -> TupleView<(Part0, Part1, Part2, Part3, Part4, Part5, Part6)> { return .init((part0, part1, part2, part3, part4, part5, part6)) }
    public static func buildBlock<Part0: View, Part1: View, Part2: View, Part3: View, Part4: View, Part5: View, Part6: View, Part7: View>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6, _ part7: Part7
    ) -> TupleView<(Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7)> { return .init((part0, part1, part2, part3, part4, part5, part6, part7)) }
    public static func buildBlock<Part0: View, Part1: View, Part2: View, Part3: View, Part4: View, Part5: View, Part6: View, Part7: View, Part8: View>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6, _ part7: Part7, _ part8: Part8
    ) -> TupleView<(Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8)> { return .init((part0, part1, part2, part3, part4, part5, part6, part7, part8)) }
    public static func buildBlock<Part0: View, Part1: View, Part2: View, Part3: View, Part4: View, Part5: View, Part6: View, Part7: View, Part8: View, Part9: View>(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6, _ part7: Part7, _ part8: Part8, _ part9: Part9
    ) -> TupleView<(Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9)> { return .init((part0, part1, part2, part3, part4, part5, part6, part7, part8, part9)) }
    public static func buildIf<Content: View>(_ content: Content?) -> Content? { return content }
    public static func buildEither<First: View, Second: View>(
        first: First
    ) -> _ConditionalContent<First, Second> { return .init(storage: .trueContent(first)) }
    public static func buildEither<First: View, Second: View>(
        second: Second
    ) -> _ConditionalContent<First, Second> { return .init(storage: .falseContent(second)) }
}

@frozen
nonisolated public struct EmptyView: View {
    @inlinable
    nonisolated public init() {}
    public typealias Body = Never
    public static func _makeView(view: _GraphValue<EmptyView>, inputs: _ViewInputs) -> _ViewOutputs { return .none }
}

/// The items of several made views, one after another.
private func joined(_ outputs: [_ViewOutputs]) -> _ViewOutputs {
    return _ViewOutputs { outputs.flatMap { $0.items() } }
}

@frozen
nonisolated public struct TupleView<Views>: View {
    public var value: Views
    @inlinable
    nonisolated public init(_ value: Views) { self.value = value }
    public typealias Body = Never

    public static func _makeView(view: _GraphValue<TupleView<Views>>, inputs: _ViewInputs) -> _ViewOutputs {
        var value = view.value.value
        // A "tuple" of one is that one itself.
        if let only = value as? any View { return joined([make(only, 0, inputs)]) }
        return withUnsafePointer(to: &value) { tuple in
            joined(
                fields(of: Views.self).enumerated().compactMap { index, field in
                    guard let kind = field.type as? any View.Type else { return nil }
                    return made(kind, at: UnsafeRawPointer(tuple) + field.offset, index, inputs)
                })
        }
    }

    private static func made<Content: View>(
        _ kind: Content.Type, at address: UnsafeRawPointer, _ index: Int, _ inputs: _ViewInputs
    ) -> _ViewOutputs {
        return make(address.assumingMemoryBound(to: Content.self).pointee, index, inputs)
    }
}

/// What newer programs hold several views in.
@frozen
public struct TupleContent<each Content> {
    public var content: (repeat each Content)
    public init(_ content: (repeat each Content)) { self.content = content }
}

extension TupleContent: View where repeat each Content: View {
    public typealias Body = Never
    nonisolated public static func _makeView(
        view: _GraphValue<TupleContent<repeat each Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        var outputs: [_ViewOutputs] = []
        for part in repeat each view.value.content { outputs.append(make(part, outputs.count, inputs)) }
        return joined(outputs)
    }
}

extension Optional: View where Wrapped: View {
    public typealias Body = Never
    nonisolated public static func _makeView(
        view: _GraphValue<Wrapped?>, inputs: _ViewInputs
    ) -> _ViewOutputs { return view.value.map { make($0, 0, inputs) } ?? .none }
}

@frozen
public struct _ConditionalContent<TrueContent, FalseContent> {
    @frozen
    public enum Storage {
        case trueContent(TrueContent)
        case falseContent(FalseContent)
    }
    public let storage: Storage
}

extension _ConditionalContent: View where TrueContent: View, FalseContent: View {
    public typealias Body = Never
    nonisolated public static func _makeView(
        view: _GraphValue<_ConditionalContent<TrueContent, FalseContent>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        switch view.value.storage {
        case let .trueContent(content): return make(content, 0, inputs)
        case let .falseContent(content): return make(content, 1, inputs)
        }
    }
}

@usableFromInline
internal class AnyViewStorageBase {
    func made(_ inputs: _ViewInputs) -> _ViewOutputs { return .none }
}

private final class AnyViewStorage<Content: View>: AnyViewStorageBase {
    private let view: Content
    init(_ view: Content) { self.view = view }
    override func made(_ inputs: _ViewInputs) -> _ViewOutputs { return make(view, 0, inputs) }
}

@frozen
nonisolated public struct AnyView: View {
    @usableFromInline
    internal var storage: AnyViewStorageBase
    public typealias Body = Never

    nonisolated public init<Content: View>(_ view: Content) {
        storage = (view as? AnyView)?.storage ?? AnyViewStorage(view)
    }

    nonisolated public init?(_fromValue value: Any) {
        guard let view = value as? any View else { return nil }
        self.init(view)
    }

    public static func _makeView(view: _GraphValue<AnyView>, inputs: _ViewInputs) -> _ViewOutputs {
        return view.value.storage.made(inputs)
    }
}

@frozen
public struct Group<Content> {
    @usableFromInline
    package var content: Content
}

extension Group: View where Content: View {
    public typealias Body = Never
    @inlinable
    nonisolated public init(@ViewBuilder content: () -> Content) { self.content = content() }
    nonisolated public static func _makeView(
        view: _GraphValue<Group<Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs { return make(view.value.content, 0, inputs) }
}

public struct ForEach<Data: RandomAccessCollection, ID: Hashable, Content> {
    public var data: Data
    public var content: (Data.Element) -> Content
    let identifier: (Data.Element) -> ID
}

extension ForEach {
    /// Apple moved this one between two of its libraries, which its full name still tells.
    @usableFromInline
    @_silgen_name("$s7SwiftUI7ForEachVAAE6create_2id7contentACyxq_q0_Gx_s7KeyPathCy7ElementQzq_Gq0_AKctFZ")
    static func create(
        _ data: Data, id: KeyPath<Data.Element, ID>, content: @escaping (Data.Element) -> Content
    ) -> ForEach<Data, ID, Content> {
        return ForEach(data: data, content: content, identifier: { $0[keyPath: id] })
    }
}

extension ForEach: View where Content: View {
    public typealias Body = Never

    nonisolated public init(
        _ data: Data, id: KeyPath<Data.Element, ID>, @ViewBuilder content: @escaping (Data.Element) -> Content
    ) {
        self = .create(data, id: id, content: content)
    }

    nonisolated public static func _makeView(
        view: _GraphValue<ForEach<Data, ID, Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let list = view.value
        return joined(
            list.data.map { element in
                make(inputs.node.reading { list.content(element) }, list.identifier(element), inputs)
            })
    }
}

extension ForEach where ID == Data.Element.ID, Content: View, Data.Element: Identifiable {
    nonisolated public init(_ data: Data, @ViewBuilder content: @escaping (Data.Element) -> Content) {
        self.init(data: data, content: content, identifier: { $0.id })
    }
}

extension ForEach where Data == Range<Int>, ID == Int, Content: View {
    nonisolated public init(_ data: Range<Int>, @ViewBuilder content: @escaping (Int) -> Content) {
        self.init(data: data, content: content, identifier: { $0 })
    }
}

public protocol _VariadicView_Root {
    static var _viewListOptions: Int { get }
}

extension _VariadicView_Root {
    public static var _viewListOptions: Int { return 0 }
}

public enum _VariadicView {
    public typealias Root = _VariadicView_Root

    /// A way to lay out, with the views it is for.
    @frozen
    public struct Tree<Root: _VariadicView_Root, Content> {
        public var root: Root
        public var content: Content

        @inlinable
        public init(_ root: Root, @ViewBuilder content: () -> Content) {
            self.root = root
            self.content = content()
        }
    }
}

@frozen
nonisolated public struct _ZStackLayout: _VariadicView_Root {
    public var alignment: Alignment
    @inlinable
    nonisolated public init(alignment: Alignment = .center) { self.alignment = alignment }
}

@frozen
nonisolated public struct ZStack<Content: View>: View {
    @usableFromInline
    package var _tree: _VariadicView.Tree<_ZStackLayout, Content>
    public typealias Body = Never

    @inlinable
    nonisolated public init(alignment: Alignment = .center, @ViewBuilder content: () -> Content) {
        _tree = .init(_ZStackLayout(alignment: alignment)) { content() }
    }

    public static func _makeView(view: _GraphValue<ZStack<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        let tree = view.value._tree
        let made = make(tree.content, 0, inputs)
        return _ViewOutputs { [layered(made.items(), tree.root.alignment)] }
    }
}

/// The room a view was given.
public struct GeometryProxy {
    let rectangle: CGRect

    public var size: CGSize { return rectangle.size }
    public var safeAreaInsets: EdgeInsets { return EdgeInsets() }
}

@frozen
nonisolated public struct GeometryReader<Content: View>: View {
    public var content: (GeometryProxy) -> Content
    public typealias Body = Never

    @inlinable
    nonisolated public init(@ViewBuilder content: @escaping (GeometryProxy) -> Content) { self.content = content }

    /// The content is made when the room is known, and again whenever that changes.
    public static func _makeView(view: _GraphValue<GeometryReader<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        let node = inputs.node
        let content = view.value.content
        var room: CGRect?
        var outputs = _ViewOutputs.none
        node.keep(0)
        return _ViewOutputs {
            [
                Item(
                    size: { $0.replacingUnspecifiedDimensions() },
                    place: { rectangle, look, host in
                        if room != rectangle {
                            room = rectangle
                            outputs = make(node.reading { content(GeometryProxy(rectangle: rectangle)) }, 0, inputs)
                        }
                        layered(outputs.items(), .topLeading).place(rectangle, look, host)
                    })
            ]
        }
    }
}
