// SwiftUI's `View`, and the views that only hold others: groups, choices, lists and layers.
//
// Used by every program's views and by `UIHostingController`. Uses `Node` to keep what was made, and
// `Item` for its place on the screen.
//
// Main parts, in order: `View`, `ViewBuilder`, several views in one, optional ones and choices, views of
// any kind, and groups.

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
        return makeBody(view.value, inputs)
    }

    nonisolated static func makeBody(_ view: Self, _ inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            var connected = view
            node.isPicky = true
            connectProperties(of: &connected, to: node)
            return make(node.reading { connected.body }, 0, inputs)
        }
    }

    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs)) }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? { return nil }
}

extension View where Self: Animatable {
    /// The same; that its numbers can move, `make` has already seen to.
    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return makeBody(view.value, inputs)
    }
    nonisolated public static func _makeViewList(
        view: _GraphValue<Self>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs)) }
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
    ) -> TupleView<(Part0, Part1, Part2, Part3, Part4, Part5)> {
        return .init((part0, part1, part2, part3, part4, part5))
    }
    public static func buildBlock<
        Part0: View, Part1: View, Part2: View, Part3: View, Part4: View, Part5: View, Part6: View
    >(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6
    ) -> TupleView<(Part0, Part1, Part2, Part3, Part4, Part5, Part6)> {
        return .init((part0, part1, part2, part3, part4, part5, part6))
    }
    public static func buildBlock<
        Part0: View, Part1: View, Part2: View, Part3: View, Part4: View, Part5: View, Part6: View, Part7: View
    >(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6,
        _ part7: Part7
    ) -> TupleView<(Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7)> {
        return .init((part0, part1, part2, part3, part4, part5, part6, part7))
    }
    public static func buildBlock<
        Part0: View, Part1: View, Part2: View, Part3: View, Part4: View, Part5: View, Part6: View, Part7: View,
        Part8: View
    >(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6,
        _ part7: Part7, _ part8: Part8
    ) -> TupleView<(Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8)> {
        return .init((part0, part1, part2, part3, part4, part5, part6, part7, part8))
    }
    public static func buildBlock<
        Part0: View, Part1: View, Part2: View, Part3: View, Part4: View, Part5: View, Part6: View, Part7: View,
        Part8: View, Part9: View
    >(
        _ part0: Part0, _ part1: Part1, _ part2: Part2, _ part3: Part3, _ part4: Part4, _ part5: Part5, _ part6: Part6,
        _ part7: Part7, _ part8: Part8, _ part9: Part9
    ) -> TupleView<(Part0, Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9)> {
        return .init((part0, part1, part2, part3, part4, part5, part6, part7, part8, part9))
    }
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
    @MainActor
    @preconcurrency
    public var body: Never { return fatalError("nothing has no body") }
    public static func _makeView(view: _GraphValue<EmptyView>, inputs: _ViewInputs) -> _ViewOutputs { return .none }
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
        if let only = value as? any View { return listed(only, 0, inputs) }
        return withUnsafePointer(to: &value) { tuple in
            .joined(
                fields(of: Views.self).enumerated().compactMap { index, field in
                    guard let kind = field.type as? any View.Type else { return nil }
                    return made(kind, at: UnsafeRawPointer(tuple) + field.offset, index, inputs)
                })
        }
    }

    private static func made<Content: View>(
        _ kind: Content.Type, at address: UnsafeRawPointer, _ index: Int, _ inputs: _ViewInputs
    ) -> _ViewOutputs {
        return listed(address.assumingMemoryBound(to: Content.self).pointee, index, inputs)
    }
}

/// What newer programs hold several views in.
@frozen
public struct TupleContent<each Content> {
    public var content: (repeat each Content)
    public init(_ content: (repeat each Content)) { self.content = content }
    public var body: Never { return fatalError("several views have no body") }
}

extension TupleContent: View where repeat each Content: View {
    public typealias Body = Never
    nonisolated public static func _makeView(
        view: _GraphValue<TupleContent<repeat each Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        var outputs: [_ViewOutputs] = []
        for part in repeat each view.value.content { outputs.append(listed(part, outputs.count, inputs)) }
        return .joined(outputs)
    }
}

extension Optional: View where Wrapped: View {
    public typealias Body = Never
    nonisolated public static func _makeView(
        view: _GraphValue<Wrapped?>, inputs: _ViewInputs
    ) -> _ViewOutputs { return comings(view.value.map { [coming($0, 0, inputs)] } ?? [], inputs) }
}

@frozen
public struct _ConditionalContent<TrueContent, FalseContent> {
    @frozen
    public enum Storage {
        case trueContent(TrueContent)
        case falseContent(FalseContent)
    }
    public let storage: Storage

    init(_ storage: Storage) { self.storage = storage }
    /// Also for the kits beside SwiftUI that build content of two kinds of their own.
    @_spi(Kits) public init(storage: Storage) { self.init(storage) }
}

extension _ConditionalContent: View where TrueContent: View, FalseContent: View {
    public typealias Body = Never
    nonisolated public static func _makeView(
        view: _GraphValue<_ConditionalContent<TrueContent, FalseContent>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        switch view.value.storage {
        case let .trueContent(content): return comings([coming(content, 0, inputs)], inputs)
        case let .falseContent(content): return comings([coming(content, 1, inputs)], inputs)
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
    override func made(_ inputs: _ViewInputs) -> _ViewOutputs { return comings([coming(view, 0, inputs)], inputs) }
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

    init(_content: Content) { content = _content }

    /// For the kits beside SwiftUI whose content can be grouped too.
    @_spi(Kits) public init(kitContent: Content) { content = kitContent }
    @_spi(Kits) public var kitContent: Content { return content }
}

extension Group: View where Content: View {
    public typealias Body = Never
    @inlinable
    nonisolated public init(@ViewBuilder content: () -> Content) { self.content = content() }
    nonisolated public static func _makeView(
        view: _GraphValue<Group<Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs { return listed(view.value.content, 0, inputs) }
}

// MARK: Which of them are lists

extension EmptyView: ListShaped { static var isList: Bool { return true } }
extension TupleView: ListShaped { static var isList: Bool { return true } }
extension TupleContent: ListShaped { static var isList: Bool { return true } }
extension Optional: ListShaped { static var isList: Bool { return SwiftUI.isList(Wrapped.self) } }
extension _ConditionalContent: ListShaped {
    static var isList: Bool { return SwiftUI.isList(TrueContent.self) || SwiftUI.isList(FalseContent.self) }
}
extension Group: ListShaped { static var isList: Bool { return SwiftUI.isList(Content.self) } }
extension ModifiedContent: ListShaped { static var isList: Bool { return SwiftUI.isList(Content.self) } }
