// Lays out long lists line by line, and only makes the views of lines that are seen.
//
// Used by `lazy_stacks.swift`, for rows, columns and grids. Uses `ListEntry` for views that aren't made yet, and
// `ScrolledArea` for the part of the content that is seen.
//
// Main parts, in order: `LineStyle` and `Column`, what a list is to look like; the slots and lines a list is made of;
// `LazyLines`, which keeps the lengths of lines and decides which are made; and its placing.

import CoreGraphics

/// Which headers and footers stay in sight while their section does.
public struct PinnedScrollableViews: OptionSet, Sendable {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }
    public static let sectionHeaders = PinnedScrollableViews(rawValue: 1)
    public static let sectionFooters = PinnedScrollableViews(rawValue: 2)
}

/// One column of a grid, or one row of a grid that runs to the side.
struct Column {
    var start: CGFloat = 0
    var length: CGFloat
    var alignment: Alignment
}

struct LineStyle {
    /// Which way the lines follow one another.
    let axis: Axis
    /// The gap between lines, if a program names one.
    let spacing: CGFloat?
    /// How headers and views of a single column lie across the lines.
    let alignment: Alignment
    let pinned: PinnedScrollableViews
    /// The columns for a room across; none for a stack, whose views each have the whole line.
    let columns: ((CGFloat) -> [Column])?

    var across: Axis { return axis == .vertical ? .horizontal : .vertical }

    func offer(across: CGFloat?, along: CGFloat? = nil) -> ProposedViewSize {
        return axis == .vertical
            ? ProposedViewSize(width: across, height: along) : ProposedViewSize(width: along, height: across)
    }
}

/// A place in a list for one view, made or not.
private struct Slot {
    let key: PartKey
    let item: Item?
    /// The view it belongs to that is only made when it is seen.
    let later: LaterView?
    let section: SectionPlace?
}

private struct Line {
    /// The slots in it, by number.
    let slots: Range<Int>
    let role: SectionRole
    /// Counts the sections, and what lies between them.
    let section: Int
    var gap: CGFloat = 0
    var start: CGFloat = 0
    var length: CGFloat = 0
}

/// Everything known about the lines for one room across.
private struct Laid {
    var slots: [Slot]
    var lines: [Line]
    var columns: [Column]
    var length: CGFloat
    /// The lines that are seen, by number.
    var seen: Range<Int>
}

final class LazyLines {
    private unowned let node: Node
    /// The lengths of lines that were seen, by their first view, for each room across.
    private var lengths: [CGFloat: [PartKey: CGFloat]] = [:]
    /// Where the list began in what is scrolled, when it was last placed.
    private var lastStart: CGFloat = 0
    private var shown: [LaterKey: LaterView] = [:]
    /// Whether the view itself was rebuilt since its last placement, allowing off-screen rows to be dropped.
    private var wasRebuilt = true
    /// The first line that was seen, to keep it where it is when those above it turn out otherwise.
    private var firstSeen: (key: PartKey, start: CGFloat)?

    init(_ node: Node) { self.node = node }

    func markRebuilt() { wasRebuilt = true }

    /// All the lines as one part. `entries` gives what they hold now.
    func item(
        _ style: LineStyle, _ entries: [ListEntry], _ inputs: _ViewInputs, isMarking: Bool, estimate: CGFloat = 0
    ) -> Item {
        let area = inputs.around.scrolled
        var sizes: [CGFloat: CGFloat] = [:]
        let leaving = entries.flatMap { entry -> [Item] in
            if case let .part(item) = entry, item.isLeaving { return [item] }
            return []
        }
        func seen() -> ClosedRange<CGFloat> {
            guard let area, area.scrolls(style.axis) else {
                return 0...max(node.updates.host?.safeSize[style.axis] ?? 0, 0)
            }
            let start = area.visible.origin[style.axis] - lastStart
            return start...(start + max(area.view.bounds.size[style.axis], area.containerSize[style.axis]))
        }
        /// The room across that it takes of an offer: all of it, or what the first view would like.
        func across(_ offer: ProposedViewSize) -> CGFloat {
            if let offered = style.axis == .vertical ? offer.width : offer.height, offered < .infinity {
                return offered
            }
            guard let first = open(entries, 1).first?.item else { return 0 }
            return first.size(style.offer(across: nil))[style.across]
        }
        return Item(
            size: { [self] offer in
                let across = across(offer)
                let laid = lay(style, entries, across, seen(), estimate)
                sizes[across] = laid.length
                let width = laid.columns.last.map { max(across, $0.start + $0.length) } ?? across
                return style.axis == .vertical
                    ? CGSize(width: width, height: laid.length) : CGSize(width: laid.length, height: width)
            },
            place: { [self] whole, look, host in
                let (axis, rectangle) = (style.axis, whole.rectangle)
                var range = seen()
                if let area, area.scrolls(axis) {
                    let visible = look.laidOut(area.visible(in: host))
                    let start = visible.origin[axis] - rectangle.origin[axis]
                    lastStart = area.visible.origin[axis] - start
                    range = start...(start + visible.size[axis])
                }
                let across = across(ProposedViewSize(rectangle.size))
                let laid = lay(style, entries, across, range, estimate)
                if let known = sizes[across], abs(known - laid.length) > 0.01 { node.updates.arrangeAgain() }
                place(laid, style, rectangle, range, look, host, area, isMarking)
                leaving.forEach { $0.place(.nowhere, look, host) }
                keepInSight(laid, area, axis)
            })
    }

    // MARK: Lines

    /// The slots of `entries`, of which the first `count` are made if they aren't.
    private func open(_ entries: [ListEntry], _ count: Int = 0) -> [Slot] {
        var slots: [Slot] = []
        func add(_ entries: [ListEntry], _ later: LaterView?, _ section: SectionPlace?) {
            for (number, entry) in entries.enumerated() {
                switch entry {
                case let .part(item):
                    guard !item.isLeaving else { continue }
                    let key = PartKey(view: later?.key, number: number)
                    slots.append(Slot(key: key, item: item, later: later, section: item.section ?? section))
                case let .later(view):
                    let section = view.section ?? section
                    if slots.count < count || view.node() != nil {
                        add(view.openedOut(), view, section)
                    } else {
                        slots.append(
                            Slot(key: PartKey(view: view.key, number: -1), item: nil, later: view, section: section))
                    }
                }
            }
        }
        add(entries, nil, nil)
        return slots
    }

    /// Puts the slots into lines: headers and footers have one of their own, the others share as many as fit.
    private func lines(_ slots: [Slot], _ style: LineStyle, _ count: Int) -> [Line] {
        var lines: [Line] = []
        var (section, start) = (0, 0)
        for (index, slot) in slots.enumerated() {
            let last = index > 0 ? slots[index - 1].section : slot.section
            let role = slot.section?.role ?? .content
            if index > 0, last?.mark !== slot.section?.mark { section += 1 }
            let isNew = index == 0 || last?.mark !== slot.section?.mark || (last?.role ?? .content) != role
            if isNew || role != .content || index - start >= count {
                lines.append(Line(slots: index..<index + 1, role: role, section: section))
                start = index
            } else {
                lines[lines.count - 1] = Line(slots: start..<index + 1, role: role, section: section)
            }
        }
        for index in lines.indices.dropFirst() {
            lines[index].gap = style.spacing ?? gap(slots, lines[index - 1], lines[index], style)
        }
        return lines
    }

    /// The gap that the views themselves like; those that aren't made yet are taken for usual ones.
    private func gap(_ slots: [Slot], _ first: Line, _ second: Line, _ style: LineStyle) -> CGFloat {
        guard style.columns == nil, let first = slots[first.slots.upperBound - 1].item,
            let second = slots[second.slots.lowerBound].item
        else { return ViewSpacing.usual }
        return first.spacing.distance(to: second.spacing, along: style.axis)
    }

    /// Finds out where each line is, and makes the views of those in `seen`.
    private func lay(
        _ style: LineStyle, _ entries: [ListEntry], _ across: CGFloat, _ seen: ClosedRange<CGFloat>, _ estimate: CGFloat
    ) -> Laid {
        let columns = style.columns?(across) ?? []
        var known = lengths[across] ?? [:]
        var frozenUsual: CGFloat?
        var measured: Set<PartKey> = []
        var laid = Laid(slots: [], lines: [], columns: columns, length: 0, seen: 0..<0)
        var passes = 0
        // Every pass opens one more line at most, so there may be as many as there are lines, and some to settle.
        while passes < 200 + laid.lines.count {
            passes += 1
            laid.slots = open(entries)
            laid.lines = lines(laid.slots, style, max(columns.count, 1))
            let mean = meanLength(laid, known)
            let hasEstimate = mean != nil || estimate > 0
            // Held from when the first two lines are known, so that the guesses don't move while lines are made.
            if frozenUsual == nil, known.count >= min(2, laid.lines.count) { frozenUsual = mean }
            let usual = frozenUsual ?? mean ?? estimate
            var end: CGFloat = 0
            var (first, last): (Int?, Int) = (nil, 0)
            for index in laid.lines.indices {
                laid.lines[index].start = end + laid.lines[index].gap
                laid.lines[index].length = known[laid.slots[laid.lines[index].slots.lowerBound].key] ?? usual
                end = laid.lines[index].start + laid.lines[index].length
                guard hasEstimate else { continue }
                let start = laid.lines[index].start
                let length = laid.lines[index].length
                let wasShown = laid.slots[laid.lines[index].slots].contains {
                    $0.later.map { shown[$0.key] != nil } ?? false
                }
                // A newly entered row waits until its middle crosses the leading edge;
                // one already shown stays while overlapping.
                let isSeen: Bool
                if wasShown {
                    let reachesPast = end > seen.lowerBound || end == start && end >= seen.lowerBound
                    isSeen = start < seen.upperBound && reachesPast
                } else {
                    let passesStart = length > 0 ? start + length / 2 >= seen.lowerBound : end >= seen.lowerBound
                    isSeen = start < seen.upperBound && passesStart
                }
                if isSeen { (first, last) = (first ?? index, index) }
            }
            laid.length = end
            laid.seen = first.map { $0..<last + 1 } ?? 0..<0
            var isDone = true
            // The first two are always measured, to guess the rest from.
            let guides = known.count < 2 ? Set(0..<min(2, laid.lines.count)) : []
            for index in guides.union(wanted(laid, style)).sorted() {
                let line = laid.lines[index]
                let missing = laid.slots[line.slots].filter { $0.item == nil }
                if !missing.isEmpty {
                    missing.forEach { _ = $0.later?.openedOut() }
                    isDone = false
                    break
                }
                let key = laid.slots[line.slots.lowerBound].key
                guard measured.insert(key).inserted else { continue }
                let length = length(line, laid, style, across)
                if known[key] != length {
                    known[key] = length
                    isDone = false
                }
            }
            if isDone { break }
        }
        guessRest(&laid, known)
        lengths[across] = known
        if lengths.count > 4 { lengths = [across: known] }
        return laid
    }

    /// How long the lines that were measured are on average, headers and footers aside if there are others.
    private func meanLength(_ laid: Laid, _ known: [PartKey: CGFloat]) -> CGFloat? {
        let content = laid.lines.filter { $0.role == .content }.compactMap {
            known[laid.slots[$0.slots.lowerBound].key]
        }
        let measured = content.isEmpty ? Array(known.values) : content
        return measured.isEmpty ? nil : measured.reduce(0, +) / CGFloat(measured.count)
    }

    /// Guesses the lines after those seen once more, from all that was measured by now.
    ///
    /// Lines before and among the seen ones stay where they are, so that nothing in sight moves.
    private func guessRest(_ laid: inout Laid, _ known: [PartKey: CGFloat]) {
        guard let usual = meanLength(laid, known) else { return }
        let first = laid.seen.isEmpty ? 0 : laid.seen.upperBound
        var end = first > 0 ? laid.lines[first - 1].start + laid.lines[first - 1].length : 0
        for index in first..<laid.lines.count {
            laid.lines[index].start = end + laid.lines[index].gap
            laid.lines[index].length = known[laid.slots[laid.lines[index].slots.lowerBound].key] ?? usual
            end = laid.lines[index].start + laid.lines[index].length
        }
        laid.length = end
    }

    /// The lines to have ready: those that are seen, and the headers and footers that stay in sight with them.
    private func wanted(_ laid: Laid, _ style: LineStyle) -> [Int] {
        guard !laid.seen.isEmpty, !style.pinned.isEmpty else { return Array(laid.seen) }
        let sections = Set(laid.lines[laid.seen].map { $0.section })
        return laid.lines.indices.filter { index in
            let line = laid.lines[index]
            return laid.seen.contains(index) || sections.contains(line.section) && isPinned(line, style)
        }
    }

    private func isPinned(_ line: Line, _ style: LineStyle) -> Bool {
        return line.role == .header && style.pinned.contains(.sectionHeaders)
            || line.role == .footer && style.pinned.contains(.sectionFooters)
    }

    private func column(_ number: Int, _ line: Line, _ laid: Laid, _ across: CGFloat, _ style: LineStyle) -> Column {
        guard line.role == .content, !laid.columns.isEmpty else {
            return Column(length: across, alignment: style.alignment)
        }
        return laid.columns[number]
    }

    private func length(_ line: Line, _ laid: Laid, _ style: LineStyle, _ across: CGFloat) -> CGFloat {
        return laid.slots[line.slots].enumerated().map { number, slot in
            let room = column(number, line, laid, across, style).length
            return slot.item?.size(style.offer(across: room))[style.axis] ?? 0
        }.max() ?? 0
    }

    // MARK: Placing

    private func place(
        _ laid: Laid, _ style: LineStyle, _ whole: CGRect, _ seen: ClosedRange<CGFloat>, _ look: Look,
        _ host: PartsView, _ area: ScrolledArea?, _ isMarking: Bool
    ) {
        let axis = style.axis
        let across = whole.size[style.across]
        func cell(_ line: Line, _ start: CGFloat, _ column: Column) -> CGRect {
            var cell = whole
            cell.origin[axis] += start
            cell.origin[style.across] += column.start
            cell.size[axis] = line.length
            cell.size[style.across] = column.length
            return cell
        }
        func cells(_ line: Line, _ start: CGFloat) -> [(slot: Slot, cell: CGRect, column: Column)] {
            return line.slots.enumerated().map { number, index in
                let column = column(number, line, laid, across, style)
                return (laid.slots[index], cell(line, start, column), column)
            }
        }
        var (items, places): ([Item], [Place]) = ([], [])
        var now: [LaterKey: LaterView] = [:]
        var active = wanted(laid, style)
        let activeKeys = Set(active.flatMap { laid.slots[laid.lines[$0].slots].compactMap { $0.later?.key } })
        let hasNewRow = activeKeys.contains { shown[$0] == nil }
        let hasKeptRow = activeKeys.contains { shown[$0] != nil }
        if !wasRebuilt, !hasNewRow, hasKeptRow {
            let kept = laid.lines.indices.filter { index in
                laid.slots[laid.lines[index].slots].contains { $0.later.map { shown[$0.key] != nil } ?? false }
            }
            active = Array(Set(active).union(kept)).sorted()
        }
        wasRebuilt = false
        for index in active {
            let line = laid.lines[index]
            let isPinned = isPinned(line, style)
            let start = isPinned ? pinned(line, laid, seen) : line.start
            for (slot, cell, column) in cells(line, start) {
                guard var item = slot.item else { continue }
                let offer = style.offer(across: column.length, along: style.columns == nil ? nil : line.length)
                if let later = slot.later { now[later.key] = later }
                // What stays in sight lies over the rest.
                if isPinned { item.traits[ObjectIdentifier(ZIndexTraitKey.self)] = Kept(value: Double(1 << 20)) }
                items.append(item)
                // A guide that a view gives itself only counts among views that are all there.
                var plain = item
                plain.guide = { _, _ in nil }
                places.append(aligned(plain, offer, in: cell, column.alignment))
            }
        }
        for (key, view) in shown where now[key] == nil { view.node()?.setAway(true) }
        now.values.forEach { $0.node()?.setAway(false) }
        shown = now
        placeAll(items, places, look, host)
        guard let area else { return }
        let all = { [unowned self] () -> [(slot: Slot, cell: CGRect)] in
            laid.lines.flatMap { line in cells(line, line.start).map { ($0.slot, look.real($0.cell)) } }
        }
        area.add(
            ScrolledList(
                host: host, place: { [self] name in all().first { names($0.slot).contains(name) }?.cell },
                gap: { [self] name in
                    laid.lines.first { laid.slots[$0.slots].contains { names($0).contains(name) } }?.gap
                },
                targets: isMarking ? all().map { (names($0.slot), $0.cell) } : []))
    }

    private func names(_ slot: Slot) -> [AnyHashable] {
        var names = slot.item?.identities ?? slot.later?.identity.map { [$0] } ?? []
        if let section = slot.section {
            names.append(AnyHashable(ListSectionIdentity(number: section.mark.number)))
        }
        return names
    }

    /// Where a header or footer lies that stays in sight as long as something of its section does.
    private func pinned(_ line: Line, _ laid: Laid, _ seen: ClosedRange<CGFloat>) -> CGFloat {
        let own = laid.lines.filter { $0.section == line.section && $0.role == .content }
        guard let first = own.first, let last = own.last else { return line.start }
        return line.role == .header
            ? max(line.start, min(seen.lowerBound, last.start + last.length - line.length))
            : min(line.start, max(seen.upperBound - line.length, first.start))
    }

    /// Keeps the first line that was seen at its place on the screen, though those above it may have changed.
    private func keepInSight(_ laid: Laid, _ area: ScrolledArea?, _ axis: Axis) {
        defer {
            firstSeen = laid.seen.first.map { (laid.slots[laid.lines[$0].slots.lowerBound].key, laid.lines[$0].start) }
        }
        guard let area, let firstSeen, laid.seen.first != 0,
            let line = laid.lines.first(where: { laid.slots[$0.slots.lowerBound].key == firstSeen.key }),
            abs(line.start - firstSeen.start) > 0.01, laid.lines[laid.seen].contains(where: { $0.start == line.start })
        else { return }
        area.adjust(axis, line.start - firstSeen.start)
    }
}
