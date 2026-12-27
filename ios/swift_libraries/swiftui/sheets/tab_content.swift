// Turns tab builder content into views with tab labels and identifiers.
//
// Used by the tab and tab section builders.
// Uses the same view lists and tags as other SwiftUI containers.
//
// Main parts, in order: tab content, builder results, and individual tabs.

import Foundation

@preconcurrency @MainActor
public protocol TabContent<TabValue> {
    associatedtype TabValue: Hashable where TabValue == Body.TabValue
    associatedtype _IdentifiedView: View = _TabContentBodyAdaptor<Self>
    @MainActor @preconcurrency var _identifiedView: _IdentifiedView { get }
    associatedtype Body: TabContent
    @TabContentBuilder<TabValue> @MainActor @preconcurrency var body: Body { get }
}

extension TabContent where _IdentifiedView == _TabContentBodyAdaptor<Self> {
    public var _identifiedView: _IdentifiedView { return _TabContentBodyAdaptor(content: self) }
}

nonisolated public struct _TabContentBodyAdaptor<Content: TabContent>: View {
    let content: Content
    nonisolated public var body: Content.Body._IdentifiedView {
        return onMain { content.body._identifiedView }
    }
}

@resultBuilder
public struct TabContentBuilder<TabValue: Hashable> {
    nonisolated public struct Content<Built: TabContent>: View {
        let content: Built
        nonisolated public var body: some View { return onMain { content._identifiedView } }
    }

    nonisolated public static func buildExpression<Part: TabContent>(_ part: Part) -> Part
        where Part.TabValue == TabValue
    { return part }

    nonisolated public static func buildBlock<Part: TabContent>(_ part: Part) -> Part
        where Part.TabValue == TabValue
    { return part }

    nonisolated public static func buildBlock<each Part: TabContent>(
        _ parts: repeat each Part
    ) -> _TupleTabContent<TabValue, (repeat (each Part)._IdentifiedView)> {
        return _TupleTabContent((repeat onMain { (each parts)._identifiedView }))
    }

    nonisolated public static func buildIf<Part: TabContent>(_ part: Part?) -> Part? where Part.TabValue == TabValue {
        return part
    }

    nonisolated public static func buildEither<First: TabContent, Second: TabContent>(
        first: First
    ) -> _ConditionalContent<First, Second> where First.TabValue == TabValue, Second.TabValue == TabValue {
        return _ConditionalContent(storage: .trueContent(first))
    }

    nonisolated public static func buildEither<First: TabContent, Second: TabContent>(
        second: Second
    ) -> _ConditionalContent<First, Second> where First.TabValue == TabValue, Second.TabValue == TabValue {
        return _ConditionalContent(storage: .falseContent(second))
    }

    nonisolated public static func buildLimitedAvailability<Part: TabContent>(
        _ part: Part
    ) -> AnyTabContent<Part.TabValue> {
        return AnyTabContent(part)
    }
}

@frozen
nonisolated public struct _TupleTabContent<Value: Hashable, Parts>: TabContent {
    public typealias TabValue = Value
    public let _identifiedView: TupleView<Parts>
    public init(_ content: Parts) { _identifiedView = TupleView(content) }
    public var body: Self { return self }
}

nonisolated public struct AnyTabContent<SelectionValue: Hashable>: TabContent {
    public typealias TabValue = SelectionValue
    public var _identifiedView: AnyView

    nonisolated public init<T: TabContent>(_ tabContent: T) where SelectionValue == T.TabValue {
        _identifiedView = onMain { AnyView(tabContent._identifiedView) }
    }

    public var body: Self { return self }
}

extension Optional: TabContent where Wrapped: TabContent {
    public typealias TabValue = Wrapped.TabValue
    public var body: Self { return self }
    public var _identifiedView: Wrapped._IdentifiedView? { return map { $0._identifiedView } }
}

extension Group: TabContent where Content: TabContent {
    public typealias TabValue = Content.TabValue
    public var body: Self { return self }
    public var _identifiedView: Content._IdentifiedView { return content._identifiedView }

    public init<Value: Hashable>(@TabContentBuilder<Value> content: () -> Content) where Value == Content.TabValue {
        self.init(_content: content())
    }
}

extension ForEach: TabContent where Content: TabContent {
    public typealias TabValue = Content.TabValue
    public var body: Self { return self }
    public var _identifiedView: ForEach<Data, ID, Content._IdentifiedView> {
        return ForEach<Data, ID, Content._IdentifiedView>(
            data: data, content: { element in onMain { content(element)._identifiedView } },
            identifier: identifier, isNamed: isNamed)
    }

    nonisolated public init<Value: Hashable>(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @TabContentBuilder<Value> content: @escaping (Data.Element) -> Content
    ) where Value == Content.TabValue {
        self = .create(data, id: id, content: content)
    }
}

extension ForEach where Content: TabContent, Data.Element: Identifiable, ID == Data.Element.ID {
    public init<Value: Hashable>(
        _ data: Data, @TabContentBuilder<Value> content: @escaping (Data.Element) -> Content
    ) where Value == Content.TabValue {
        self = .create(data, content: content)
    }
}

extension _ConditionalContent: TabContent where
    TrueContent: TabContent, FalseContent: TabContent, TrueContent.TabValue == FalseContent.TabValue
{
    public typealias TabValue = TrueContent.TabValue
    public var body: Self { return self }

    public var _identifiedView: _ConditionalContent<TrueContent._IdentifiedView, FalseContent._IdentifiedView> {
        switch storage {
        case .trueContent(let content): return .init(storage: .trueContent(content._identifiedView))
        case .falseContent(let content): return .init(storage: .falseContent(content._identifiedView))
        }
    }
}

public struct Tab<Value, Content, Label> {
    let value: Value?
    let content: Content
    let label: Label
    let role: TabRole?

    nonisolated init(tabValue: Value?, content: Content, label: Label, role: TabRole?) {
        self.value = tabValue
        self.content = content
        self.label = label
        self.role = role
    }
}

extension Tab: TabContent where Value: Hashable, Content: View, Label: View {
    public typealias TabValue = Value
    public var body: Self { return self }

    public var _identifiedView: some View {
        return TabPanel(content: AnyView(content), selection: value, label: label, role: role)
    }
}

nonisolated public struct DefaultTabLabel: View {
    let title: Text?
    let image: Image?

    nonisolated public var body: some View {
        return HStack {
            image
            title
        }
    }
}

public struct TabSection<Header, Content, Footer, SelectionValue> {
    let header: Header
    let content: Content
    let footer: Footer

    init(header: Header, content: Content, footer: Footer) {
        self.header = header
        self.content = content
        self.footer = footer
    }
}

extension TabSection: TabContent where Header: View, Content: TabContent, Footer: View,
SelectionValue == Content.TabValue {
    public typealias TabValue = Content.TabValue
    public var body: Self { return self }
    public var _identifiedView: some View {
        let title = presentationLabelPart(Text.self, in: header)
        return content._identifiedView.modifier(SetTabMetadata { $0.section = title })
    }
}
