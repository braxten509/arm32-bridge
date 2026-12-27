// Rows, columns and grids that make their views only when they are scrolled into sight.
//
// Used by programs, mostly in a `ScrollView`. Uses `LazyLines`, which does the work.
//
// Main parts, in order: what all of them share, the two stacks, `GridItem` with how columns share their room, and the
// two grids.

import CoreGraphics

private func lazyLines<Content: View>(
    _ content: Content, _ style: LineStyle, _ inputs: _ViewInputs
) -> _ViewOutputs {
    let node = inputs.node
    let lines = node.kept["lines"] as? LazyLines ?? LazyLines(node)
    node.kept["lines"] = lines
    lines.markRebuilt()
    var inside = inputs
    inside.around = inside.around.alone
    (inside.around.isLazy, inside.around.isListed, inside.around.isMarkingTargets) = (true, true, false)
    inside.around.axis = style.axis
    let made = listed(content, "content", inside)
    return _ViewOutputs(
        items: { [lines.item(style, made.entries(), inputs, isMarking: inputs.around.isMarkingTargets)] },
        preferences: made.preferences)
}

nonisolated public struct LazyVStack<Content: View>: View {
    private let style: LineStyle
    private let content: Content
    public typealias Body = Never

    nonisolated public init(
        alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil, pinnedViews: PinnedScrollableViews = .init(),
        @ViewBuilder content: () -> Content
    ) {
        style = LineStyle(
            axis: .vertical, spacing: spacing, alignment: Alignment(horizontal: alignment, vertical: .center),
            pinned: pinnedViews, columns: nil)
        self.content = content()
    }

    public static func _makeView(view: _GraphValue<LazyVStack<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        return lazyLines(view.value.content, view.value.style, inputs)
    }
}

nonisolated public struct LazyHStack<Content: View>: View {
    private let style: LineStyle
    private let content: Content
    public typealias Body = Never

    nonisolated public init(
        alignment: VerticalAlignment = .center, spacing: CGFloat? = nil, pinnedViews: PinnedScrollableViews = .init(),
        @ViewBuilder content: () -> Content
    ) {
        style = LineStyle(
            axis: .horizontal, spacing: spacing, alignment: Alignment(horizontal: .center, vertical: alignment),
            pinned: pinnedViews, columns: nil)
        self.content = content()
    }

    public static func _makeView(view: _GraphValue<LazyHStack<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        return lazyLines(view.value.content, view.value.style, inputs)
    }
}

// MARK: Grids

public struct GridItem: Sendable {
    public enum Size: Sendable {
        case fixed(CGFloat)
        case flexible(minimum: CGFloat = 10, maximum: CGFloat = .infinity)
        /// As many columns as fit.
        case adaptive(minimum: CGFloat, maximum: CGFloat = .infinity)
    }

    public var size: Size
    public var spacing: CGFloat?
    public var alignment: Alignment?

    public init(_ size: Size = .flexible(), spacing: CGFloat? = nil, alignment: Alignment? = nil) {
        self.size = size
        self.spacing = spacing
        self.alignment = alignment
    }
}

extension GridItem: Equatable {}
extension GridItem.Size: Equatable {}

/// Shares `room` among columns: each takes its part of what those before it left.
private func columns(_ items: [GridItem], _ room: CGFloat, _ usual: Alignment, _ part: CGFloat) -> [Column] {
    let gaps = items.dropLast().reduce(0) { $0 + ($1.spacing ?? ViewSpacing.usual) }
    let fixed = items.reduce(CGFloat(0)) { sum, item in
        if case let .fixed(length) = item.size { return sum + length }
        return sum
    }
    var rest = room - gaps - fixed
    var left = items.filter { if case .fixed = $0.size { return false } else { return true } }.count
    var columns: [Column] = []
    var end: CGFloat = 0
    func add(_ length: CGFloat, _ item: GridItem) {
        columns.append(Column(start: end, length: length, alignment: item.alignment ?? usual))
        end += length + (item.spacing ?? ViewSpacing.usual)
    }
    for item in items {
        let share = left > 0 ? rest / CGFloat(left) : 0
        let taken = end
        switch item.size {
        case let .fixed(length):
            add(length, item)
            continue
        case let .flexible(minimum, maximum): add(max(min(share, maximum), minimum), item)
        case let .adaptive(minimum, maximum):
            let gap = item.spacing ?? ViewSpacing.usual
            let count = share.isFinite ? max(((share + gap) / max(minimum + gap, 1)).rounded(.down), 1) : 1
            let length = max(min((share - gap * (count - 1)) / count, maximum), minimum)
            for _ in 0..<Int(count) { add(length, item) }
        }
        rest -= end - taken - (item.spacing ?? ViewSpacing.usual)
        left -= 1
    }
    // All of them together lie in the room as the grid is aligned.
    let whole = columns.last.map { $0.start + $0.length } ?? 0
    let shift = room.isFinite ? max(room - whole, 0) * part : 0
    return columns.map { Column(start: $0.start + shift, length: $0.length, alignment: $0.alignment) }
}

nonisolated public struct LazyVGrid<Content: View>: View {
    private let style: LineStyle
    private let content: Content
    public typealias Body = Never

    nonisolated public init(
        columns: [GridItem], alignment: HorizontalAlignment = .center, spacing: CGFloat? = nil,
        pinnedViews: PinnedScrollableViews = .init(), @ViewBuilder content: () -> Content
    ) {
        let whole = Alignment(horizontal: alignment, vertical: .center)
        let part = ViewDimensions(size: CGSize(width: 1, height: 1))[alignment]
        style = LineStyle(axis: .vertical, spacing: spacing, alignment: whole, pinned: pinnedViews) { room in
            SwiftUI.columns(columns, room, whole, part)
        }
        self.content = content()
    }

    public static func _makeView(view: _GraphValue<LazyVGrid<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        return lazyLines(view.value.content, view.value.style, inputs)
    }
}

nonisolated public struct LazyHGrid<Content: View>: View {
    private let style: LineStyle
    private let content: Content
    public typealias Body = Never

    nonisolated public init(
        rows: [GridItem], alignment: VerticalAlignment = .center, spacing: CGFloat? = nil,
        pinnedViews: PinnedScrollableViews = .init(), @ViewBuilder content: () -> Content
    ) {
        let whole = Alignment(horizontal: .center, vertical: alignment)
        let part = ViewDimensions(size: CGSize(width: 1, height: 1))[alignment]
        style = LineStyle(axis: .horizontal, spacing: spacing, alignment: whole, pinned: pinnedViews) { room in
            SwiftUI.columns(rows, room, whole, part)
        }
        self.content = content()
    }

    public static func _makeView(view: _GraphValue<LazyHGrid<Content>>, inputs: _ViewInputs) -> _ViewOutputs {
        return lazyLines(view.value.content, view.value.style, inputs)
    }
}
