// Shows a collection as pages in a scrolled area.
//
// Used by controls that show one page at a time.
// Uses scroll targets and a position binding to keep the selected page in step.
//
// Main parts, in order: page settings, page sizes, and scrolling.

import CoreGraphics

public struct _PagingViewConfig: Equatable {
    public enum Direction: Hashable { case vertical, horizontal }

    public var direction: Direction
    public var size: CGFloat?
    public var margin: CGFloat
    public var spacing: CGFloat
    public var constrainedDeceleration: Bool

    public init(
        direction: Direction = .horizontal, size: CGFloat? = nil, margin: CGFloat = 0, spacing: CGFloat = 0,
        constrainedDeceleration: Bool = true
    ) {
        (self.direction, self.size, self.margin, self.spacing) = (direction, size, margin, spacing)
        self.constrainedDeceleration = constrainedDeceleration
    }
}

nonisolated public struct _PagingView<Views: RandomAccessCollection>: View
where Views.Element: View, Views.Index: Hashable {
    public var views: Views
    public var page: Binding<Views.Index>?
    public var config: _PagingViewConfig
    public var scrollViewConfig: _ScrollViewConfig

    nonisolated public init(config: _PagingViewConfig = _PagingViewConfig(), page: Binding<Views.Index>? = nil,
                            views: Views) {
        (self.config, self.page, self.views) = (config, page, views)
        var settings = _ScrollViewConfig()
        settings.showsHorizontalIndicator = false
        settings.showsVerticalIndicator = false
        settings.decelerationRate = _ScrollViewConfig.decelerationRateFast
        scrollViewConfig = settings
    }

    nonisolated public init(direction: _PagingViewConfig.Direction, page: Binding<Views.Index>? = nil, views: Views) {
        self.init(config: _PagingViewConfig(direction: direction), page: page, views: views)
    }

    private var axes: Axis.Set { return config.direction == .horizontal ? .horizontal : .vertical }

    @ViewBuilder private func sizedPage(_ index: Views.Index) -> some View {
        if let size = config.size {
            views[index].frame(width: axes == .horizontal ? size : nil, height: axes == .vertical ? size : nil)
        } else {
            views[index].containerRelativeFrame(axes)
        }
    }

    private var pages: some View {
        ForEach(Array(views.indices), id: \.self) { index in
            sizedPage(index).id(index)
        }
    }

    @ViewBuilder private var track: some View {
        if axes == .horizontal {
            HStack(spacing: config.spacing) { pages }.scrollTargetLayout()
        } else {
            VStack(spacing: config.spacing) { pages }.scrollTargetLayout()
        }
    }

    @ViewBuilder private func selected<Content: View>(_ content: Content) -> some View {
        if let page {
            content.scrollPosition(id: Binding<Views.Index?>(
                get: { Optional(page.wrappedValue) },
                set: { value in if let value, page.wrappedValue != value { page.wrappedValue = value } }
            ), anchor: .center)
        } else {
            content
        }
    }

    nonisolated public var body: some View {
        let settings = scrollViewConfig
        let edges: Edge.Set = axes == .horizontal ? .horizontal : .vertical
        let limit: ViewAlignedScrollTargetBehavior.LimitBehavior = config.constrainedDeceleration
            ? .alwaysByOne : .never
        return selected(
            ScrollView(axes, showsIndicators: true) { track }
                .scrollDisabled(!settings.isScrollEnabled)
                .scrollIndicators(settings.showsHorizontalIndicator ? .automatic : .hidden, axes: .horizontal)
                .scrollIndicators(settings.showsVerticalIndicator ? .automatic : .hidden, axes: .vertical)
                .scrollTargetBehavior(ViewAlignedScrollTargetBehavior(limitBehavior: limit, anchor: .center))
                .contentMargins(edges, config.margin, for: .scrollContent)
        )
    }
}
