// One scrolled view: how its content lies in it, where it is, and how it gets somewhere else.
//
// Used by `ScrollView`, which makes one, and by what looks for the scrolled view around it: lazy stacks, positions,
// targets and effects that follow the scrolling. Uses UIKit's `UIScrollView` for fingers and indicators.
//
// Main parts, in order: `ScrollWatcher`, what the views above want to know; `ScrollFinder`, which finds scrolled views
// below; `ScrollGoal`, and `ScrolledArea` with its layout, its places, its goals and what it tells.

import QuartzCore
import UIKit

/// What a view above wants of the first scrolled view in it.
final class ScrollWatcher {
    var geometryChanged: ((ScrollGeometry) -> Void)?
    var phaseChanged: ((ScrollPhase, ScrollPhase, ScrollPhaseChangeContext) -> Void)?
    /// Looks at the views marked as targets, by name, and the part of the content that is seen.
    var targetsMoved: (([(name: [AnyHashable], place: CGRect)], CGRect) -> Void)?
    /// The place a program keeps, if it does.
    var position: KeptPosition?
    /// Told once each layout is done.
    var flash: (() -> Bool)?
}

/// Finds a place for a program that asks by name, in the scrolled views inside of a view.
final class ScrollFinder {
    private struct Entry { weak var area: ScrolledArea? }
    private var entries: [Entry] = []

    func add(_ area: ScrolledArea) {
        entries.removeAll { $0.area == nil }
        if !entries.contains(where: { $0.area === area }) { entries.append(Entry(area: area)) }
    }

    func scroll(to goal: ScrollGoal) { entries.forEach { $0.area?.scroll(to: goal) } }
}

/// Where to scroll to.
struct ScrollGoal {
    enum Place {
        case view(AnyHashable, UnitPoint?)
        case edge(Edge)
        case point(x: CGFloat?, y: CGFloat?)
    }
    let place: Place
    let transaction: Transaction
}

/// A scroll view that adds SwiftUI's safe-area insets through `adjustedContentInset`,
/// leaving `contentInset` to margins.
private final class ScrolledView: UIScrollView {
    var safeInsets = UIEdgeInsets.zero

    override var safeAreaInsets: UIEdgeInsets {
        let base = super.safeAreaInsets
        return UIEdgeInsets(
            top: base.top + safeInsets.top, left: base.left + safeInsets.left,
            bottom: base.bottom + safeInsets.bottom, right: base.right + safeInsets.right)
    }

    override var adjustedContentInset: UIEdgeInsets {
        let base = super.adjustedContentInset
        return UIEdgeInsets(
            top: base.top + safeInsets.top, left: base.left + safeInsets.left,
            bottom: base.bottom + safeInsets.bottom, right: base.right + safeInsets.right)
    }
}

final class ScrolledArea: NSObject, UIScrollViewDelegate {
    let axes: Axis.Set
    private let scrolledView: ScrolledView
    let view: UIScrollView
    let content = PartsView()
    private unowned let node: Node
    private(set) var settings = ScrollSettings()
    var environment = EnvironmentValues()
    var watchers: [ScrollWatcher] = []
    /// Gives the content anew for each layout.
    var items: () -> Item = { layered([], .center) }

    /// The room for the content, without what the insets take, and those.
    private(set) var containerSize = CGSize.zero
    private(set) var insets = EdgeInsets()
    /// Whether a view inside takes its size from that room.
    var isRoomAsked = false
    private var contentSize = CGSize.zero
    private var wasArranged = false
    private var isArranging = false
    /// What there is to do when it is scrolled, besides moving the content.
    private var isFollowed = false
    var scrollLayoutFollowsOffset = false

    init(_ axes: Axis.Set, _ node: Node) {
        self.axes = axes
        self.node = node
        let scrolledView = ScrolledView(frame: .zero)
        self.scrolledView = scrolledView
        self.view = scrolledView
        super.init()
        view.addSubview(content)
        view.delegate = self
        view.contentInsetAdjustmentBehavior = .never
    }

    func scrolls(_ axis: Axis) -> Bool { return axes.contains(axis == .horizontal ? .horizontal : .vertical) }

    // MARK: Layout

    /// How large the whole is for an offer.
    func size(_ offer: ProposedViewSize) -> CGSize {
        let margins = settings.contentMargins
        // Views that take their size from the room here have to know it before it is there.
        if !wasArranged {
            let room = node.updates.host?.safeSize ?? .zero
            containerSize = CGSize(
                width: max(room.width - margins.width, 0), height: max(room.height - margins.height, 0))
        }
        let item = items()
        var size = item.size(
            contentOffer(offer.width.map { $0 - margins.width }, offer.height.map { $0 - margins.height }))
        size.width += margins.width
        size.height += margins.height
        if scrolls(.horizontal), let width = offer.width { size.width = width }
        if scrolls(.vertical), let height = offer.height { size.height = height }
        return size
    }

    private func contentOffer(_ width: CGFloat?, _ height: CGFloat?) -> ProposedViewSize {
        return ProposedViewSize(
            width: scrolls(.horizontal) ? nil : width.map { max($0, 0) },
            height: scrolls(.vertical) ? nil : height.map { max($0, 0) })
    }

    /// What the last placing was like, to repeat it for the content when only that moves.
    private var last: (size: CGSize, offer: ProposedViewSize, covered: EdgeInsets, direction: LayoutDirection)?

    func place(_ whole: Place, _ look: Look, _ host: PartsView, _ inputs: _ViewInputs) {
        // It reaches under what is covered, and keeps its content out of there while at rest.
        let covered = look.room?.insets(of: whole.rectangle) ?? EdgeInsets()
        host.show(view, whole.rectangle.inset(by: -covered), look, inputs)
        last = (whole.rectangle.size, whole.offer, covered, inputs.environment.layoutDirection)
        setUp()
        arrangeContent()
    }

    func use(_ settings: ScrollSettings) { self.settings = settings }

    private var legacy: LegacyScroll?
    private var lastLegacyOffset: CGPoint?
    private var requestedLegacyOffset: CGPoint?
    private var proxyCompletion: ((Bool) -> Void)?

    func useLegacy(_ legacy: LegacyScroll?) {
        self.legacy = legacy
        guard let legacy else { return }
        switch legacy.config.contentOffset {
        case let .initially(offset):
            if lastLegacyOffset == nil {
                lastLegacyOffset = offset
                requestedLegacyOffset = offset
            }
        case let .binding(binding):
            let offset = node.reading { binding.wrappedValue }
            if offset != lastLegacyOffset {
                lastLegacyOffset = offset
                requestedLegacyOffset = offset
            }
        }
    }

    func scrollFromProxy(to point: CGPoint, animated: Bool, completion: ((Bool) -> Void)?) {
        completeProxyScroll(false)
        guard point != view.contentOffset else {
            if let completion { node.updates.afterwards(.changed) { completion(true) } }
            return
        }
        proxyCompletion = completion
        if animated { change(to: .animating) }
        view.setContentOffset(point, animated: animated)
        if !animated { completeProxyScroll(true) }
    }

    private func completeProxyScroll(_ finished: Bool) {
        guard let completion = proxyCompletion else { return }
        proxyCompletion = nil
        node.updates.afterwards(.changed) { completion(finished) }
    }

    private func setUp() {
        let settings = settings
        let fits = [Axis.horizontal, .vertical].allSatisfy { contentSize[$0] <= containerSize[$0] }
        func bounces(_ behavior: ScrollBounceBehavior, _ axis: Axis) -> Bool {
            return scrolls(axis) && (behavior.kind != .basedOnSize || !fits && contentSize[axis] > containerSize[axis])
                && behavior.kind != .basedOnSize
        }
        let properties = settings.target?.properties(
            context: ScrollTargetBehaviorPropertiesContext(environment: environment, axes: axes))
        func set<Value: Equatable>(_ path: ReferenceWritableKeyPath<UIScrollView, Value>, _ value: Value) {
            if view[keyPath: path] != value { view[keyPath: path] = value }
        }
        set(\.isScrollEnabled, settings.isEnabled && environment.isEnabled)
        set(\.isDirectionalLockEnabled, environment[ScrollGestureAxisLockSetting.self] == .directional)
        set(\.clipsToBounds, settings.isClipped)
        set(\.showsVerticalScrollIndicator, scrolls(.vertical) && settings.verticalIndicator.isShown)
        set(\.showsHorizontalScrollIndicator, scrolls(.horizontal) && settings.horizontalIndicator.isShown)
        set(\.alwaysBounceVertical, bounces(settings.verticalBounce, .vertical))
        set(\.alwaysBounceHorizontal, bounces(settings.horizontalBounce, .horizontal))
        let rate = legacy.map { UIScrollView.DecelerationRate(rawValue: CGFloat($0.config.decelerationRate)) }
        set(\.decelerationRate, rate ?? (properties?.isFast == true ? .fast : .normal))
        if let config = legacy?.config {
            let proxy = _ScrollViewProxy(area: self, config: config)
            let directions = config.gestureProvider.scrollableDirections(proxy: proxy)
            set(\.delaysContentTouches, !config.stopDraggingImmediately)
            set(\.isScrollEnabled, settings.isEnabled && environment.isEnabled && !directions.isEmpty
                && config.gestureProvider.gestureMask(proxy: proxy).contains(.gesture))
        }
        set(\.isPagingEnabled, properties?.isPaging == true)
        switch settings.keyboard.kind {
        case .immediately: set(\.keyboardDismissMode, .onDrag)
        case .interactively: set(\.keyboardDismissMode, .interactive)
        default: set(\.keyboardDismissMode, .none)
        }
    }

    /// Lays the content out for where it is, and sees to its goals.
    func arrangeContent() {
        guard let last, !isArranging else { return }
        isArranging = true
        defer { isArranging = false }
        let margins = settings.contentMargins
        var along = EdgeInsets()
        if scrolls(.vertical) { (along.top, along.bottom) = (last.covered.top, last.covered.bottom) }
        if scrolls(.horizontal) { (along.leading, along.trailing) = (last.covered.leading, last.covered.trailing) }
        insets = margins + along
        let room = CGSize(
            width: max(last.size.width - margins.width, 0), height: max(last.size.height - margins.height, 0))
        if room != containerSize {
            containerSize = room
            if isRoomAsked { node.updates.arrangeAgain() }
        }
        let isMirrored = last.direction == .rightToLeft
        let marginInset = UIEdgeInsets(
            top: margins.top, left: isMirrored ? margins.trailing : margins.leading, bottom: margins.bottom,
            right: isMirrored ? margins.leading : margins.trailing)
        if view.contentInset != marginInset { view.contentInset = marginInset }
        let safeInset = UIEdgeInsets(
            top: along.top, left: isMirrored ? along.trailing : along.leading, bottom: along.bottom,
            right: isMirrored ? along.leading : along.trailing)
        scrolledView.safeInsets = safeInset
        let indicators = settings.indicatorMargins + along
        let indicatorInset = UIEdgeInsets(
            top: indicators.top, left: indicators.leading, bottom: indicators.bottom, right: indicators.trailing)
        if view.verticalScrollIndicatorInsets != indicatorInset
            || view.horizontalScrollIndicatorInsets != indicatorInset
        {
            (view.verticalScrollIndicatorInsets, view.horizontalScrollIndicatorInsets) = (
                indicatorInset, indicatorInset
            )
        }

        let item = items()
        let offer = contentOffer(containerSize.width, containerSize.height)
        let measureOffer = contentOffer(
            last.offer.width.map { $0 - margins.width } ?? containerSize.width,
            last.offer.height.map { $0 - margins.height } ?? containerSize.height)
        let size = item.size(measureOffer)
        let isOther = size != contentSize || !wasArranged
        if isOther {
            let held = heldAnchors()
            contentSize = size
            view.contentSize = size
            settle(held)
        }
        if let requested = requestedLegacyOffset {
            requestedLegacyOffset = nil
            let request = ScrollGoal(place: .point(x: requested.x, y: requested.y), transaction: .now)
            if let offset = offset(for: request) { view.contentOffset = offset }
        }
        follow(movingGoal: true)
        // Content that is smaller than its room across the scrolling lies in the middle of it.
        var shift = CGPoint(
            x: scrolls(.horizontal) ? 0 : last.covered.leading, y: scrolls(.vertical) ? 0 : last.covered.top)
        for axis in Axis.allCases where !scrolls(axis) || axes.contains([.horizontal, .vertical]) {
            shift[axis] += max((containerSize[axis] - size[axis]) / 2, 0)
        }
        if scrolls(.horizontal), !axes.contains(.vertical), isMirrored, containerSize.width > size.width {
            shift.x += containerSize.width - size.width
        }
        content.frame = CGRect(origin: shift, size: size)
        names = [:]
        marked = []
        lists = []
        let bounds = CGRect(origin: .zero, size: size)
        content.arrange {
            var look = Look().turned(last.direction, in: bounds)
            look.room = SafeRoom(
                inner: bounds,
                outer: bounds.inset(
                    by: EdgeInsets(
                        top: scrolls(.vertical) ? 0 : -last.covered.top,
                        leading: scrolls(.horizontal) ? 0 : -last.covered.leading,
                        bottom: scrolls(.vertical) ? 0 : -last.covered.bottom,
                        trailing: scrolls(.horizontal) ? 0 : -last.covered.trailing)))
            item.place(Place(bounds, offer), look, content)
        }
        wasArranged = true
        isFollowed = !lists.isEmpty
        keepPlace()
        follow(movingGoal: false)
        tell()
    }

    // MARK: Where it is

    /// The least and the furthest offset.
    func ends(_ axis: Axis) -> (least: CGFloat, most: CGFloat) {
        let (inset, size) = (view.adjustedContentInset, view.bounds.size)
        let least = axis == .horizontal ? -inset.left : -inset.top
        let end = contentSize[axis] + (axis == .horizontal ? inset.right : inset.bottom) - size[axis]
        guard end < least else { return (least, end) }
        // Content smaller than its room lies where the program wants it.
        let anchor = settings.alignmentAnchor.map { axis == .horizontal ? $0.x : $0.y } ?? 0
        let place = least + (end - least) * anchor
        return (place, place)
    }

    private func part(_ anchor: UnitPoint?, _ axis: Axis) -> CGFloat? {
        guard let anchor else { return nil }
        let isMirrored = axis == .horizontal && last?.direction == .rightToLeft
        return axis == .vertical ? anchor.y : isMirrored ? 1 - anchor.x : anchor.x
    }

    /// Whether it rests at the anchor that it is to keep when its size changes.
    private func heldAnchors() -> [Axis] {
        guard wasArranged else { return [] }
        return Axis.allCases.filter { axis in
            guard scrolls(axis), let part = part(settings.changeAnchor, axis) else { return false }
            let ends = ends(axis)
            return abs(view.contentOffset[axis] - (ends.least + (ends.most - ends.least) * part)) < 1
        }
    }

    /// Puts the content where it belongs after a change of its size.
    private func settle(_ held: [Axis]) {
        var offset = view.contentOffset
        for axis in Axis.allCases where scrolls(axis) {
            let ends = ends(axis)
            if !wasArranged {
                let start = axis == .horizontal && last?.direction == .rightToLeft ? 1 : 0
                let part = part(settings.initialAnchor, axis) ?? CGFloat(start)
                offset[axis] = ends.least + (ends.most - ends.least) * part
            } else if held.contains(axis), let part = part(settings.changeAnchor, axis) {
                offset[axis] = ends.least + (ends.most - ends.least) * part
            } else if !isHeld {
                offset[axis] = max(min(offset[axis], ends.most), ends.least)
            }
        }
        if !scrolls(.horizontal) { offset.x = -view.adjustedContentInset.left }
        if !scrolls(.vertical) { offset.y = -view.adjustedContentInset.top }
        if offset != view.contentOffset { view.contentOffset = offset }
    }

    /// Whether a finger, or the way it was thrown, says where it is.
    private var isHeld: Bool { return view.isTracking || view.isDragging || view.isDecelerating }

    /// The part of the content that is seen now.
    var visible: CGRect {
        let bounds = view.bounds
        return bounds.moved(-content.frame.left, -content.frame.top)
    }

    /// The same as a part of `host`, which lies somewhere in the content.
    func visible(in host: PartsView) -> CGRect {
        return host === content ? visible : host.convert(visible, from: content)
    }

    var geometry: ScrollGeometry {
        var insets = insets
        if last?.direction == .rightToLeft { (insets.leading, insets.trailing) = (insets.trailing, insets.leading) }
        return ScrollGeometry(
            contentOffset: view.contentOffset, contentSize: contentSize, contentInsets: insets,
            containerSize: CGSize(
                width: max(view.bounds.size.width - insets.width, 0),
                height: max(view.bounds.size.height - insets.height, 0)))
    }

    /// Moves what is seen along with content above it that turned out larger or smaller than it was thought to be.
    func adjust(_ axis: Axis, _ way: CGFloat) {
        guard scrolls(axis), way != 0, !node.updates.transaction.scrollContentOffsetAdjustmentBehavior.isDisabled else {
            return
        }
        var offset = view.contentOffset
        offset[axis] += way
        view.contentOffset = offset
        node.updates.arrangeAgain()
    }

    // MARK: What lies where

    private var names: [AnyHashable: [(host: PartsView, rectangle: CGRect)]] = [:]
    private var marked: [(name: [AnyHashable], host: PartsView, rectangle: CGRect)] = []
    /// Lists with views that aren't made yet: they say where such a view will lie.
    private var lists: [ScrolledList] = []

    func note(_ name: AnyHashable, _ rectangle: CGRect, _ look: Look, _ host: PartsView) {
        names[name, default: []].append((host, look.real(rectangle)))
    }

    /// Notes a view that the content may come to rest at.
    func mark(_ names: [AnyHashable], _ rectangle: CGRect, _ look: Look, _ host: PartsView) {
        marked.append((names, host, look.real(rectangle)))
    }

    func add(_ list: ScrolledList) { lists.append(list) }

    private func inContent(_ host: PartsView, _ rectangle: CGRect) -> CGRect {
        return host === content ? rectangle : content.convert(rectangle, from: host)
    }

    func place(of name: AnyHashable) -> CGRect? {
        if let known = names[name]?.first { return inContent(known.host, known.rectangle) }
        for list in lists { if let place = list.place(of: name) { return inContent(list.host, place) } }
        return nil
    }

    var targets: [(name: [AnyHashable], place: CGRect)] {
        let listed = lists.flatMap { list in list.targets.map { ($0.name, inContent(list.host, $0.place)) } }
        return marked.map { ($0.name, inContent($0.host, $0.rectangle)) } + listed
    }

    // MARK: Goals

    private var goal: ScrollGoal?
    private var tries = 0
    /// The way to a goal that a program wants to see.
    private var way: Movement<CGPoint.AnimatableData>?

    func scroll(to goal: ScrollGoal) {
        self.goal = goal
        tries = 0
        node.updates.arrangeSoon()
    }

    /// The offset for a goal, or none if what it names isn't here.
    private func offset(for goal: ScrollGoal) -> CGPoint? {
        var offset = view.contentOffset
        func set(_ axis: Axis, _ value: CGFloat) {
            guard scrolls(axis) else { return }
            let ends = ends(axis)
            offset[axis] = max(min(value, ends.most), ends.least)
        }
        switch goal.place {
        case let .edge(edge):
            let isMirrored = last?.direction == .rightToLeft
            switch edge {
            case .top: set(.vertical, -.infinity)
            case .bottom: set(.vertical, .infinity)
            case .leading: set(.horizontal, isMirrored ? .infinity : -.infinity)
            case .trailing: set(.horizontal, isMirrored ? -.infinity : .infinity)
            }
        case let .point(x, y):
            if let x { set(.horizontal, x) }
            if let y { set(.vertical, y) }
        case let .view(name, anchor):
            guard let place = place(of: name)?.moved(content.frame.left, content.frame.top) else { return nil }
            let inset = view.adjustedContentInset
            for axis in Axis.allCases where scrolls(axis) {
                let before = axis == .horizontal ? inset.left : inset.top
                let room = view.bounds.size[axis] - before - (axis == .horizontal ? inset.right : inset.bottom)
                let (start, length) = (place.origin[axis], place.size[axis])
                if let part = part(anchor, axis) {
                    set(axis, start + (length - room) * part - before)
                } else if start < offset[axis] + before {
                    set(axis, start - (lists.compactMap { $0.gap(name) }.first ?? 0) - before)
                } else if start + length > offset[axis] + before + room {
                    set(axis, min(start, start + length - room) - before)
                }
            }
        }
        return offset
    }

    /// Goes on towards the goal there is.
    private func follow(movingGoal isBefore: Bool) {
        let updates = node.updates
        if let way, isBefore {
            if isHeld { return endWay() }
            var offset = CGPoint.zero
            offset.animatableData = way.value(at: updates.now)
            view.contentOffset = offset
            if way.isMoving { updates.keepMoving() } else { endWay() }
        }
        guard let goal, wasArranged else { return }
        guard let offset = offset(for: goal) else {
            if !isBefore { self.goal = nil }
            return
        }
        if goal.transaction.animation != nil, !goal.transaction.disablesAnimations {
            guard !isBefore else { return }
            self.goal = nil
            guard offset != view.contentOffset else { return }
            let way = Movement<CGPoint.AnimatableData>(view.contentOffset.animatableData)
            way.go(to: offset.animatableData, goal.transaction, environment, at: updates.now)
            self.way = way
            change(to: .animating)
            updates.keepMoving()
            return
        }
        way = nil
        if offset != view.contentOffset {
            view.contentOffset = offset
            // Views on the way there weren't made yet, so that the place may turn out to be another.
            if !isBefore { updates.arrangeAgain() }
        } else if !isBefore {
            self.goal = nil
        }
        tries += 1
        if tries > 8 { self.goal = nil }
    }

    private func endWay() {
        way?.finish()
        way = nil
        if phase == .animating { change(to: .idle) }
    }

    // MARK: Telling

    private(set) var phase = ScrollPhase.idle
    private var wasTold = false
    private var velocity = CGVector.zero

    private func change(to next: ScrollPhase) {
        guard next != phase || !wasTold else { return }
        let (before, context) = (phase, ScrollPhaseChangeContext(geometry: geometry, velocity: velocity))
        phase = next
        for watcher in watchers {
            guard let tell = watcher.phaseChanged else { continue }
            node.updates.afterwards(.changed) { tell(before, next, context) }
        }
    }

    private func tell() {
        if !wasTold {
            change(to: .idle)
            wasTold = true
        }
        let geometry = geometry
        for watcher in watchers {
            watcher.geometryChanged?(geometry)
            if let moved = watcher.targetsMoved { moved(targets, visible) }
            if watcher.flash?() == true { node.updates.afterwards { [weak view] in view?.flashScrollIndicators() } }
        }
    }

    /// Keeps a view that a program named at its place, and tells which one is there once a finger moved it.
    private func keepPlace() {
        for position in watchers.compactMap({ $0.position }) {
            position.look(self, isByUser: isHeld && phase != .animating)
        }
    }

    // MARK: UIKit's news

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        if let config = legacy?.config, case let .binding(binding) = config.contentOffset {
            let offset = scrollView.contentOffset
            if offset != lastLegacyOffset {
                lastLegacyOffset = offset
                node.updates.afterwards(.changed) { [weak self] in
                    guard self?.lastLegacyOffset == offset else { return }
                    if binding.wrappedValue != offset { binding.wrappedValue = offset }
                }
            }
        }
        guard !isArranging, wasArranged else { return }
        let updates = node.updates
        guard isFollowed || scrollLayoutFollowsOffset || updates.isWatching
            || watchers.contains(where: { $0.isInterested }) else { return }
        updates.arrangeNow { updates.arranging { arrangeContent() } }
    }

    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        completeProxyScroll(false)
        start = scrollView.contentOffset
        way = nil
        goal = nil
        change(to: .interacting)
    }

    /// Where it was when the finger came down.
    private var start = CGPoint.zero

    func scrollViewWillEndDragging(
        _ scrollView: UIScrollView, withVelocity velocity: CGPoint,
        targetContentOffset: UnsafeMutablePointer<CGPoint>
    ) {
        self.velocity = CGVector(dx: velocity.x, dy: velocity.y)
        if let target = legacy?.decelerationTarget(
            targetContentOffset.pointee, start,
            _Velocity(valuePerSecond: CGSize(width: velocity.x, height: velocity.y)),
            containerSize
        ) {
            targetContentOffset.pointee = target
            return
        }
        guard let behavior = settings.target else { return }
        // A behavior counts from where the content is at rest.
        let least = CGPoint(x: -scrollView.adjustedContentInset.left, y: -scrollView.adjustedContentInset.top)
        func target(_ offset: CGPoint) -> ScrollTarget {
            return ScrollTarget(
                rect: CGRect(origin: CGPoint(x: offset.x - least.x, y: offset.y - least.y), size: containerSize),
                anchor: nil)
        }
        let end = CGPoint(x: ends(.horizontal).most - least.x, y: ends(.vertical).most - least.y)
        var goal = target(targetContentOffset.pointee)
        let before = goal.rect
        let context = ScrollTargetBehaviorContext(
            originalTarget: target(start), velocity: self.velocity, contentSize: contentSize,
            containerSize: containerSize, axes: axes, environment: environment,
            targets: { [unowned self] in targets.map { $0.place } }, end: end)
        behavior.updateTarget(&goal, context: context)
        guard goal.rect != before else { return }
        var place = goal.rect.origin
        if let anchor = goal.anchor {
            place.x += (goal.rect.size.width - containerSize.width) * anchor.x
            place.y += (goal.rect.size.height - containerSize.height) * anchor.y
        }
        var offset = targetContentOffset.pointee
        if scrolls(.horizontal) { offset.x = place.x + least.x }
        if scrolls(.vertical) { offset.y = place.y + least.y }
        targetContentOffset.pointee = offset
    }

    func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        change(to: decelerate ? .decelerating : .idle)
        node.updates.finish()
    }

    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) {
        velocity = .zero
        change(to: .idle)
        node.updates.finish()
    }

    func scrollViewDidEndScrollingAnimation(_ scrollView: UIScrollView) {
        change(to: .idle)
        completeProxyScroll(true)
        node.updates.finish()
    }

    func scrollViewShouldScrollToTop(_ scrollView: UIScrollView) -> Bool { return scrolls(.vertical) }
}

extension ScrollWatcher {
    fileprivate var isInterested: Bool { return geometryChanged != nil || targetsMoved != nil || position != nil }
}

/// A list whose views are only made when they are seen.
struct ScrolledList {
    let host: PartsView
    let place: (AnyHashable) -> CGRect?
    /// How far a view is from the one before it.
    let gap: (AnyHashable) -> CGFloat?
    let targets: [(name: [AnyHashable], place: CGRect)]

    func place(of name: AnyHashable) -> CGRect? { return place(name) }
}
