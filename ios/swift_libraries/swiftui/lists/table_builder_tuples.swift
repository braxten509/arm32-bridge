// Lets table builders keep several expressions in their original order.
//
// Used by table row and column builders.
// Uses tuples to retain each expression's type.
//
// Main parts, in order: row tuples and column tuples.

import Foundation

extension TableRowBuilder {
    public static func buildBlock<Part1, Part2>(
        _ first: Part1,
        _ second: Part2
    ) -> TupleTableRowContent<Value, (Part1, Part2)>
    where
        Part1: TableRowContent, Part1.TableRowValue == Value,
        Part2: TableRowContent, Part2.TableRowValue == Value {
        let parts = (first, second)
        return TupleTableRowContent(parts, ofType: Value.self)
    }

    public static func buildBlock<Part1, Part2, Part3>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3
    ) -> TupleTableRowContent<Value, (Part1, Part2, Part3)>
    where
        Part1: TableRowContent, Part1.TableRowValue == Value,
        Part2: TableRowContent, Part2.TableRowValue == Value,
        Part3: TableRowContent, Part3.TableRowValue == Value {
        let parts = (first, second, third)
        return TupleTableRowContent(parts, ofType: Value.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4
    ) -> TupleTableRowContent<Value, (Part1, Part2, Part3, Part4)>
    where
        Part1: TableRowContent, Part1.TableRowValue == Value,
        Part2: TableRowContent, Part2.TableRowValue == Value,
        Part3: TableRowContent, Part3.TableRowValue == Value,
        Part4: TableRowContent, Part4.TableRowValue == Value {
        let parts = (first, second, third, fourth)
        return TupleTableRowContent(parts, ofType: Value.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5
    ) -> TupleTableRowContent<Value, (Part1, Part2, Part3, Part4, Part5)>
    where
        Part1: TableRowContent, Part1.TableRowValue == Value,
        Part2: TableRowContent, Part2.TableRowValue == Value,
        Part3: TableRowContent, Part3.TableRowValue == Value,
        Part4: TableRowContent, Part4.TableRowValue == Value,
        Part5: TableRowContent, Part5.TableRowValue == Value {
        let parts = (first, second, third, fourth, fifth)
        return TupleTableRowContent(parts, ofType: Value.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5, Part6>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5,
        _ sixth: Part6
    ) -> TupleTableRowContent<Value, (Part1, Part2, Part3, Part4, Part5, Part6)>
    where
        Part1: TableRowContent, Part1.TableRowValue == Value,
        Part2: TableRowContent, Part2.TableRowValue == Value,
        Part3: TableRowContent, Part3.TableRowValue == Value,
        Part4: TableRowContent, Part4.TableRowValue == Value,
        Part5: TableRowContent, Part5.TableRowValue == Value,
        Part6: TableRowContent, Part6.TableRowValue == Value {
        let parts = (first, second, third, fourth, fifth, sixth)
        return TupleTableRowContent(parts, ofType: Value.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5, Part6, Part7>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5,
        _ sixth: Part6,
        _ seventh: Part7
    ) -> TupleTableRowContent<Value, (Part1, Part2, Part3, Part4, Part5, Part6, Part7)>
    where
        Part1: TableRowContent, Part1.TableRowValue == Value,
        Part2: TableRowContent, Part2.TableRowValue == Value,
        Part3: TableRowContent, Part3.TableRowValue == Value,
        Part4: TableRowContent, Part4.TableRowValue == Value,
        Part5: TableRowContent, Part5.TableRowValue == Value,
        Part6: TableRowContent, Part6.TableRowValue == Value,
        Part7: TableRowContent, Part7.TableRowValue == Value {
        let parts = (first, second, third, fourth, fifth, sixth, seventh)
        return TupleTableRowContent(parts, ofType: Value.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5,
        _ sixth: Part6,
        _ seventh: Part7,
        _ eighth: Part8
    ) -> TupleTableRowContent<Value, (Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8)>
    where
        Part1: TableRowContent, Part1.TableRowValue == Value,
        Part2: TableRowContent, Part2.TableRowValue == Value,
        Part3: TableRowContent, Part3.TableRowValue == Value,
        Part4: TableRowContent, Part4.TableRowValue == Value,
        Part5: TableRowContent, Part5.TableRowValue == Value,
        Part6: TableRowContent, Part6.TableRowValue == Value,
        Part7: TableRowContent, Part7.TableRowValue == Value,
        Part8: TableRowContent, Part8.TableRowValue == Value {
        let parts = (first, second, third, fourth, fifth, sixth, seventh, eighth)
        return TupleTableRowContent(parts, ofType: Value.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5,
        _ sixth: Part6,
        _ seventh: Part7,
        _ eighth: Part8,
        _ ninth: Part9
    ) -> TupleTableRowContent<Value, (Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9)>
    where
        Part1: TableRowContent, Part1.TableRowValue == Value,
        Part2: TableRowContent, Part2.TableRowValue == Value,
        Part3: TableRowContent, Part3.TableRowValue == Value,
        Part4: TableRowContent, Part4.TableRowValue == Value,
        Part5: TableRowContent, Part5.TableRowValue == Value,
        Part6: TableRowContent, Part6.TableRowValue == Value,
        Part7: TableRowContent, Part7.TableRowValue == Value,
        Part8: TableRowContent, Part8.TableRowValue == Value,
        Part9: TableRowContent, Part9.TableRowValue == Value {
        let parts = (first, second, third, fourth, fifth, sixth, seventh, eighth, ninth)
        return TupleTableRowContent(parts, ofType: Value.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9, Part10>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5,
        _ sixth: Part6,
        _ seventh: Part7,
        _ eighth: Part8,
        _ ninth: Part9,
        _ tenth: Part10
    ) -> TupleTableRowContent<Value, (Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9, Part10)>
    where
        Part1: TableRowContent, Part1.TableRowValue == Value,
        Part2: TableRowContent, Part2.TableRowValue == Value,
        Part3: TableRowContent, Part3.TableRowValue == Value,
        Part4: TableRowContent, Part4.TableRowValue == Value,
        Part5: TableRowContent, Part5.TableRowValue == Value,
        Part6: TableRowContent, Part6.TableRowValue == Value,
        Part7: TableRowContent, Part7.TableRowValue == Value,
        Part8: TableRowContent, Part8.TableRowValue == Value,
        Part9: TableRowContent, Part9.TableRowValue == Value,
        Part10: TableRowContent, Part10.TableRowValue == Value {
        let parts = (first, second, third, fourth, fifth, sixth, seventh, eighth, ninth, tenth)
        return TupleTableRowContent(parts, ofType: Value.self)
    }
}

extension TableColumnBuilder {
    public static func buildBlock<Part1, Part2>(
        _ first: Part1,
        _ second: Part2
    ) -> TupleTableColumnContent<RowValue, Sort, (Part1, Part2)>
    where
        Part1: TableColumnContent, Part1.TableRowValue == RowValue,
        Part2: TableColumnContent, Part2.TableRowValue == RowValue {
        let parts = (first, second)
        return TupleTableColumnContent(parts, valueType: RowValue.self, sortType: Sort.self)
    }

    public static func buildBlock<Part1, Part2, Part3>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3
    ) -> TupleTableColumnContent<RowValue, Sort, (Part1, Part2, Part3)>
    where
        Part1: TableColumnContent, Part1.TableRowValue == RowValue,
        Part2: TableColumnContent, Part2.TableRowValue == RowValue,
        Part3: TableColumnContent, Part3.TableRowValue == RowValue {
        let parts = (first, second, third)
        return TupleTableColumnContent(parts, valueType: RowValue.self, sortType: Sort.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4
    ) -> TupleTableColumnContent<RowValue, Sort, (Part1, Part2, Part3, Part4)>
    where
        Part1: TableColumnContent, Part1.TableRowValue == RowValue,
        Part2: TableColumnContent, Part2.TableRowValue == RowValue,
        Part3: TableColumnContent, Part3.TableRowValue == RowValue,
        Part4: TableColumnContent, Part4.TableRowValue == RowValue {
        let parts = (first, second, third, fourth)
        return TupleTableColumnContent(parts, valueType: RowValue.self, sortType: Sort.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5
    ) -> TupleTableColumnContent<RowValue, Sort, (Part1, Part2, Part3, Part4, Part5)>
    where
        Part1: TableColumnContent, Part1.TableRowValue == RowValue,
        Part2: TableColumnContent, Part2.TableRowValue == RowValue,
        Part3: TableColumnContent, Part3.TableRowValue == RowValue,
        Part4: TableColumnContent, Part4.TableRowValue == RowValue,
        Part5: TableColumnContent, Part5.TableRowValue == RowValue {
        let parts = (first, second, third, fourth, fifth)
        return TupleTableColumnContent(parts, valueType: RowValue.self, sortType: Sort.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5, Part6>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5,
        _ sixth: Part6
    ) -> TupleTableColumnContent<RowValue, Sort, (Part1, Part2, Part3, Part4, Part5, Part6)>
    where
        Part1: TableColumnContent, Part1.TableRowValue == RowValue,
        Part2: TableColumnContent, Part2.TableRowValue == RowValue,
        Part3: TableColumnContent, Part3.TableRowValue == RowValue,
        Part4: TableColumnContent, Part4.TableRowValue == RowValue,
        Part5: TableColumnContent, Part5.TableRowValue == RowValue,
        Part6: TableColumnContent, Part6.TableRowValue == RowValue {
        let parts = (first, second, third, fourth, fifth, sixth)
        return TupleTableColumnContent(parts, valueType: RowValue.self, sortType: Sort.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5, Part6, Part7>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5,
        _ sixth: Part6,
        _ seventh: Part7
    ) -> TupleTableColumnContent<RowValue, Sort, (Part1, Part2, Part3, Part4, Part5, Part6, Part7)>
    where
        Part1: TableColumnContent, Part1.TableRowValue == RowValue,
        Part2: TableColumnContent, Part2.TableRowValue == RowValue,
        Part3: TableColumnContent, Part3.TableRowValue == RowValue,
        Part4: TableColumnContent, Part4.TableRowValue == RowValue,
        Part5: TableColumnContent, Part5.TableRowValue == RowValue,
        Part6: TableColumnContent, Part6.TableRowValue == RowValue,
        Part7: TableColumnContent, Part7.TableRowValue == RowValue {
        let parts = (first, second, third, fourth, fifth, sixth, seventh)
        return TupleTableColumnContent(parts, valueType: RowValue.self, sortType: Sort.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5,
        _ sixth: Part6,
        _ seventh: Part7,
        _ eighth: Part8
    ) -> TupleTableColumnContent<RowValue, Sort, (Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8)>
    where
        Part1: TableColumnContent, Part1.TableRowValue == RowValue,
        Part2: TableColumnContent, Part2.TableRowValue == RowValue,
        Part3: TableColumnContent, Part3.TableRowValue == RowValue,
        Part4: TableColumnContent, Part4.TableRowValue == RowValue,
        Part5: TableColumnContent, Part5.TableRowValue == RowValue,
        Part6: TableColumnContent, Part6.TableRowValue == RowValue,
        Part7: TableColumnContent, Part7.TableRowValue == RowValue,
        Part8: TableColumnContent, Part8.TableRowValue == RowValue {
        let parts = (first, second, third, fourth, fifth, sixth, seventh, eighth)
        return TupleTableColumnContent(parts, valueType: RowValue.self, sortType: Sort.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5,
        _ sixth: Part6,
        _ seventh: Part7,
        _ eighth: Part8,
        _ ninth: Part9
    ) -> TupleTableColumnContent<RowValue, Sort, (Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9)>
    where
        Part1: TableColumnContent, Part1.TableRowValue == RowValue,
        Part2: TableColumnContent, Part2.TableRowValue == RowValue,
        Part3: TableColumnContent, Part3.TableRowValue == RowValue,
        Part4: TableColumnContent, Part4.TableRowValue == RowValue,
        Part5: TableColumnContent, Part5.TableRowValue == RowValue,
        Part6: TableColumnContent, Part6.TableRowValue == RowValue,
        Part7: TableColumnContent, Part7.TableRowValue == RowValue,
        Part8: TableColumnContent, Part8.TableRowValue == RowValue,
        Part9: TableColumnContent, Part9.TableRowValue == RowValue {
        let parts = (first, second, third, fourth, fifth, sixth, seventh, eighth, ninth)
        return TupleTableColumnContent(parts, valueType: RowValue.self, sortType: Sort.self)
    }

    public static func buildBlock<Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9, Part10>(
        _ first: Part1,
        _ second: Part2,
        _ third: Part3,
        _ fourth: Part4,
        _ fifth: Part5,
        _ sixth: Part6,
        _ seventh: Part7,
        _ eighth: Part8,
        _ ninth: Part9,
        _ tenth: Part10
    ) -> TupleTableColumnContent<
        RowValue, Sort, (Part1, Part2, Part3, Part4, Part5, Part6, Part7, Part8, Part9, Part10)
    >
    where
        Part1: TableColumnContent, Part1.TableRowValue == RowValue,
        Part2: TableColumnContent, Part2.TableRowValue == RowValue,
        Part3: TableColumnContent, Part3.TableRowValue == RowValue,
        Part4: TableColumnContent, Part4.TableRowValue == RowValue,
        Part5: TableColumnContent, Part5.TableRowValue == RowValue,
        Part6: TableColumnContent, Part6.TableRowValue == RowValue,
        Part7: TableColumnContent, Part7.TableRowValue == RowValue,
        Part8: TableColumnContent, Part8.TableRowValue == RowValue,
        Part9: TableColumnContent, Part9.TableRowValue == RowValue,
        Part10: TableColumnContent, Part10.TableRowValue == RowValue {
        let parts = (first, second, third, fourth, fifth, sixth, seventh, eighth, ninth, tenth)
        return TupleTableColumnContent(parts, valueType: RowValue.self, sortType: Sort.self)
    }
}
