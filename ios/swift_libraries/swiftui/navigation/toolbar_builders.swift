// Collects items from toolbar builders, choices, and groups.
//
// Used by toolbar calls with more than one item.
// Uses the same tuple and conditional values as the view builder.
//
// Main parts, in order: builder calls, tuple storage, groups, and availability storage.

@resultBuilder
public struct ToolbarContentBuilder {
    public static func buildBlock() -> EmptyView { return EmptyView() }
    public static func buildExpression<Content: ToolbarContent>(_ content: Content) -> Content { return content }
    public static func buildExpression<Content: CustomizableToolbarContent>(_ content: Content) -> Content {
        return content
    }
    public static func buildBlock<Content: ToolbarContent>(_ content: Content) -> some ToolbarContent {
        return content
    }
    public static func buildBlock<Content: CustomizableToolbarContent>(
        _ content: Content
    ) -> some CustomizableToolbarContent { return content }

    public static func buildBlock<each Content: ToolbarContent>(
        _ content: repeat each Content
    ) -> TupleContent<repeat each Content> { return TupleContent((repeat each content)) }

    public static func buildIf<Content: ToolbarContent>(_ content: Content?) -> Content? { return content }
    public static func buildIf<Content: CustomizableToolbarContent>(_ content: Content?) -> Content? { return content }

    public static func buildEither<First: ToolbarContent, Second: ToolbarContent>(
        first: First
    ) -> _ConditionalContent<First, Second> { return .init(storage: .trueContent(first)) }

    public static func buildEither<First: ToolbarContent, Second: ToolbarContent>(
        second: Second
    ) -> _ConditionalContent<First, Second> { return .init(storage: .falseContent(second)) }

    public static func buildEither<First: CustomizableToolbarContent, Second: CustomizableToolbarContent>(
        first: First
    ) -> _ConditionalContent<First, Second> { return .init(storage: .trueContent(first)) }

    public static func buildEither<First: CustomizableToolbarContent, Second: CustomizableToolbarContent>(
        second: Second
    ) -> _ConditionalContent<First, Second> { return .init(storage: .falseContent(second)) }

    public static func buildLimitedAvailability<Content: ToolbarContent>(
        _ content: Content
    ) -> LimitedAvailabilityToolbarContent { return .init(erasing: content) }
}

nonisolated public struct TupleToolbarContent<Value>: ToolbarContent, CustomizableToolbarContent {
    private let value: Value
    public init(_ value: Value) { self.value = value }
    public var body: Never { return fatalError("A tuple of toolbar items has no body") }

    public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        var items: [NavigationToolbarItem] = []
        for child in Mirror(reflecting: content.value.value).children {
            if let part = child.value as? any ToolbarContent { items += toolbarItems(part, inputs) }
        }
        return _ToolbarOutputs(items: items)
    }

    public static func _makeContent(
        content: _GraphValue<Self>, inputs: _GraphInputs, resolved: inout _ToolbarItemList
    ) {
        resolved.items += _makeToolbar(content: content, inputs: .init(environment: inputs.environment)).items
    }
}

func toolbarItems<Content: ToolbarContent>(_ content: Content, _ inputs: _ToolbarInputs) -> [NavigationToolbarItem] {
    return Content._makeToolbar(content: _GraphValue(content), inputs: inputs).items
}

extension TupleContent: ToolbarContent where repeat each Content: ToolbarContent {
    nonisolated public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        var items: [NavigationToolbarItem] = []
        for child in repeat each content.value.content { items += toolbarItems(child, inputs) }
        return _ToolbarOutputs(items: items)
    }
}

extension TupleContent: CustomizableToolbarContent where repeat each Content: CustomizableToolbarContent {}

extension _ConditionalContent: ToolbarContent where TrueContent: ToolbarContent, FalseContent: ToolbarContent {
    nonisolated public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        switch content.value.storage {
        case let .trueContent(first): return _ToolbarOutputs(items: toolbarItems(first, inputs))
        case let .falseContent(second): return _ToolbarOutputs(items: toolbarItems(second, inputs))
        }
    }
}

extension _ConditionalContent: CustomizableToolbarContent
where TrueContent: CustomizableToolbarContent, FalseContent: CustomizableToolbarContent {}

extension Optional: ToolbarContent where Wrapped: ToolbarContent {
    nonisolated public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        return _ToolbarOutputs(items: content.value.map { toolbarItems($0, inputs) } ?? [])
    }
}

extension Optional: CustomizableToolbarContent where Wrapped: CustomizableToolbarContent {}

extension Group: ToolbarContent where Content: ToolbarContent {
    nonisolated public init(@ToolbarContentBuilder content: () -> Content) { self.init(_content: content()) }

    nonisolated public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        return _ToolbarOutputs(items: toolbarItems(content.value.content, inputs))
    }

    nonisolated public static func _makeContent(
        content: _GraphValue<Self>, inputs: _GraphInputs, resolved: inout _ToolbarItemList
    ) {
        resolved.items += _makeToolbar(content: content, inputs: .init(environment: inputs.environment)).items
    }
}

extension Group: CustomizableToolbarContent where Content: CustomizableToolbarContent {}

extension ForEach: ToolbarContent where Content: ToolbarContent {
    nonisolated public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        let group = content.value
        return _ToolbarOutputs(items: group.data.flatMap { element in
            let identity = String(reflecting: group.identifier(element))
            return toolbarItems(group.content(element), inputs).enumerated().map { offset, item in
                var item = item
                item.identity = identity + ":" + (item.identity ?? String(offset))
                return item
            }
        })
    }
}

extension ForEach: CustomizableToolbarContent where Content: CustomizableToolbarContent {}

public class LimitedAvailabilityToolbarContentStorageBase {
    let make: (_ToolbarInputs) -> [NavigationToolbarItem]
    init(_ make: @escaping (_ToolbarInputs) -> [NavigationToolbarItem]) { self.make = make }
}

@frozen
nonisolated public struct LimitedAvailabilityToolbarContent: ToolbarContent, CustomizableToolbarContent {
    public typealias Body = Never
    @usableFromInline let storage: LimitedAvailabilityToolbarContentStorageBase

    public init(erasing content: some ToolbarContent) {
        storage = LimitedAvailabilityToolbarContentStorageBase { toolbarItems(content, $0) }
    }

    public var body: Never { return fatalError("An erased toolbar item has no body") }

    public static func _makeToolbar(content: _GraphValue<Self>, inputs: _ToolbarInputs) -> _ToolbarOutputs {
        return _ToolbarOutputs(items: content.value.storage.make(inputs))
    }
}
