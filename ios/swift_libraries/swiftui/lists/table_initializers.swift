// Makes tables from collections or explicit rows.
//
// Used by programs that provide rows, columns, and selection bindings.
// Uses the shared compact table view.
//
// Main parts, in order: table initializers.

import Foundation

extension Table {
    @usableFromInline
    nonisolated internal init(
        @TableColumnBuilder<Value, Never> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) {
        self.init(
            rows: rows(),
            columns: columns())
    }

    @usableFromInline
    nonisolated internal init(
        selection: Binding<Value.ID?>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .single(selection))
    }

    @usableFromInline
    nonisolated internal init(
        selection: Binding<Set<Value.ID>>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .multiple(selection))
    }

    nonisolated public init(
        of valueType: Value.Type,
        @TableColumnBuilder<Value, Never> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) {
        self.init(
            rows: rows(),
            columns: columns())
    }

    nonisolated public init(
        of valueType: Value.Type,
        selection: Binding<Value.ID?>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .single(selection))
    }

    nonisolated public init(
        of valueType: Value.Type,
        selection: Binding<Set<Value.ID>>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .multiple(selection))
    }

    nonisolated public init<Sort>(
        sortOrder: Binding<[Sort]>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) where
        Sort : SortComparator,
        Columns.TableRowValue == Sort.Compared {
        self.init(
            rows: rows(),
            columns: columns(),
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Sort>(
        of valueType: Value.Type,
        sortOrder: Binding<[Sort]>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) where
        Sort : SortComparator,
        Columns.TableRowValue == Sort.Compared {
        self.init(
            rows: rows(),
            columns: columns(),
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Sort>(
        selection: Binding<Value.ID?>,
        sortOrder: Binding<[Sort]>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) where
        Sort : SortComparator,
        Columns.TableRowValue == Sort.Compared {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .single(selection),
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Sort>(
        of valueType: Value.Type,
        selection: Binding<Value.ID?>,
        sortOrder: Binding<[Sort]>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) where
        Sort : SortComparator,
        Columns.TableRowValue == Sort.Compared {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .single(selection),
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Sort>(
        selection: Binding<Set<Value.ID>>,
        sortOrder: Binding<[Sort]>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) where
        Sort : SortComparator,
        Columns.TableRowValue == Sort.Compared {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .multiple(selection),
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Sort>(
        of valueType: Value.Type,
        selection: Binding<Set<Value.ID>>,
        sortOrder: Binding<[Sort]>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) where
        Sort : SortComparator,
        Columns.TableRowValue == Sort.Compared {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .multiple(selection),
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Data>(
        _ data: Data,
        @TableColumnBuilder<Value, Never> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Columns.TableRowValue == Data.Element {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns())
    }

    nonisolated public init<Data>(
        _ data: Data,
        selection: Binding<Value.ID?>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Columns.TableRowValue == Data.Element {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns(),
            selection: .single(selection))
    }

    nonisolated public init<Data>(
        _ data: Data,
        selection: Binding<Set<Value.ID>>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Columns.TableRowValue == Data.Element {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns(),
            selection: .multiple(selection))
    }

    nonisolated public init<Data, Sort>(
        _ data: Data,
        sortOrder: Binding<[Sort]>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Sort : SortComparator,
        Columns.TableRowValue == Data.Element,
        Data.Element == Sort.Compared {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns(),
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Data, Sort>(
        _ data: Data,
        selection: Binding<Value.ID?>,
        sortOrder: Binding<[Sort]>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Sort : SortComparator,
        Columns.TableRowValue == Data.Element,
        Data.Element == Sort.Compared {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns(),
            selection: .single(selection),
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Data, Sort>(
        _ data: Data,
        selection: Binding<Set<Value.ID>>,
        sortOrder: Binding<[Sort]>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Sort : SortComparator,
        Columns.TableRowValue == Data.Element,
        Data.Element == Sort.Compared {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns(),
            selection: .multiple(selection),
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init(
        of valueType: Value.Type,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) {
        self.init(
            rows: rows(),
            columns: columns(),
            customization: columnCustomization)
    }

    nonisolated public init(
        of valueType: Value.Type,
        selection: Binding<Value.ID?>,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .single(selection),
            customization: columnCustomization)
    }

    nonisolated public init(
        of valueType: Value.Type,
        selection: Binding<Set<Value.ID>>,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .multiple(selection),
            customization: columnCustomization)
    }

    nonisolated public init<Sort>(
        of valueType: Value.Type = Value.self,
        sortOrder: Binding<[Sort]>,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) where
        Sort : SortComparator,
        Columns.TableRowValue == Sort.Compared {
        self.init(
            rows: rows(),
            columns: columns(),
            customization: columnCustomization,
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Sort>(
        of valueType: Value.Type = Value.self,
        selection: Binding<Value.ID?>,
        sortOrder: Binding<[Sort]>,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) where
        Sort : SortComparator,
        Columns.TableRowValue == Sort.Compared {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .single(selection),
            customization: columnCustomization,
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Sort>(
        of valueType: Value.Type = Value.self,
        selection: Binding<Set<Value.ID>>,
        sortOrder: Binding<[Sort]>,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns,
        @TableRowBuilder<Value> rows: () -> Rows
    ) where
        Sort : SortComparator,
        Columns.TableRowValue == Sort.Compared {
        self.init(
            rows: rows(),
            columns: columns(),
            selection: .multiple(selection),
            customization: columnCustomization,
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Data>(
        _ data: Data,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Columns.TableRowValue == Data.Element {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns(),
            customization: columnCustomization)
    }

    nonisolated public init<Data>(
        _ data: Data,
        selection: Binding<Value.ID?>,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Columns.TableRowValue == Data.Element {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns(),
            selection: .single(selection),
            customization: columnCustomization)
    }

    nonisolated public init<Data>(
        _ data: Data,
        selection: Binding<Set<Value.ID>>,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Never> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Columns.TableRowValue == Data.Element {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns(),
            selection: .multiple(selection),
            customization: columnCustomization)
    }

    nonisolated public init<Data, Sort>(
        _ data: Data,
        sortOrder: Binding<[Sort]>,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Sort : SortComparator,
        Columns.TableRowValue == Data.Element,
        Data.Element == Sort.Compared {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns(),
            customization: columnCustomization,
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Data, Sort>(
        _ data: Data,
        selection: Binding<Value.ID?>,
        sortOrder: Binding<[Sort]>,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Sort : SortComparator,
        Columns.TableRowValue == Data.Element,
        Data.Element == Sort.Compared {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns(),
            selection: .single(selection),
            customization: columnCustomization,
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Data, Sort>(
        _ data: Data,
        selection: Binding<Set<Value.ID>>,
        sortOrder: Binding<[Sort]>,
        columnCustomization: Binding<TableColumnCustomization<Value>>,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns
    ) where
        Rows == TableForEachContent<Data>,
        Data : RandomAccessCollection,
        Sort : SortComparator,
        Columns.TableRowValue == Data.Element,
        Data.Element == Sort.Compared {
        self.init(
            rows: TableForEachContent(data: data),
            columns: columns(),
            selection: .multiple(selection),
            customization: columnCustomization,
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Data>(
        _ data: Data,
        children: KeyPath<Value, Data?>,
        columnCustomization: Binding<TableColumnCustomization<Value>>? = nil,
        @TableColumnBuilder<Value, Never> columns: () -> Columns
    ) where
        Rows == TableOutlineGroupContent<Data>,
        Data : RandomAccessCollection,
        Columns.TableRowValue == Data.Element {
        self.init(
            rows: TableOutlineGroupContent(data: data, children: children),
            columns: columns(),
            customization: columnCustomization)
    }

    nonisolated public init<Data>(
        _ data: Data,
        children: KeyPath<Data.Element, Data?>,
        selection: Binding<Value.ID?>,
        columnCustomization: Binding<TableColumnCustomization<Value>>? = nil,
        @TableColumnBuilder<Value, Never> columns: () -> Columns
    ) where
        Rows == TableOutlineGroupContent<Data>,
        Data : RandomAccessCollection,
        Columns.TableRowValue == Data.Element {
        self.init(
            rows: TableOutlineGroupContent(data: data, children: children),
            columns: columns(),
            selection: .single(selection),
            customization: columnCustomization)
    }

    nonisolated public init<Data>(
        _ data: Data,
        children: KeyPath<Data.Element, Data?>,
        selection: Binding<Set<Value.ID>>,
        columnCustomization: Binding<TableColumnCustomization<Value>>? = nil,
        @TableColumnBuilder<Value, Never> columns: () -> Columns
    ) where
        Rows == TableOutlineGroupContent<Data>,
        Data : RandomAccessCollection,
        Columns.TableRowValue == Data.Element {
        self.init(
            rows: TableOutlineGroupContent(data: data, children: children),
            columns: columns(),
            selection: .multiple(selection),
            customization: columnCustomization)
    }

    nonisolated public init<Data, Sort>(
        _ data: Data,
        children: KeyPath<Data.Element, Data?>,
        sortOrder: Binding<[Sort]>,
        columnCustomization: Binding<TableColumnCustomization<Value>>? = nil,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns
    ) where
        Rows == TableOutlineGroupContent<Data>,
        Data : RandomAccessCollection,
        Sort : SortComparator,
        Columns.TableRowValue == Data.Element,
        Data.Element == Sort.Compared {
        self.init(
            rows: TableOutlineGroupContent(data: data, children: children),
            columns: columns(),
            customization: columnCustomization,
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Data, Sort>(
        _ data: Data,
        children: KeyPath<Data.Element, Data?>,
        selection: Binding<Value.ID?>,
        sortOrder: Binding<[Sort]>,
        columnCustomization: Binding<TableColumnCustomization<Value>>? = nil,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns
    ) where
        Rows == TableOutlineGroupContent<Data>,
        Data : RandomAccessCollection,
        Sort : SortComparator,
        Columns.TableRowValue == Data.Element,
        Data.Element == Sort.Compared {
        self.init(
            rows: TableOutlineGroupContent(data: data, children: children),
            columns: columns(),
            selection: .single(selection),
            customization: columnCustomization,
            ordering: TableOrdering(sortOrder))
    }

    nonisolated public init<Data, Sort>(
        _ data: Data,
        children: KeyPath<Data.Element, Data?>,
        selection: Binding<Set<Value.ID>>,
        sortOrder: Binding<[Sort]>,
        columnCustomization: Binding<TableColumnCustomization<Value>>? = nil,
        @TableColumnBuilder<Value, Sort> columns: () -> Columns
    ) where
        Rows == TableOutlineGroupContent<Data>,
        Data : RandomAccessCollection,
        Sort : SortComparator,
        Columns.TableRowValue == Data.Element,
        Data.Element == Sort.Compared {
        self.init(
            rows: TableOutlineGroupContent(data: data, children: children),
            columns: columns(),
            selection: .multiple(selection),
            customization: columnCustomization,
            ordering: TableOrdering(sortOrder))
    }
}
