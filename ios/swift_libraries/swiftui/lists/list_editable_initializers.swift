// Makes a list from editable data.
//
// Used by programs that provide a collection of rows.
// Uses the shared list view and the collection row builders.
//
// Main parts, in order: collection initializers and selection options.

extension List {
    nonisolated public init<Data, RowContent>(
        _ data: Binding<Data>,
        editActions: EditActions<Data>,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<IndexedIdentifierCollection<Data, Data.Element.ID>, Data.Element.ID,
        EditableCollectionContent<RowContent, Data>>, Data : MutableCollection, Data : RandomAccessCollection,
        RowContent : View, Data.Element : Identifiable, Data.Index : Hashable {
        let rows = editableListRows(data, id: \.id, actions: editActions, content: rowContent)
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<Data, RowContent>(
        _ data: Binding<Data>,
        editActions: EditActions<Data>,
        selection: Binding<SelectionValue>,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<IndexedIdentifierCollection<Data, Data.Element.ID>, Data.Element.ID,
        EditableCollectionContent<RowContent, Data>>, Data : MutableCollection, Data : RandomAccessCollection,
        RowContent : View, Data.Element : Identifiable, Data.Index : Hashable {
        let rows = editableListRows(data, id: \.id, actions: editActions, content: rowContent)
        self.init(.single(Binding(selection)), content: rows)
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Binding<Data>,
        id: KeyPath<Data.Element, ID>,
        editActions: EditActions<Data>,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<IndexedIdentifierCollection<Data, ID>, ID, EditableCollectionContent<RowContent,
        Data>>, Data : MutableCollection, Data : RandomAccessCollection, ID : Hashable, RowContent : View,
        Data.Index : Hashable {
        let rows = editableListRows(data, id: id, actions: editActions, content: rowContent)
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<Data, ID, RowContent>(
        _ data: Binding<Data>,
        id: KeyPath<Data.Element, ID>,
        editActions: EditActions<Data>,
        selection: Binding<SelectionValue>,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<IndexedIdentifierCollection<Data, ID>, ID, EditableCollectionContent<RowContent,
        Data>>, Data : MutableCollection, Data : RandomAccessCollection, ID : Hashable, RowContent : View,
        Data.Index : Hashable {
        let rows = editableListRows(data, id: id, actions: editActions, content: rowContent)
        self.init(.single(Binding(selection)), content: rows)
    }

    nonisolated public init<Data, RowContent>(
        _ data: Binding<Data>,
        editActions: EditActions<Data>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<IndexedIdentifierCollection<Data, Data.Element.ID>, Data.Element.ID,
        EditableCollectionContent<RowContent, Data>>, Data : MutableCollection, Data : RandomAccessCollection,
        RowContent : View, Data.Element : Identifiable, Data.Index : Hashable {
        let rows = editableListRows(data, id: \.id, actions: editActions, content: rowContent)
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Binding<Data>,
        id: KeyPath<Data.Element, ID>,
        editActions: EditActions<Data>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<IndexedIdentifierCollection<Data, ID>, ID, EditableCollectionContent<RowContent,
        Data>>, Data : MutableCollection, Data : RandomAccessCollection, ID : Hashable, RowContent : View,
        Data.Index : Hashable {
        let rows = editableListRows(data, id: id, actions: editActions, content: rowContent)
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }
}

extension List where SelectionValue == Never {
    nonisolated public init<Data, RowContent>(
        _ data: Binding<Data>,
        editActions: EditActions<Data>,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<IndexedIdentifierCollection<Data, Data.Element.ID>, Data.Element.ID,
        EditableCollectionContent<RowContent, Data>>, Data : MutableCollection, Data : RandomAccessCollection,
        RowContent : View, Data.Element : Identifiable, Data.Index : Hashable {
        self.init(.none, content: editableListRows(data, id: \.id, actions: editActions, content: rowContent))
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Binding<Data>,
        id: KeyPath<Data.Element, ID>,
        editActions: EditActions<Data>,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<IndexedIdentifierCollection<Data, ID>, ID, EditableCollectionContent<RowContent,
        Data>>, Data : MutableCollection, Data : RandomAccessCollection, ID : Hashable, RowContent : View,
        Data.Index : Hashable {
        self.init(.none, content: editableListRows(data, id: id, actions: editActions, content: rowContent))
    }
}
