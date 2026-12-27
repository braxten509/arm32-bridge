// `ScrollView`: content that may be larger than its room, and is moved by a finger.
//
// Used by programs. Uses `ScrolledArea`, which does the work.
//
// Main parts, in order: `ScrollView`, and the view that holds the area.

import UIKit

nonisolated public struct ScrollView<Content: View>: View {
    public var content: Content
    private var configuration: Configuration

    private struct Configuration {
        var axes: Axis.Set
        var showsIndicators: Bool
        var bouncingAxes: Axis.Set = []
        var isDisabled = false
    }

    nonisolated public var axes: Axis.Set {
        get { return configuration.axes }
        set { configuration.axes = newValue }
    }
    nonisolated public var showsIndicators: Bool {
        get { return configuration.showsIndicators }
        set { configuration.showsIndicators = newValue }
    }
    nonisolated public var _alwaysBounceAxes: Axis.Set {
        get { return configuration.bouncingAxes }
        set { configuration.bouncingAxes = newValue }
    }

    nonisolated public init(
        _ axes: Axis.Set = .vertical, showsIndicators: Bool = true, @ViewBuilder content: () -> Content
    ) {
        self.content = content()
        configuration = Configuration(axes: axes, showsIndicators: showsIndicators)
    }

    @export(implementation)
    nonisolated public init(_ axes: Axis.Set = .vertical, @ViewBuilder content: () -> Content) {
        self.init(axes, showsIndicators: true, content: content)
    }

    @usableFromInline
    nonisolated internal func scrollDisabled(_ disabled: Bool) -> ScrollView<Content> {
        var changed = self
        changed.configuration.isDisabled = disabled
        return changed
    }

    nonisolated public var body: some View {
        ScrolledContent(axes: axes, content: content) { [configuration] settings in
            if configuration.isDisabled { settings.isEnabled = false }
            if !configuration.showsIndicators {
                (settings.verticalIndicator, settings.horizontalIndicator) = (.hidden, .hidden)
            }
            if configuration.bouncingAxes.contains(.vertical) { settings.verticalBounce = .always }
            if configuration.bouncingAxes.contains(.horizontal) { settings.horizontalBounce = .always }
        }
    }
}

struct ScrolledContent<Content: View>: View {
    let axes: Axis.Set
    let content: Content
    var legacy: LegacyScroll? = nil
    let change: (inout ScrollSettings) -> Void
    typealias Body = Never

    nonisolated static func _makeView(
        view: _GraphValue<ScrolledContent<Content>>, inputs: _ViewInputs
    ) -> _ViewOutputs {
        let (node, scrolled) = (inputs.node, view.value)
        var area = node.kept["area"] as? ScrolledArea ?? ScrolledArea(scrolled.axes, node)
        if area.axes != scrolled.axes { area = ScrolledArea(scrolled.axes, node) }
        node.kept["area"] = area
        var settings = inputs.environment.scroll
        scrolled.change(&settings)
        area.use(settings)
        area.useLegacy(scrolled.legacy)
        area.environment = inputs.environment
        area.watchers = inputs.around.scrollWatchers
        inputs.around.scrollFinders.forEach { $0.add(area) }

        var inside = inputs
        inside.around = inside.around.alone
        inside.around.scrolled = area
        inside.around.scrollWatchers = []
        inside.around.axis = scrolled.axes == .horizontal ? .horizontal : .vertical
        let spot = spot(of: inputs)
        spot.visiblePart = { [unowned area] in CGRect(origin: .zero, size: area.view.bounds.size) }
        inside.around.spaces[ScrollSpaceName(axis: nil)] = spot
        for axis in Axis.allCases where area.scrolls(axis) { inside.around.spaces[ScrollSpaceName(axis: axis)] = spot }
        // What the content is told of scrolling, these settings would say again to another one inside.
        inside.environment.scroll = ScrollSettings.inside(settings)

        let made = make(scrolled.content, "content", inside)
        // Several views go below each other, whichever way the whole scrolls.
        area.items = {
            let items = made.items()
            return items.count == 1 ? items[0] : arranged(items, _VStackLayout(), inside)
        }
        var item = Item(size: { [unowned area] in area.size($0) }) { [unowned area] whole, look, host in
            spot.note(whole.rectangle, look, host)
            area.place(whole, look, host, inputs)
        }
        item.spacing = ViewSpacing()
        let outputs = _ViewOutputs(items: { [item] }, preferences: made.preferences)
        guard let legacy = scrolled.legacy else { return outputs }
        let proxy = _ScrollViewProxy(area: area, config: legacy.config)
        return outputs.telling(_ContainedScrollViewKey.self) { _ in [Kept(value: Optional(proxy))] }
    }
}

extension ScrollSettings {
    /// What still counts for scrolled views inside of one with `settings`.
    fileprivate static func inside(_ settings: ScrollSettings) -> ScrollSettings {
        var inside = settings
        (inside.contentMargins, inside.indicatorMargins) = (EdgeInsets(), EdgeInsets())
        (inside.initialAnchor, inside.changeAnchor, inside.alignmentAnchor) = (nil, nil, nil)
        inside.target = nil
        inside.legacy = nil
        return inside
    }
}
