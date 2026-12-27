// Builds repeated rows and groups from the program's builders.
//
// Used by lists, tabs, commands, and toolbars.
// Uses the same row editing and group storage as their ordinary initializers.
//
// Main parts, in order: editable rows, tabs, and groups.

extension ForEach {
    public init<Collection, Row>(
        _ data: Binding<Collection>, editActions: EditActions<Collection>,
        @ViewBuilder content: @escaping (Binding<Collection.Element>) -> Row
    ) where Data == IndexedIdentifierCollection<Collection, ID>, ID == Collection.Element.ID,
        Content == EditableCollectionContent<Row, Collection>, Collection: MutableCollection,
        Collection: RandomAccessCollection, Row: View, Collection.Element: Identifiable,
        Collection.Index: Hashable {
        self = editableListRows(data, id: \.id, actions: editActions, content: content)
    }

    public init<Collection, Row>(
        _ data: Binding<Collection>, id: KeyPath<Collection.Element, ID>, editActions: EditActions<Collection>,
        @ViewBuilder content: @escaping (Binding<Collection.Element>) -> Row
    ) where Data == IndexedIdentifierCollection<Collection, ID>, Content == EditableCollectionContent<Row, Collection>,
        Collection: MutableCollection, Collection: RandomAccessCollection, Row: View, Collection.Index: Hashable {
        self = editableListRows(data, id: id, actions: editActions, content: content)
    }
}

extension ForEach where Content: TabContent {
    nonisolated public init<Value>(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @TabContentBuilder<Value?> content: @escaping (Data.Element) -> Content
    ) where Value: Hashable, Content.TabValue == Value? {
        self = .create(data, id: id, content: content)
    }

    public init<Value>(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @TabContentBuilder<Value?> liftedContent content: @escaping (Data.Element) -> Content
    ) where Value: Hashable, Content.TabValue == Value? {
        self = .create(data, id: id, content: content)
    }
}

extension ForEach where Content: TabContent, Data.Element: Identifiable, ID == Data.Element.ID {
    public init<Value>(
        _ data: Data, @TabContentBuilder<Value?> content: @escaping (Data.Element) -> Content
    ) where Value: Hashable, Content.TabValue == Value? {
        self = .create(data, content: content)
    }

    public init<Value>(
        _ data: Data, @TabContentBuilder<Value?> liftedContent content: @escaping (Data.Element) -> Content
    ) where Value: Hashable, Content.TabValue == Value? {
        self = .create(data, content: content)
    }
}

extension ForEach where Data == Range<Int>, ID == Int, Content: TabContent {
    public init<Value: Hashable>(
        _ data: Range<Int>, @TabContentBuilder<Value> content: @escaping (Int) -> Content
    ) where Value == Content.TabValue {
        self = .create(data, content: content)
    }

    public init<Value>(
        _ data: Range<Int>, @TabContentBuilder<Value?> content: @escaping (Int) -> Content
    ) where Value: Hashable, Content.TabValue == Value? {
        self = .create(data, content: content)
    }

    public init<Value>(
        _ data: Range<Int>, @TabContentBuilder<Value?> liftedContent content: @escaping (Int) -> Content
    ) where Value: Hashable, Content.TabValue == Value? {
        self = .create(data, content: content)
    }
}

extension Group where Content: Commands {
    @_disfavoredOverload
    nonisolated public init(@ViewBuilder content: () -> Content) { self.init(_content: content()) }
}

extension Group where Content: CustomizableToolbarContent {
    public init(@ToolbarContentBuilder content: () -> Content) { self.init(_content: content()) }
}

extension Group where Content: TabContent {
    public init<Value>(@TabContentBuilder<Value?> content: () -> Content)
    where Value: Hashable, Content.TabValue == Value? {
        self.init(_content: content())
    }
}
