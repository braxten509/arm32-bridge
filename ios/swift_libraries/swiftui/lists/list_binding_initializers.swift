// Makes a list from binding data.
//
// Used by programs that provide a collection of rows.
// Uses the shared list view and the collection row builders.
//
// Main parts, in order: collection initializers and selection options.

extension List {
    @_disfavoredOverload
    nonisolated public init<Data, RowContent>(
        _ data: Binding<Data>,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<LazyMapSequence<Data.Indices, (Data.Index, Data.Element.ID)>, Data.Element.ID,
        RowContent>, Data : MutableCollection, Data : RandomAccessCollection, RowContent : View, Data.Element :
        Identifiable, Data.Index : Hashable {
        let rows = boundListRows(data, id: \.id, content: rowContent)
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<Data, ID, RowContent>(
        _ data: Binding<Data>,
        id: KeyPath<Data.Element, ID>,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<LazyMapSequence<Data.Indices, (Data.Index, ID)>, ID, RowContent>, Data :
        MutableCollection, Data : RandomAccessCollection, ID : Hashable, RowContent : View, Data.Index :
        Hashable {
        let rows = boundListRows(data, id: id, content: rowContent)
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<Data, RowContent>(
        _ data: Binding<Data>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<LazyMapSequence<Data.Indices, (Data.Index, Data.Element.ID)>, Data.Element.ID,
        RowContent>, Data : MutableCollection, Data : RandomAccessCollection, RowContent : View, Data.Element :
        Identifiable, Data.Index : Hashable {
        let rows = boundListRows(data, id: \.id, content: rowContent)
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<Data, ID, RowContent>(
        _ data: Binding<Data>,
        id: KeyPath<Data.Element, ID>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<LazyMapSequence<Data.Indices, (Data.Index, ID)>, ID, RowContent>, Data :
        MutableCollection, Data : RandomAccessCollection, ID : Hashable, RowContent : View, Data.Index :
        Hashable {
        let rows = boundListRows(data, id: id, content: rowContent)
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }
}

extension List where SelectionValue == Never {
    @_disfavoredOverload
    nonisolated public init<Data, RowContent>(
        _ data: Binding<Data>,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<LazyMapSequence<Data.Indices, (Data.Index, Data.Element.ID)>, Data.Element.ID,
        RowContent>, Data : MutableCollection, Data : RandomAccessCollection, RowContent : View, Data.Element :
        Identifiable, Data.Index : Hashable {
        self.init(.none, content: boundListRows(data, id: \.id, content: rowContent))
    }

    @_disfavoredOverload
    nonisolated public init<Data, ID, RowContent>(
        _ data: Binding<Data>,
        id: KeyPath<Data.Element, ID>,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == ForEach<LazyMapSequence<Data.Indices, (Data.Index, ID)>, ID, RowContent>, Data :
        MutableCollection, Data : RandomAccessCollection, ID : Hashable, RowContent : View, Data.Index :
        Hashable {
        self.init(.none, content: boundListRows(data, id: id, content: rowContent))
    }
}
