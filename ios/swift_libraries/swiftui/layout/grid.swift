// `Grid`: rows of views whose columns line up, all of them made at once.
//
// Used by programs. Uses `Layout`, which `GridLayout` is one of, and traits, by which views tell the grid what they
// want.
//
// Main parts, in order: `Grid` and `GridRow`, what a view can ask of its grid, `GridLayout`, which finds the cells and
// puts each view in its own, and `GridSharing`, which finds how large the columns and rows are.

import CoreGraphics

@frozen
nonisolated public struct Grid<Content: View>: View {
    @usableFromInline
    internal var _tree: _VariadicView.Tree<GridLayout, Content>
    public typealias Body = Never

    @inlinable
    nonisolated public init(
        alignment: Alignment = .center, horizontalSpacing: CGFloat? = nil, verticalSpacing: CGFloat? = nil,
        @ViewBuilder content: () -> Content
    ) {
        let root = GridLayout(
            alignment: alignment, horizontalSpacing: horizontalSpacing, verticalSpacing: verticalSpacing)
        _tree = .init(root) { content() }
    }

    public static func _makeView(view: _GraphValue<Grid<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        return _VariadicView.Tree._makeView(view: _GraphValue(view.value._tree), inputs: inputs)
    }
}

/// One row of a grid, which its views know it by.
private final class RowMark {
    var alignment: VerticalAlignment?
}

@frozen
nonisolated public struct GridRow<Content: View>: View {
    @usableFromInline
    internal var alignment: VerticalAlignment?
    @usableFromInline
    internal var content: Content
    public typealias Body = Never

    @inlinable
    nonisolated public init(alignment: VerticalAlignment? = nil, @ViewBuilder content: () -> Content) {
        self.alignment = alignment
        self.content = content()
    }

    public static func _makeView(view: _GraphValue<GridRow<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        let mark = inputs.node.kept["row"] as? RowMark ?? RowMark()
        inputs.node.kept["row"] = mark
        mark.alignment = view.value.alignment
        return listed(view.value.content, "content", inputs).changing { item in
            var item = item
            // A row in a row only holds more views of the outer one.
            item.traits[ObjectIdentifier(RowKey.self)] = Kept<RowMark?>(value: mark)
            return item
        }
    }

    public static func _makeViewList(
        view: _GraphValue<GridRow<Content>>, inputs: _ViewListInputs
    ) -> _ViewListOutputs { return _ViewListOutputs(made: _makeView(view: view, inputs: inputs.inputs)) }

    public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? {
        return Content._viewListCount(inputs: inputs)
    }
}

extension GridRow: ListShaped {
    static var isList: Bool { return true }
}

// MARK: What a view asks for

private struct RowKey: _ViewTraitKey { static var defaultValue: RowMark? { return nil } }
private struct CellCountKey: _ViewTraitKey { static var defaultValue: Int { return 1 } }
private struct CellAnchorKey: _ViewTraitKey { static var defaultValue: UnitPoint? { return nil } }
private struct ColumnAlignmentKey: _ViewTraitKey { static var defaultValue: AlignmentKey? { return nil } }
private struct UnsizedAxesKey: _ViewTraitKey { static var defaultValue: Axis.Set { return [] } }

extension View {
    @inlinable
    nonisolated public func gridCellColumns(_ count: Int) -> some View {
        return modifier(_GridCellSizeModifier(count: count, axis: .horizontal))
    }
    @inlinable
    nonisolated public func gridCellAnchor(_ anchor: UnitPoint) -> some View {
        return modifier(_GridAnchorModifier(anchor: anchor))
    }
    @inlinable
    nonisolated public func gridColumnAlignment(_ guide: HorizontalAlignment) -> some View {
        return modifier(_GridAlignmentModifier(alignment: guide.key))
    }
    @inlinable
    nonisolated public func gridCellUnsizedAxes(_ axes: Axis.Set) -> some View {
        return modifier(_GridUnsizedAxesModifier(axes: axes))
    }
}

/// Says `value` for `key` on all views in `made`, unless one inside has said something already.
private func saying<Key: _ViewTraitKey>(_ key: Key.Type, _ value: Key.Value, _ made: _ViewOutputs) -> _ViewOutputs {
    return made.changing { item in
        var item = item
        if item.traits[ObjectIdentifier(key)] == nil { item.traits[ObjectIdentifier(key)] = Kept(value: value) }
        return item
    }
}

@frozen
nonisolated public struct _GridCellSizeModifier: ViewModifier, BitwiseCopyable, Sendable {
    @usableFromInline
    internal var count: Int
    @usableFromInline
    internal var axis: Axis
    public typealias Body = Never
    @inlinable
    nonisolated internal init(count: Int, axis: Axis) {
        self.count = count
        self.axis = axis
    }
    public static func _makeView(
        modifier: _GraphValue<_GridCellSizeModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let made = body(_Graph(), inputs)
        // Rows are one high in every grid that a program can make.
        guard modifier.value.axis == .horizontal else { return made }
        return saying(CellCountKey.self, modifier.value.count, made)
    }
}

@frozen
nonisolated public struct _GridAnchorModifier: ViewModifier, BitwiseCopyable, Sendable {
    @usableFromInline
    internal var anchor: UnitPoint
    public typealias Body = Never
    @inlinable
    nonisolated internal init(anchor: UnitPoint) { self.anchor = anchor }
    public static func _makeView(
        modifier: _GraphValue<_GridAnchorModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return saying(CellAnchorKey.self, modifier.value.anchor, body(_Graph(), inputs)) }
}

@frozen
nonisolated public struct _GridAlignmentModifier: ViewModifier, BitwiseCopyable, Sendable {
    @usableFromInline
    internal var alignment: AlignmentKey
    public typealias Body = Never
    @inlinable
    nonisolated internal init(alignment: AlignmentKey) { self.alignment = alignment }
    public static func _makeView(
        modifier: _GraphValue<_GridAlignmentModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return saying(ColumnAlignmentKey.self, modifier.value.alignment, body(_Graph(), inputs)) }
}

@frozen
nonisolated public struct _GridUnsizedAxesModifier: ViewModifier, BitwiseCopyable, Sendable {
    @usableFromInline
    internal var axes: Axis.Set
    public typealias Body = Never
    @inlinable
    nonisolated internal init(axes: Axis.Set) { self.axes = axes }
    public static func _makeView(
        modifier: _GraphValue<_GridUnsizedAxesModifier>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return saying(UnsizedAxesKey.self, modifier.value.axes, body(_Graph(), inputs)) }
}

// MARK: The layout

/// One view with the columns it takes.
private struct Cell {
    let view: LayoutSubview
    let row: Int
    let columns: Range<Int>
    /// Whether it stands outside of rows, and so has a whole one.
    let isWhole: Bool
    let anchor: UnitPoint?
    let unsized: Axis.Set

    func size(_ width: CGFloat?, _ height: CGFloat?) -> CGSize {
        return view.sizeThatFits(
            ProposedViewSize(
                width: unsized.contains(.horizontal) ? nil : width, height: unsized.contains(.vertical) ? nil : height))
    }
}

/// The columns or the rows.
private struct Tracks {
    /// The line in each that its views share.
    var lines: [AlignmentKey] = []
    /// The gap after each but the last.
    var gaps: [CGFloat] = []
    var lengths: [CGFloat] = []

    /// The room of some tracks and what is between them.
    func length(_ some: Range<Int>) -> CGFloat {
        guard !some.isEmpty else { return 0 }
        return lengths[some].reduce(0, +) + gaps[some.dropLast()].reduce(0, +)
    }

    var whole: CGFloat { return length(lengths.indices) }

    /// Where a track begins.
    func start(_ number: Int) -> CGFloat { return length(0..<number) + (number > 0 ? gaps[number - 1] : 0) }
}

@frozen
nonisolated public struct GridLayout: _VariadicView.UnaryViewRoot, BitwiseCopyable {
    public var alignment: Alignment
    public var horizontalSpacing: CGFloat?
    public var verticalSpacing: CGFloat?
    public typealias Body = Never

    @inlinable
    nonisolated public init(
        alignment: Alignment = .center, horizontalSpacing: CGFloat? = nil, verticalSpacing: CGFloat? = nil
    ) {
        self.alignment = alignment
        self.horizontalSpacing = horizontalSpacing
        self.verticalSpacing = verticalSpacing
    }

    public static func _makeView(
        root: _GraphValue<GridLayout>, inputs: _ViewInputs, body: (_Graph, _ViewInputs) -> _ViewListOutputs
    ) -> _ViewOutputs { return _makeLayoutView(root: root, inputs: inputs, body: body) }
}

extension GridLayout {
    /// The cells, and the gaps and lines that don't depend on an offer.
    public struct Cache {
        fileprivate var cells: [Cell] = []
        fileprivate var columns = Tracks()
        fileprivate var rows = Tracks()
    }
}

extension GridLayout: Layout {
    public typealias AnimatableData = EmptyAnimatableData

    nonisolated public func makeCache(subviews: Subviews) -> Cache {
        var rows: [(mark: RowMark?, views: [LayoutSubview])] = []
        for view in subviews {
            let mark = view._trait(key: RowKey.self)
            if let mark, mark === rows.last?.mark {
                rows[rows.count - 1].views.append(view)
            } else {
                rows.append((mark, [view]))
            }
        }
        func count(_ view: LayoutSubview) -> Int { return max(view._trait(key: CellCountKey.self), 0) }
        let columns = rows.map { row in row.mark == nil ? 1 : row.views.reduce(0) { $0 + count($1) } }.max() ?? 0
        var cache = Cache()
        var columnLines: [Int: AlignmentKey] = [:]
        for (number, row) in rows.enumerated() {
            var end = 0
            for view in row.views {
                let own = row.mark == nil ? 0..<columns : end..<end + count(view)
                end = own.upperBound
                if own.count == 1, let line = view._trait(key: ColumnAlignmentKey.self),
                    columnLines[own.lowerBound] == nil
                {
                    columnLines[own.lowerBound] = line
                }
                cache.cells.append(
                    Cell(
                        view: view, row: number, columns: own, isWhole: row.mark == nil,
                        anchor: view._trait(key: CellAnchorKey.self), unsized: view._trait(key: UnsizedAxesKey.self)))
            }
        }
        cache.columns.lines = (0..<columns).map { columnLines[$0] ?? alignment.horizontal.key }
        cache.rows.lines = rows.map { ($0.mark?.alignment ?? alignment.vertical).key }
        cache.columns.gaps = gaps(columns, horizontalSpacing) { track in
            cache.cells.indices.dropLast().compactMap { index in
                let (one, next) = (cache.cells[index], cache.cells[index + 1])
                guard one.row == next.row, one.columns.upperBound == track + 1 else { return nil }
                return one.view.spacing.distance(to: next.view.spacing, along: .horizontal)
            }
        }
        cache.rows.gaps = gaps(rows.count, verticalSpacing) { track in
            let (above, below) = (cache.cells.filter { $0.row == track }, cache.cells.filter { $0.row == track + 1 })
            return above.flatMap { one in
                below.filter { $0.columns.overlaps(one.columns) }.map {
                    one.view.spacing.distance(to: $0.view.spacing, along: .vertical)
                }
            }
        }
        return cache
    }

    /// The gap after each track but the last: the widest that two neighbors like, if the program names none.
    private func gaps(_ count: Int, _ named: CGFloat?, _ liked: (Int) -> [CGFloat]) -> [CGFloat] {
        return (0..<max(count - 1, 0)).map { named ?? liked($0).max() ?? ViewSpacing.usual }
    }

    nonisolated public func updateCache(_ cache: inout Cache, subviews: Subviews) {
        cache = makeCache(subviews: subviews)
    }

    /// The columns and rows with their sizes for an offer.
    private func laid(_ offer: ProposedViewSize, _ cache: Cache) -> GridSharing {
        var sharing = GridSharing(offer, cache.cells, cache.columns, cache.rows)
        sharing.run()
        return sharing
    }

    nonisolated public func spacing(subviews: Subviews, cache: inout Cache) -> ViewSpacing {
        guard let first = subviews.first else { return ViewSpacing() }
        return subviews.dropFirst().reduce(first.spacing) { $0.union($1.spacing) }
    }

    nonisolated public func sizeThatFits(
        proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache
    ) -> CGSize {
        let laid = laid(proposal, cache)
        return CGSize(width: laid.columns.whole, height: laid.rows.whole)
    }

    nonisolated public func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Cache
    ) {
        let laid = laid(proposal, cache)
        let (columns, rows, offers) = (laid.columns, laid.rows, laid.finalOffers)
        let rooms = cache.cells.map { cell in
            CGSize(width: columns.length(cell.columns), height: rows.lengths[cell.row])
        }
        let sizes = zip(cache.cells, offers).map { $0.view.dimensions(in: $1) }
        /// How far the line that the cells of a track share is from its start.
        func line(_ track: Int, _ tracks: Tracks, _ axis: Axis) -> CGFloat {
            var (before, longest): (CGFloat, CGFloat) = (0, 0)
            let key = tracks.lines[track]
            for (cell, size) in zip(cache.cells, sizes) where cell.anchor == nil {
                guard axis == .vertical ? cell.row == track : cell.columns == track..<track + 1 else { continue }
                before = max(before, size.guide(key))
                longest = max(longest, axis == .vertical ? size.height : size.width)
            }
            // A track that is longer than its cells need has its line where an empty view of its size would.
            func usual(_ length: CGFloat) -> CGFloat {
                return ViewDimensions(size: CGSize(width: length, height: length)).guide(key)
            }
            return before + usual(tracks.lengths[track]) - usual(longest)
        }
        let columnLines = columns.lengths.indices.map { line($0, columns, .horizontal) }
        let rowLines = rows.lengths.indices.map { line($0, rows, .vertical) }
        for (index, cell) in cache.cells.enumerated() {
            let (room, size) = (rooms[index], sizes[index])
            var corner = CGPoint(
                x: bounds.origin.x + columns.start(cell.columns.lowerBound), y: bounds.origin.y + rows.start(cell.row))
            if let anchor = cell.anchor {
                corner.x += (room.width - size.width) * anchor.x
                corner.y += (room.height - size.height) * anchor.y
            } else {
                if cell.columns.count == 1, !cell.isWhole {
                    let column = cell.columns.lowerBound
                    corner.x += columnLines[column] - size.guide(columns.lines[column])
                } else if !cell.columns.isEmpty {
                    corner.x += ViewDimensions(size: room)[alignment.horizontal] - size[alignment.horizontal]
                }
                corner.y += rowLines[cell.row] - size.guide(rows.lines[cell.row])
            }
            cell.view.place(at: corner, proposal: offers[index])
        }
    }

    nonisolated public func explicitAlignment(
        of guide: HorizontalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews,
        cache: inout Cache
    ) -> CGFloat? { return nil }

    nonisolated public func explicitAlignment(
        of guide: VerticalAlignment, in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews,
        cache: inout Cache
    ) -> CGFloat? { return nil }
}

extension ViewDimensions {
    fileprivate func guide(_ key: AlignmentKey) -> CGFloat {
        return key.isVertical ? self[VerticalAlignment(key: key)] : self[HorizontalAlignment(key: key)]
    }
}

// MARK: Sharing the room

/// Finds how large the columns and rows are for an offer.
///
/// The cells are asked one after another, those that matter most and then those that can change least first. Each is
/// offered an equal share of what is left; a column or row whose cells were all asked gives the rest back.
private struct GridSharing {
    let offer: ProposedViewSize
    let cells: [Cell]
    var columns: Tracks
    var rows: Tracks
    /// What each cell was offered last, and what it took of that.
    private var offers: [ProposedViewSize]
    private var sizes: [CGSize]

    /// Of the cells that matter equally: how many, which were asked, and what is left for the others.
    private var level: [Int] = []
    private var isAsked: [Bool]
    private var rest = CGSize.zero
    private var doneColumns: Set<Int> = []
    private var doneRows: Set<Int> = []

    init(_ offer: ProposedViewSize, _ cells: [Cell], _ columns: Tracks, _ rows: Tracks) {
        (self.offer, self.cells, self.columns, self.rows) = (offer, cells, columns, rows)
        self.columns.lengths = columns.lines.map { _ in 0 }
        self.rows.lengths = rows.lines.map { _ in 0 }
        offers = cells.map { _ in .unspecified }
        sizes = cells.map { _ in .zero }
        isAsked = cells.map { _ in false }
    }

    mutating func run() {
        let priorities = cells.map { $0.view.priority }
        let changes = cells.map(change)
        for priority in Set(priorities).sorted(by: >) {
            level = cells.indices.filter { priorities[$0] == priority }
            (doneColumns, doneRows) = ([], [])
            rest = CGSize(
                width: (offer.width ?? 0) - columns.whole, height: (offer.height ?? 0) - rows.whole)
            var left = level.sorted { (changes[$0], $0) < (changes[$1], $1) }[...]
            while let first = left.first {
                let equals = left.prefix { changes[$0] == changes[first] }
                left = left.dropFirst(equals.count)
                ask(Array(equals))
            }
        }
        widen()
    }

    /// Makes columns wider for views that lie over several and need more.
    ///
    /// Spans sharing the same column range are combined by taking the widest cell, kept in order of
    /// first appearance. Columns linked by overlapping spans form connected groups.
    ///
    /// When a span runs after another column in its group was already widened past its single-column
    /// width, its added width is capped so the group does not grow past that row's own cells and gaps.
    /// Any remaining deficit goes equally to empty columns in the span, or to all columns if none are empty.
    ///
    /// Apple's answers differ in a few grids where a narrower span comes before wider ones that overlap
    /// it: Apple then adds less than this, by a rule that isn't known.
    private mutating func widen() {
        let alone = columns.lengths
        var grouped: [(range: Range<Int>, width: CGFloat, row: Int)] = []
        var positionByRange: [Range<Int>: Int] = [:]
        for (cell, size) in zip(cells, sizes) where cell.columns.count > 1 {
            if let existing = positionByRange[cell.columns] {
                if size.width > grouped[existing].width {
                    grouped[existing] = (cell.columns, size.width, cell.row)
                }
            } else {
                positionByRange[cell.columns] = grouped.count
                grouped.append((cell.columns, size.width, cell.row))
            }
        }
        guard !grouped.isEmpty else { return }
        var parent = Array(columns.lengths.indices)
        func root(of column: Int) -> Int {
            var current = column
            while parent[current] != current {
                parent[current] = parent[parent[current]]
                current = parent[current]
            }
            return current
        }
        for span in grouped {
            let base = root(of: span.range.lowerBound)
            for column in span.range.dropFirst() { parent[root(of: column)] = base }
        }
        for span in grouped {
            var more = span.width - columns.length(span.range)
            let groupRoot = root(of: span.range.lowerBound)
            let group = columns.lengths.indices.filter { root(of: $0) == groupRoot }
            if group.contains(where: { !span.range.contains($0) && columns.lengths[$0] > alone[$0] }) {
                let rowIndices = cells.indices.filter {
                    cells[$0].row == span.row && !cells[$0].columns.isEmpty
                        && root(of: cells[$0].columns.lowerBound) == groupRoot
                }
                let rowCellsWidth = rowIndices.reduce(CGFloat(0)) { $0 + sizes[$1].width }
                let rowGapIndices = rowIndices.dropLast().compactMap { index -> Int? in
                    let boundary = cells[index].columns.upperBound - 1
                    return boundary >= 0 && boundary < columns.gaps.count ? boundary : nil
                }
                let rowWidth = rowCellsWidth + rowGapIndices.reduce(CGFloat(0)) { $0 + columns.gaps[$1] }
                let groupColumnWidth = group.reduce(CGFloat(0)) { $0 + columns.lengths[$1] }
                let groupGapWidth = group.dropLast().reduce(CGFloat(0)) { total, column in
                    return column < columns.gaps.count ? total + columns.gaps[column] : total
                }
                more = min(more, rowWidth - (groupColumnWidth + groupGapWidth))
            }
            guard more > 0 else { continue }
            // Columns that no view has alone take it all, or else each the same.
            let empty = span.range.filter { columns.lengths[$0] == 0 }
            let wider = empty.isEmpty ? Array(span.range) : empty
            for column in wider { columns.lengths[column] += more / CGFloat(wider.count) }
        }
    }

    /// What each cell is offered in the end: the room it has, unless it filled that already.
    var finalOffers: [ProposedViewSize] {
        return cells.indices.map { index in
            let cell = cells[index]
            let room = CGSize(width: columns.length(cell.columns), height: rows.lengths[cell.row])
            return cell.unsized.isEmpty && sizes[index] == room ? offers[index] : ProposedViewSize(room)
        }
    }

    /// How much a cell can change: along how many sides without an end, and by how much along the others.
    private struct Change: Comparable {
        var endless = 0
        var length: CGFloat = 0
        static func < (first: Change, second: Change) -> Bool {
            return (first.endless, first.length) < (second.endless, second.length)
        }
    }

    private func change(_ cell: Cell) -> Change {
        guard offer.width != nil || offer.height != nil else { return Change() }
        let least = cell.size(offer.width.map { _ in 0 }, offer.height.map { _ in 0 })
        let most = cell.size(offer.width.map { _ in .infinity }, offer.height.map { _ in .infinity })
        var change = Change()
        for axis in Axis.allCases where most[axis] > least[axis] {
            if most[axis] == .infinity { change.endless += 1 } else { change.length += most[axis] - least[axis] }
        }
        return change
    }

    /// Offers the cells `some` their shares, and notes what they take.
    private mutating func ask(_ some: [Int]) {
        // As many shares as the row or column with the most of these cells needs.
        let across =
            rows.lengths.indices.map { row in
                level.reduce(0) { count, index in
                    guard cells[index].row == row else { return count }
                    return count + cells[index].columns.filter { !doneColumns.contains($0) }.count
                }
            }.max() ?? 0
        let along =
            columns.lengths.indices.map { column in
                level.filter { cells[$0].columns.contains(column) && !doneRows.contains(cells[$0].row) }.count
            }.max() ?? 0
        let share = CGSize(
            width: max(rest.width, 0) / CGFloat(max(across, 1)), height: max(rest.height, 0) / CGFloat(max(along, 1)))
        for index in some {
            let cell = cells[index]
            var width = cell.columns.reduce(0) { $0 + (doneColumns.contains($1) ? columns.lengths[$1] : share.width) }
            if cell.isWhole, cell.columns.allSatisfy({ doneColumns.contains($0) }) { width += max(rest.width, 0) }
            let gaps = columns.gaps[cell.columns.dropLast()].reduce(0, +)
            offers[index] = ProposedViewSize(
                width: offer.width.map { _ in max(width + gaps, columns.length(cell.columns)) },
                height: offer.height.map { _ in max(share.height, rows.lengths[cell.row]) })
            sizes[index] = cell.size(offers[index].width, offers[index].height)
        }
        for index in some {
            isAsked[index] = true
            let (cell, size) = (cells[index], sizes[index])
            rows.lengths[cell.row] = max(rows.lengths[cell.row], size.height)
            if cell.columns.count == 1 {
                let column = cell.columns.lowerBound
                columns.lengths[column] = max(columns.lengths[column], size.width)
            }
        }
        finish()
    }

    /// Takes what is no longer waited for out of the rest.
    private mutating func finish() {
        for row in Set(level.map { cells[$0].row }).subtracting(doneRows)
        where level.allSatisfy({ cells[$0].row != row || isAsked[$0] }) {
            doneRows.insert(row)
            rest.height -= rows.lengths[row]
        }
        // Columns that one view lies over are only done together.
        var waited = Set(level.filter { !isAsked[$0] && !cells[$0].isWhole }.flatMap { cells[$0].columns })
        let wide = level.map { cells[$0] }.filter { !$0.isWhole && $0.columns.count > 1 }
        while let more = wide.first(where: {
            !waited.isDisjoint(with: $0.columns) && !waited.isSuperset(of: $0.columns)
        }) {
            waited.formUnion(more.columns)
        }
        let known = Set(level.filter { !cells[$0].isWhole }.flatMap { cells[$0].columns })
        for column in known.subtracting(waited).subtracting(doneColumns) {
            doneColumns.insert(column)
            rest.width -= columns.lengths[column]
        }
    }
}
