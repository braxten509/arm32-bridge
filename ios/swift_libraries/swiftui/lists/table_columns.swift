// Builds the cell makers that a table gets from its columns.
//
// Used by tables and programs that supply columns.
// Uses erased cell makers so a compact table can ask for the first column only.
//
// Main parts, in order: the column protocol, a column, and dynamic columns.

import Foundation
import CoreGraphics

struct TableColumnDisplay {
    let label: AnyView
    let cell: (Any) -> AnyView
    var id: String?
    var visibility = Visibility.automatic
    var alignment = TableColumnAlignment.automatic
    var disabled: TableColumnCustomizationBehavior = []
    var sort: Any?
    var width: (minimum: CGFloat?, ideal: CGFloat?, maximum: CGFloat?) = (nil, nil, nil)
}

public struct _TableColumnInputs {
    let view: _ViewInputs
}

public struct _TableColumnOutputs {
    var columns: [TableColumnDisplay]
}

@preconcurrency @MainActor
public protocol TableColumnContent<TableRowValue, TableColumnSortComparator> {
    associatedtype TableRowValue: Identifiable = TableColumnBody.TableRowValue
    associatedtype TableColumnSortComparator: SortComparator = TableColumnBody.TableColumnSortComparator
    associatedtype TableColumnBody: TableColumnContent
    nonisolated var tableColumnBody: TableColumnBody { get }

    nonisolated static func _makeContent(
        content: _GraphValue<Self>, inputs: _TableColumnInputs
    ) -> _TableColumnOutputs

    nonisolated static func _tableColumnCount(inputs: _TableColumnInputs) -> Int?
}

extension TableColumnContent {
    nonisolated public static func _tableColumnCount(inputs: _TableColumnInputs) -> Int? { return nil }
}

extension TableColumnContent where TableColumnBody == Never {
    nonisolated public var tableColumnBody: Never { return fatalError("a built-in column has no body") }
}

extension TableColumnContent where TableRowValue == TableColumnBody.TableRowValue,
    TableColumnSortComparator == TableColumnBody.TableColumnSortComparator {
    nonisolated public static func _makeContent(
        content: _GraphValue<Self>, inputs: _TableColumnInputs
    ) -> _TableColumnOutputs {
        return TableColumnBody._makeContent(content: _GraphValue(content.value.tableColumnBody), inputs: inputs)
    }
}

extension Never: TableColumnContent {
    nonisolated public var tableColumnBody: Never { return fatalError("Never has no table column body") }

    public typealias TableColumnSortComparator = Never
    public typealias TableColumnBody = Never

    nonisolated public static func _makeContent(
        content: _GraphValue<Never>, inputs: _TableColumnInputs
    ) -> _TableColumnOutputs {
        return _TableColumnOutputs(columns: [])
    }

    nonisolated public static func _tableColumnCount(inputs: _TableColumnInputs) -> Int? { return 0 }
}

nonisolated public struct TableColumn<RowValue: Identifiable, Sort: SortComparator, Content: View, Label: View>:
    TableColumnContent {
    public typealias TableRowValue = RowValue
    public typealias TableColumnSortComparator = Sort
    public typealias TableColumnBody = Never

    let label: Label
    let content: (RowValue) -> Content
    let comparator: Sort?
    var widths: (CGFloat?, CGFloat?, CGFloat?) = (nil, nil, nil)

    public static func _makeContent(content: _GraphValue<Self>, inputs: _TableColumnInputs) -> _TableColumnOutputs {
        let value = content.value
        return _TableColumnOutputs(columns: [TableColumnDisplay(
            label: AnyView(value.label), cell: { row in
                guard let row = row as? RowValue else { return AnyView(EmptyView()) }
                return AnyView(value.content(row))
            }, sort: value.comparator, width: value.widths)])
    }

    public static func _tableColumnCount(inputs: _TableColumnInputs) -> Int? { return 1 }

    public func width(_ width: CGFloat? = nil) -> Self { return self.width(min: width, ideal: width, max: width) }

    public func width(min: CGFloat? = nil, ideal: CGFloat? = nil, max: CGFloat? = nil) -> Self {
        var changed = self
        changed.widths = (min, ideal, max)
        return changed
    }
}

nonisolated public struct TableColumnForEach<
    Data: RandomAccessCollection, ID: Hashable, RowValue: Identifiable, Sort: SortComparator,
    Content: TableColumnContent
>: TableColumnContent where RowValue == Content.TableRowValue, Sort == Content.TableColumnSortComparator {
    public typealias TableRowValue = RowValue
    public typealias TableColumnSortComparator = Sort
    public typealias TableColumnBody = Never

    public var data: Data
    public var content: (Data.Element) -> Content
    let identify: (Data.Element) -> ID

    public init(
        _ data: Data, id: KeyPath<Data.Element, ID>,
        @TableColumnBuilder<RowValue, Sort> content: @escaping (Data.Element) -> Content
    ) {
        self.data = data
        self.content = content
        self.identify = { $0[keyPath: id] }
    }

    public init(_ data: Data, @TableColumnBuilder<RowValue, Sort> content: @escaping (Data.Element) -> Content)
    where Data.Element: Identifiable, ID == Data.Element.ID {
        self.init(data, id: \.id, content: content)
    }

    public init(_ data: Range<Int>, @TableColumnBuilder<RowValue, Sort> content: @escaping (Int) -> Content)
    where Data == Range<Int>, ID == Int {
        self.init(data, id: \.self, content: content)
    }

    public static func _makeContent(content: _GraphValue<Self>, inputs: _TableColumnInputs) -> _TableColumnOutputs {
        let columns = content.value
        let all = columns.data.flatMap { element in
            let made = Content._makeContent(content: _GraphValue(columns.content(element)), inputs: inputs)
            return made.columns
        }
        return _TableColumnOutputs(columns: all)
    }
}
