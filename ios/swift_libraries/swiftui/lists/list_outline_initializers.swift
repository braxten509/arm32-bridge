// Makes a list from outline data.
//
// Used by programs that provide a collection of rows.
// Uses the shared list view and the collection row builders.
//
// Main parts, in order: collection initializers and selection options.

extension List {
    nonisolated public init<Data, RowContent>(
        _ data: Data,
        children: KeyPath<Data.Element, Data?>,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == OutlineGroup<Data, Data.Element.ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : RandomAccessCollection, RowContent : View, Data.Element : Identifiable {
        let rows = onMain { OutlineGroup(data, id: \.id, children: children, content: rowContent) }
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<Data, RowContent>(
        _ data: Data,
        children: KeyPath<Data.Element, Data?>,
        selection: Binding<SelectionValue>,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == OutlineGroup<Data, Data.Element.ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : RandomAccessCollection, RowContent : View, Data.Element : Identifiable {
        let rows = onMain { OutlineGroup(data, id: \.id, children: children, content: rowContent) }
        self.init(.single(Binding(selection)), content: rows)
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Data,
        id: KeyPath<Data.Element, ID>,
        children: KeyPath<Data.Element, Data?>,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == OutlineGroup<Data, ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : RandomAccessCollection, ID : Hashable, RowContent : View {
        let rows = onMain { OutlineGroup(data, id: id, children: children, content: rowContent) }
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<Data, ID, RowContent>(
        _ data: Data,
        id: KeyPath<Data.Element, ID>,
        children: KeyPath<Data.Element, Data?>,
        selection: Binding<SelectionValue>,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == OutlineGroup<Data, ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : RandomAccessCollection, ID : Hashable, RowContent : View {
        let rows = onMain { OutlineGroup(data, id: id, children: children, content: rowContent) }
        self.init(.single(Binding(selection)), content: rows)
    }

    nonisolated public init<Data, RowContent>(
        _ data: Data,
        children: KeyPath<Data.Element, Data?>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == OutlineGroup<Data, Data.Element.ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : RandomAccessCollection, RowContent : View, Data.Element : Identifiable {
        let rows = onMain { OutlineGroup(data, id: \.id, children: children, content: rowContent) }
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Data,
        id: KeyPath<Data.Element, ID>,
        children: KeyPath<Data.Element, Data?>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == OutlineGroup<Data, ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : RandomAccessCollection, ID : Hashable, RowContent : View {
        let rows = onMain { OutlineGroup(data, id: id, children: children, content: rowContent) }
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }

    nonisolated public init<Data, RowContent>(
        _ data: Binding<Data>,
        children: WritableKeyPath<Data.Element, Data?>,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == OutlineGroup<Binding<Data>, Data.Element.ID, RowContent, RowContent,
        DisclosureGroup<RowContent, OutlineSubgroupChildren>>, Data : MutableCollection, Data :
        RandomAccessCollection, RowContent : View, Data.Element : Identifiable {
        let rows = onMain { OutlineGroup(data, id: \.id, children: children, content: rowContent) }
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<Data, RowContent>(
        _ data: Binding<Data>,
        children: WritableKeyPath<Data.Element, Data?>,
        selection: Binding<SelectionValue>,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == OutlineGroup<Binding<Data>, Data.Element.ID, RowContent, RowContent,
        DisclosureGroup<RowContent, OutlineSubgroupChildren>>, Data : MutableCollection, Data :
        RandomAccessCollection, RowContent : View, Data.Element : Identifiable {
        let rows = onMain { OutlineGroup(data, id: \.id, children: children, content: rowContent) }
        self.init(.single(Binding(selection)), content: rows)
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Binding<Data>,
        id: KeyPath<Data.Element, ID>,
        children: WritableKeyPath<Data.Element, Data?>,
        selection: Binding<Set<SelectionValue>>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == OutlineGroup<Binding<Data>, ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : MutableCollection, Data : RandomAccessCollection, ID : Hashable,
        RowContent : View {
        let rows = onMain { OutlineGroup(data, id: id, children: children, content: rowContent) }
        self.init(selection.map(ListSelection.multiple) ?? .none, content: rows)
    }

    @_disfavoredOverload
    nonisolated public init<Data, ID, RowContent>(
        _ data: Binding<Data>,
        id: KeyPath<Data.Element, ID>,
        children: WritableKeyPath<Data.Element, Data?>,
        selection: Binding<SelectionValue>,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == OutlineGroup<Binding<Data>, ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : MutableCollection, Data : RandomAccessCollection, ID : Hashable,
        RowContent : View {
        let rows = onMain { OutlineGroup(data, id: id, children: children, content: rowContent) }
        self.init(.single(Binding(selection)), content: rows)
    }

    nonisolated public init<Data, RowContent>(
        _ data: Binding<Data>,
        children: WritableKeyPath<Data.Element, Data?>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == OutlineGroup<Binding<Data>, Data.Element.ID, RowContent, RowContent,
        DisclosureGroup<RowContent, OutlineSubgroupChildren>>, Data : MutableCollection, Data :
        RandomAccessCollection, RowContent : View, Data.Element : Identifiable {
        let rows = onMain { OutlineGroup(data, id: \.id, children: children, content: rowContent) }
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Binding<Data>,
        id: KeyPath<Data.Element, ID>,
        children: WritableKeyPath<Data.Element, Data?>,
        selection: Binding<SelectionValue?>?,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == OutlineGroup<Binding<Data>, ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : MutableCollection, Data : RandomAccessCollection, ID : Hashable,
        RowContent : View {
        let rows = onMain { OutlineGroup(data, id: id, children: children, content: rowContent) }
        self.init(selection.map(ListSelection.single) ?? .none, content: rows)
    }
}

extension List where SelectionValue == Never {
    nonisolated public init<Data, RowContent>(
        _ data: Data,
        children: KeyPath<Data.Element, Data?>,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == OutlineGroup<Data, Data.Element.ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : RandomAccessCollection, RowContent : View, Data.Element : Identifiable {
        self.init(.none, content: onMain { OutlineGroup(data, id: \.id, children: children, content: rowContent) })
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Data,
        id: KeyPath<Data.Element, ID>,
        children: KeyPath<Data.Element, Data?>,
        @ViewBuilder rowContent: @escaping (Data.Element) -> RowContent
    ) where Content == OutlineGroup<Data, ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : RandomAccessCollection, ID : Hashable, RowContent : View {
        self.init(.none, content: onMain { OutlineGroup(data, id: id, children: children, content: rowContent) })
    }

    nonisolated public init<Data, RowContent>(
        _ data: Binding<Data>,
        children: WritableKeyPath<Data.Element, Data?>,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == OutlineGroup<Binding<Data>, Data.Element.ID, RowContent, RowContent,
        DisclosureGroup<RowContent, OutlineSubgroupChildren>>, Data : MutableCollection, Data :
        RandomAccessCollection, RowContent : View, Data.Element : Identifiable {
        self.init(.none, content: onMain { OutlineGroup(data, id: \.id, children: children, content: rowContent) })
    }

    nonisolated public init<Data, ID, RowContent>(
        _ data: Binding<Data>,
        id: KeyPath<Data.Element, ID>,
        children: WritableKeyPath<Data.Element, Data?>,
        @ViewBuilder rowContent: @escaping (Binding<Data.Element>) -> RowContent
    ) where Content == OutlineGroup<Binding<Data>, ID, RowContent, RowContent, DisclosureGroup<RowContent,
        OutlineSubgroupChildren>>, Data : MutableCollection, Data : RandomAccessCollection, ID : Hashable,
        RowContent : View {
        self.init(.none, content: onMain { OutlineGroup(data, id: id, children: children, content: rowContent) })
    }
}
