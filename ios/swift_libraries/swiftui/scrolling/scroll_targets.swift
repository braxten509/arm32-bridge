// Where a scrolled view comes to rest: at whole pages, at views, or where a program says.
//
// Used by programs through `scrollTargetBehavior`, and by `ScrolledArea` when a finger lets go.
//
// Main parts, in order: `ScrollTarget` and the protocol, what a behavior is told, and the ready-made ones.

import CoreGraphics

public struct ScrollTarget: Hashable {
    /// The part of the content that is to be seen.
    public var rect: CGRect
    /// Which point of it to put at the same point of the view.
    public var anchor: UnitPoint?

    public static func == (first: ScrollTarget, second: ScrollTarget) -> Bool {
        return first.rect == second.rect && first.anchor == second.anchor
    }

    public func hash(into hasher: inout Hasher) {
        for number in [rect.left, rect.top, rect.size.width, rect.size.height] { hasher.combine(number) }
        hasher.combine(anchor)
    }
}

public protocol ScrollTargetBehavior {
    func updateTarget(_ target: inout ScrollTarget, context: TargetContext)
    func properties(context: PropertiesContext) -> Properties
    typealias TargetContext = ScrollTargetBehaviorContext
    typealias Properties = ScrollTargetBehaviorProperties
    typealias PropertiesContext = ScrollTargetBehaviorPropertiesContext
    static func _makeInputs(_ behavior: _GraphValue<Self>, inputs: inout _ViewInputs)
    func _updateEnvironment(_ environment: inout EnvironmentValues, context: _ScrollTargetBehaviorEnvironmentContext)
}

extension ScrollTargetBehavior {
    public func properties(context: PropertiesContext) -> Properties { return Properties() }
    public static func _makeInputs(_ behavior: _GraphValue<Self>, inputs: inout _ViewInputs) {}
    public func _updateEnvironment(
        _ environment: inout EnvironmentValues, context: _ScrollTargetBehaviorEnvironmentContext
    ) {}
}

public struct _ScrollTargetBehaviorEnvironmentContext {
    init() {}
}

@dynamicMemberLookup
public struct ScrollTargetBehaviorContext {
    /// Where it was when the finger came down.
    public let originalTarget: ScrollTarget
    public let velocity: CGVector
    public let contentSize: CGSize
    public let containerSize: CGSize
    public let axes: Axis.Set
    let environment: EnvironmentValues
    /// The views that a program marked as targets, by their places in the content.
    let targets: () -> [CGRect]
    /// The furthest it goes.
    let end: CGPoint

    public subscript<Value>(dynamicMember keyPath: KeyPath<EnvironmentValues, Value>) -> Value {
        return environment[keyPath: keyPath]
    }
}

public struct ScrollTargetBehaviorProperties: Equatable, Sendable {
    /// Whether one swipe goes only a short way.
    public var limitsScrolls = false
    var isPaging = false
    var isFast = false
    public init() {}
}

public struct ScrollTargetBehaviorPropertiesContext {
    public let environment: EnvironmentValues
    public let axes: Axis.Set
}

/// Runs `work` for each side that scrolls, with ways to read and write along it.
private func along(_ axes: Axis.Set, _ work: (Axis) -> Void) {
    for axis in Axis.allCases where axes.contains(axis == .horizontal ? .horizontal : .vertical) { work(axis) }
}

extension CGPoint {
    public subscript(axis: Axis) -> CGFloat {
        get { return axis == .horizontal ? x : y }
        set { if axis == .horizontal { x = newValue } else { y = newValue } }
    }
}

extension CGSize {
    public subscript(axis: Axis) -> CGFloat {
        get { return axis == .horizontal ? width : height }
        set { if axis == .horizontal { width = newValue } else { height = newValue } }
    }
}

// MARK: Pages

public struct PagingScrollTargetBehavior: ScrollTargetBehavior {

    public static func _makeInputs(_ behavior: _GraphValue<Self>, inputs: inout _ViewInputs) {
        inputs.environment.scroll.target = behavior.value
    }
    /// It needs no settings of its own.
    public func _updateEnvironment(
        _ environment: inout EnvironmentValues, context: _ScrollTargetBehaviorEnvironmentContext
    ) {}
    private let pageCount: Int?
    public init() { pageCount = nil }
    @usableFromInline
    internal init(pageCount: Int?) { self.pageCount = pageCount }

    public func properties(context: PropertiesContext) -> Properties {
        var properties = Properties()
        (properties.isPaging, properties.isFast) = (true, true)
        return properties
    }

    public func updateTarget(_ target: inout ScrollTarget, context: TargetContext) {
        let velocity = CGPoint(x: context.velocity.dx, y: context.velocity.dy)
        along(context.axes) { axis in
            let page = context.containerSize[axis]
            guard page > 0 else { return }
            var goal = (target.rect.origin[axis] / page).rounded()
            // A swipe goes on to the next page, however short it was.
            let start = (context.originalTarget.rect.origin[axis] / page).rounded()
            if velocity[axis] > 0 { goal = max(goal, start + 1) }
            if velocity[axis] < 0 { goal = min(goal, start - 1) }
            if let pageCount { goal = max(min(goal, start + CGFloat(pageCount)), start - CGFloat(pageCount)) }
            target.rect.origin[axis] = max(min(goal * page, context.end[axis]), 0)
        }
    }
}

extension ScrollTargetBehavior where Self == PagingScrollTargetBehavior {
    @export(implementation)
    public static var paging: PagingScrollTargetBehavior { return .init() }
}

// MARK: Views

public struct ViewAlignedScrollTargetBehavior: ScrollTargetBehavior {

    public static func _makeInputs(_ behavior: _GraphValue<Self>, inputs: inout _ViewInputs) {
        inputs.environment.scroll.target = behavior.value
    }
    /// It needs no settings of its own.
    public func _updateEnvironment(
        _ environment: inout EnvironmentValues, context: _ScrollTargetBehaviorEnvironmentContext
    ) {}
    /// How many views one swipe may pass.
    public struct LimitBehavior {
        fileprivate enum Kind {
            case automatic
            case always
            case few
            case one
            case never
        }
        fileprivate let kind: Kind
        public static var automatic: LimitBehavior { return .init(kind: .automatic) }
        public static var always: LimitBehavior { return .init(kind: .always) }
        public static var alwaysByFew: LimitBehavior { return .init(kind: .few) }
        public static var alwaysByOne: LimitBehavior { return .init(kind: .one) }
        public static var never: LimitBehavior { return .init(kind: .never) }
    }

    private let limit: LimitBehavior
    private let anchor: UnitPoint?

    public init(limitBehavior: LimitBehavior = .automatic) { self.init(limitBehavior: limitBehavior, anchor: nil) }
    public init(anchor: UnitPoint?) { self.init(limitBehavior: .automatic, anchor: anchor) }
    public init(limitBehavior: LimitBehavior, anchor: UnitPoint?) { (limit, self.anchor) = (limitBehavior, anchor) }

    /// Whether a swipe is held short: across a narrow screen it is, unless a program wants otherwise.
    private func isLimited(_ environment: EnvironmentValues, _ axes: Axis.Set) -> Bool {
        switch limit.kind {
        case .never: return false
        case .automatic: return axes == .horizontal && environment.horizontalSizeClass == .compact
        default: return true
        }
    }

    public func properties(context: PropertiesContext) -> Properties {
        var properties = Properties()
        properties.isFast = true
        properties.limitsScrolls = isLimited(context.environment, context.axes)
        return properties
    }

    public func updateTarget(_ target: inout ScrollTarget, context: TargetContext) {
        let views = context.targets()
        guard !views.isEmpty else { return }
        let velocity = CGPoint(x: context.velocity.dx, y: context.velocity.dy)
        let anchor = anchor ?? .topLeading
        along(context.axes) { axis in
            let part = axis == .horizontal ? anchor.x : anchor.y
            let room = context.containerSize[axis]
            /// Where each view is at rest, from the start on.
            let rests = Set(
                views.map { max(min($0.origin[axis] + ($0.size[axis] - room) * part, context.end[axis]), 0) }
            ).sorted()
            func nearest(_ place: CGFloat) -> Int {
                return rests.indices.min { abs(rests[$0] - place) < abs(rests[$1] - place) } ?? 0
            }
            var goal = nearest(target.rect.origin[axis])
            let start = nearest(context.originalTarget.rect.origin[axis])
            // A swipe goes on to the next one, however short it was.
            if velocity[axis] > 0 { goal = max(goal, start + 1) }
            if velocity[axis] < 0 { goal = min(goal, start - 1) }
            if isLimited(context.environment, context.axes) {
                var most = 1
                if limit.kind != .one, let pitch = zip(rests, rests.dropFirst()).map({ $1 - $0 }).min(), pitch > 0 {
                    most = max(Int(room / pitch), 1)
                }
                goal = max(min(goal, start + most), start - most)
            }
            target.rect.origin[axis] = rests[max(min(goal, rests.count - 1), 0)]
        }
    }
}

extension ScrollTargetBehavior where Self == ViewAlignedScrollTargetBehavior {
    @export(implementation)
    public static var viewAligned: ViewAlignedScrollTargetBehavior { return .init() }
    @export(implementation)
    public static func viewAligned(limitBehavior: ViewAlignedScrollTargetBehavior.LimitBehavior) -> Self {
        return .init(limitBehavior: limitBehavior)
    }
    @export(implementation)
    public static func viewAligned(anchor: UnitPoint?) -> Self { return .init(anchor: anchor) }
    @export(implementation)
    public static func viewAligned(
        limitBehavior: ViewAlignedScrollTargetBehavior.LimitBehavior, anchor: UnitPoint?
    ) -> Self { return .init(limitBehavior: limitBehavior, anchor: anchor) }
}

// MARK: Any behavior

@frozen
public struct AnyScrollTargetBehavior: ScrollTargetBehavior {
    public var base: any ScrollTargetBehavior
    @inlinable
    public init(_ base: some ScrollTargetBehavior) { self.base = base }
    @inlinable
    public func updateTarget(_ target: inout ScrollTarget, context: TargetContext) {
        base.updateTarget(&target, context: context)
    }
    @inlinable
    public func properties(context: PropertiesContext) -> Properties { return base.properties(context: context) }
    @inlinable
    public func _updateEnvironment(
        _ environment: inout EnvironmentValues, context: _ScrollTargetBehaviorEnvironmentContext
    ) { base._updateEnvironment(&environment, context: context) }
}
