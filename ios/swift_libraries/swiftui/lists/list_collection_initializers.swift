// Makes a list from collection data.
//
// Used by programs that provide a collection of rows.
// Uses the shared list view and the collection row builders.
//
// Main parts, in order: collection initializers and selection options.

extension List {
    nonisolated public init<Data, RowContent>(
        _ data: Data,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, Data.Element.ID, RowContent>, Data : RandomAccessCollection, RowContent : View,
        Data.Element : Identifiable {
        let rows = ForEach.create(data, id: \.id, content: rowContent)
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<Data, RowContent>(
        _ data: Data,
        selection: Binding<SelectionValue>,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, Data.Element.ID, RowContent>, Data : RandomAccessCollection, RowContent : View,
        Data.Element : Identifiable {
        self.init(.single(Binding(selection)), content: ForEach.create(data, id: \.id, content: rowContent))
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Data,
        id: KeyPath<Data.Element, ID>,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, ID, RowContent>, Data : RandomAccessCollection, ID : Hashable, RowContent :
        View {
        let rows = ForEach.create(data, id: id, content: rowContent)
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<Data, ID, RowContent>(
        _ data: Data,
        id: KeyPath<Data.Element, ID>,
        selection: Binding<SelectionValue>,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, ID, RowContent>, Data : RandomAccessCollection, ID : Hashable, RowContent :
        View {
        self.init(.single(Binding(selection)), content: ForEach.create(data, id: id, content: rowContent))
    }

    nonisolated public init<RowContent>(
        _ data: Range<Int>,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Int) -> RowContent
    ) where Content == ForEach<Range<Int>, Int, HStack<RowContent>>, RowContent : View {
        let rows = ForEach<Range<Int>, Int, HStack<RowContent>>.create(
            data, content: { element in HStack { rowContent(element) } }
        )
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<RowContent>(
        _ data: Range<Int>,
        selection: Binding<SelectionValue>,
        @ViewBuilder rowContent: @escaping (Int) -> RowContent
    ) where Content == ForEach<Range<Int>, Int, HStack<RowContent>>, RowContent : View {
        let rows = ForEach<Range<Int>, Int, HStack<RowContent>>.create(
            data, content: { element in HStack { rowContent(element) } }
        )
        self.init(.single(Binding(selection)), content: rows)
    }

    nonisolated public init<Data, RowContent>(
        _ data: Data,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, Data.Element.ID, RowContent>, Data : RandomAccessCollection, RowContent : View,
        Data.Element : Identifiable {
        let rows = ForEach.create(data, id: \.id, content: rowContent)
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Data,
        id: KeyPath<Data.Element, ID>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, ID, RowContent>, Data : RandomAccessCollection, ID : Hashable, RowContent :
        View {
        let rows = ForEach.create(data, id: id, content: rowContent)
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }

    nonisolated public init<RowContent>(
        _ data: Range<Int>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Int) -> RowContent
    ) where Content == ForEach<Range<Int>, Int, RowContent>, RowContent : View {
        let rows = ForEach<Range<Int>, Int, RowContent>.create(data, content: rowContent)
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }

    @usableFromInline
    @_disfavoredOverload
    nonisolated internal init<Data, RowContent>(
        _ data: Data,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, Data.Element.ID, HStack<RowContent>>, Data : RandomAccessCollection, RowContent
        : View, Data.Element : Identifiable {
        let rows = ForEach.create(data, id: \.id, content: { element in HStack { rowContent(element) } })
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @usableFromInline
    @_disfavoredOverload
    nonisolated internal init<Data, ID, RowContent>(
        _ data: Data,
        id: KeyPath<Data.Element, ID>,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, ID, HStack<RowContent>>, Data : RandomAccessCollection, ID : Hashable,
        RowContent : View {
        let rows = ForEach.create(data, id: id, content: { element in HStack { rowContent(element) } })
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @usableFromInline
    @_disfavoredOverload
    nonisolated internal init<Data, RowContent>(
        _ data: Data,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, Data.Element.ID, HStack<RowContent>>, Data : RandomAccessCollection, RowContent
        : View, Data.Element : Identifiable {
        let rows = ForEach.create(data, id: \.id, content: { element in HStack { rowContent(element) } })
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }

    @usableFromInline
    @_disfavoredOverload
    nonisolated internal init<Data, ID, RowContent>(
        _ data: Data,
        id: KeyPath<Data.Element, ID>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, ID, HStack<RowContent>>, Data : RandomAccessCollection, ID : Hashable,
        RowContent : View {
        let rows = ForEach.create(data, id: id, content: { element in HStack { rowContent(element) } })
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }

    @usableFromInline
    @_disfavoredOverload
    nonisolated internal init<RowContent>(
        _ data: Range<Int>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Int) -> RowContent
    ) where Content == ForEach<Range<Int>, Int, HStack<RowContent>>, RowContent : View {
        let rows = ForEach<Range<Int>, Int, HStack<RowContent>>.create(
            data, content: { element in HStack { rowContent(element) } }
        )
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }
}

extension List where SelectionValue == Never {
    nonisolated public init<Data, RowContent>(
        _ data: Data,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, Data.Element.ID, RowContent>, Data : RandomAccessCollection, RowContent : View,
        Data.Element : Identifiable {
        self.init(.none, content: ForEach.create(data, id: \.id, content: rowContent))
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Data,
        id: KeyPath<Data.Element, ID>,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, ID, RowContent>, Data : RandomAccessCollection, ID : Hashable, RowContent :
        View {
        self.init(.none, content: ForEach.create(data, id: id, content: rowContent))
    }

    nonisolated public init<RowContent>(
        _ data: Range<Int>,
        @ViewBuilder rowContent: @escaping (Int) -> RowContent
    ) where Content == ForEach<Range<Int>, Int, RowContent>, RowContent : View {
        self.init(.none, content: ForEach<Range<Int>, Int, RowContent>.create(data, content: rowContent))
    }

    @usableFromInline
    @_disfavoredOverload
    nonisolated internal init<Data, RowContent>(
        _ data: Data,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, Data.Element.ID, HStack<RowContent>>, Data : RandomAccessCollection, RowContent
        : View, Data.Element : Identifiable {
        self.init(
            .none, content: ForEach.create(data, id: \.id, content: { element in HStack { rowContent(element) } })
        )
    }

    @usableFromInline
    @_disfavoredOverload
    nonisolated internal init<Data, ID, RowContent>(
        _ data: Data,
        id: KeyPath<Data.Element, ID>,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == ForEach<Data, ID, HStack<RowContent>>, Data : RandomAccessCollection, ID : Hashable,
        RowContent : View {
        self.init(.none, content: ForEach.create(data, id: id, content: { element in HStack { rowContent(element) } }))
    }

    @usableFromInline
    @_disfavoredOverload
    nonisolated internal init<RowContent>(
        _ data: Range<Int>,
        @ViewBuilder rowContent: @escaping (Int) -> RowContent
    ) where Content == ForEach<Range<Int>, Int, HStack<RowContent>>, RowContent : View {
        let rows = ForEach<Range<Int>, Int, HStack<RowContent>>.create(
            data, content: { element in HStack { rowContent(element) } }
        )
        self.init(.none, content: rows)
    }
}
