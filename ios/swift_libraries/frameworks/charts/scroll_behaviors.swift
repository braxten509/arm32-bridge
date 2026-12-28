// Where a scrolled chart comes to rest: on round values, matching dates, category edges or pages.
//
// Used by programs through chartScrollTargetBehavior.
// Uses SwiftUI's scroll target behaviors and the chart proxy of the scrolled plot.
//
// Main parts, in order: the protocol and its context, limits and major steps, the value aligned behavior.

import Foundation
import SwiftUI

/// What a chart's scroll target behavior is told.
@dynamicMemberLookup
public struct ChartScrollTargetBehaviorContext {
    public var chartProxy: ChartProxy
    let scroll: ScrollTargetBehaviorContext

    public subscript<T>(dynamicMember keyPath: KeyPath<ScrollTargetBehaviorContext, T>) -> T {
        scroll[keyPath: keyPath]
    }
}

/// A scroll target behavior that thinks in the chart's values.
public protocol ChartScrollTargetBehavior: ScrollTargetBehavior {
    func updateTarget(_ target: inout ScrollTarget, context: ChartScrollTargetBehaviorContext)
}

extension ChartScrollTargetBehavior {
    public func updateTarget(_ target: inout ScrollTarget, context: ScrollTargetBehaviorContext) {
        guard let proxy = context[dynamicMember: \EnvironmentValues.chartScrollProxy] else { return }
        updateTarget(&target, context: ChartScrollTargetBehaviorContext(chartProxy: proxy, scroll: context))
    }
}

extension PagingScrollTargetBehavior: ChartScrollTargetBehavior {
    public func updateTarget(_ target: inout ScrollTarget, context: ChartScrollTargetBehaviorContext) {
        updateTarget(&target, context: context.scroll)
    }
}

/// Puts a chart's behavior, when one was asked for, on its scroll view.
struct ChartScrollBehaviorModifier: ViewModifier {
    let behavior: (any ChartScrollTargetBehavior)?

    func body(content: Content) -> some View {
        if let behavior {
            content.scrollTargetBehavior(AppliedChartBehavior(behavior: behavior))
        } else {
            content
        }
    }
}

private struct AppliedChartBehavior: ScrollTargetBehavior {
    let behavior: any ChartScrollTargetBehavior

    func updateTarget(_ target: inout ScrollTarget, context: TargetContext) {
        behavior.updateTarget(&target, context: context)
    }
}

/// Whether one swipe may go further than one screen.
public struct ValueAlignedLimitBehavior {
    enum Form { case automatic, always, never }
    var form: Form

    public static var automatic: ValueAlignedLimitBehavior { .init(form: .automatic) }
    public static var always: ValueAlignedLimitBehavior { .init(form: .always) }
    public static var never: ValueAlignedLimitBehavior { .init(form: .never) }
}

/// One step of an alignment: so much of a number, the next matching date, or a page.
enum AlignmentStep {
    case amount(Double)
    case matching(DateComponents)
    case page
}

/// The coarser places a long swipe comes to rest at.
public struct MajorValueAlignment<Value: Plottable> {
    var step: AlignmentStep

    public static func unit(_ unit: Value) -> MajorValueAlignment<Value> where Value: Numeric {
        return MajorValueAlignment(step: .amount(plotValue(unit).number ?? 0))
    }

    public static func matching(_ components: DateComponents) -> MajorValueAlignment<Value> where Value == Date {
        return MajorValueAlignment(step: .matching(components))
    }

    public static var page: MajorValueAlignment<Value> { MajorValueAlignment(step: .page) }
}

/// Comes to rest with a round value at the plot's leading edge.
public struct ValueAlignedChartScrollTargetBehavior: ChartScrollTargetBehavior {
    var x: AlignmentStep?
    var y: AlignmentStep?
    var xMajor: AlignmentStep?
    var yMajor: AlignmentStep?
    var limit = ValueAlignedLimitBehavior.automatic

    public init<T: Plottable & Numeric>(
        unit: T, majorAlignment: MajorValueAlignment<T>? = nil,
        limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) {
        x = .amount(plotValue(unit).number ?? 0)
        y = x
        xMajor = majorAlignment?.step
        yMajor = majorAlignment?.step
        limit = limitBehavior
    }

    public init(
        matching components: DateComponents, majorAlignment: MajorValueAlignment<Date>? = nil,
        limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) {
        x = .matching(components)
        y = x
        xMajor = majorAlignment?.step
        yMajor = majorAlignment?.step
        limit = limitBehavior
    }

    public init<X: Plottable & Numeric, Y: Plottable & Numeric>(
        xUnit: X, yUnit: Y, xMajorAlignment: MajorValueAlignment<X>? = nil,
        yMajorAlignment: MajorValueAlignment<Y>? = nil, limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) {
        x = .amount(plotValue(xUnit).number ?? 0)
        y = .amount(plotValue(yUnit).number ?? 0)
        xMajor = xMajorAlignment?.step
        yMajor = yMajorAlignment?.step
        limit = limitBehavior
    }

    public init(
        xMatching xComponents: DateComponents, yMatching yComponents: DateComponents,
        xMajorAlignment: MajorValueAlignment<Date>? = nil, yMajorAlignment: MajorValueAlignment<Date>? = nil,
        limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) {
        x = .matching(xComponents)
        y = .matching(yComponents)
        xMajor = xMajorAlignment?.step
        yMajor = yMajorAlignment?.step
        limit = limitBehavior
    }

    public init<Y: Plottable & Numeric>(
        xMatching xComponents: DateComponents, yUnit: Y, xMajorAlignment: MajorValueAlignment<Date>? = nil,
        yMajorAlignment: MajorValueAlignment<Y>? = nil, limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) {
        x = .matching(xComponents)
        y = .amount(plotValue(yUnit).number ?? 0)
        xMajor = xMajorAlignment?.step
        yMajor = yMajorAlignment?.step
        limit = limitBehavior
    }

    public init<X: Plottable & Numeric>(
        xUnit: X, yMatching yComponents: DateComponents, xMajorAlignment: MajorValueAlignment<X>? = nil,
        yMajorAlignment: MajorValueAlignment<Date>? = nil, limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) {
        x = .amount(plotValue(xUnit).number ?? 0)
        y = .matching(yComponents)
        xMajor = xMajorAlignment?.step
        yMajor = yMajorAlignment?.step
        limit = limitBehavior
    }

    public func updateTarget(_ target: inout ScrollTarget, context: ChartScrollTargetBehaviorContext) {
        let layout = context.chartProxy.layout
        let from = context.scroll.originalTarget.rect.origin, container = context.scroll.containerSize
        if context.scroll.axes.contains(.horizontal) {
            target.rect.origin.x = aligned(
                target.rect.origin.x, from: from.x, container.width, layout.x, x, xMajor, edge: 0)
        }
        if context.scroll.axes.contains(.vertical) {
            // An upwards axis is aligned by the value at the bottom edge.
            let edge = layout.y.kind == .categories ? 0 : container.height
            target.rect.origin.y = aligned(
                target.rect.origin.y, from: from.y, container.height, layout.y, y, yMajor, edge: edge)
        }
    }

    private func aligned(
        _ offset: CGFloat, from: CGFloat, _ length: CGFloat, _ scale: PlaceScale, _ step: AlignmentStep?,
        _ major: AlignmentStep?, edge: CGFloat
    ) -> CGFloat {
        // A swipe that would carry over half a screen goes by the major steps.
        let isLong = abs(offset - from) > length / 2
        let used = isLong ? major ?? step : step
        var result = offset
        if scale.kind == .categories {
            if scale.bandLength > 0 { result = (offset / scale.bandLength).rounded() * scale.bandLength }
        } else if let used, let value = scale.value(at: offset + edge)?.number {
            switch used {
            case .page:
                result = from + (offset > from ? length : -length)
            case .amount(let amount) where amount > 0:
                result = scale.place(number: (value / amount).rounded() * amount) - edge
            case .matching(let components):
                let date = Date(timeIntervalSinceReferenceDate: value)
                let near = [Calendar.SearchDirection.forward, .backward].compactMap {
                    scale.calendar.nextDate(
                        after: date, matching: components, matchingPolicy: .nextTime, direction: $0)
                }
                if let best = near.min(by: { abs($0.timeIntervalSince(date)) < abs($1.timeIntervalSince(date)) }) {
                    result = scale.place(number: best.timeIntervalSinceReferenceDate) - edge
                }
            default: break
            }
        }
        if limit.form == .always { result = min(max(result, from - length), from + length) }
        return result
    }
}

extension ChartScrollTargetBehavior {
    public static func valueAligned<P: Plottable & Numeric>(
        unit: P, majorAlignment: MajorValueAlignment<P>? = nil,
        limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) -> ValueAlignedChartScrollTargetBehavior
    where Self == ValueAlignedChartScrollTargetBehavior {
        .init(unit: unit, majorAlignment: majorAlignment, limitBehavior: limitBehavior)
    }

    public static func valueAligned(
        matching components: DateComponents, majorAlignment: MajorValueAlignment<Date>? = nil,
        limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) -> ValueAlignedChartScrollTargetBehavior
    where Self == ValueAlignedChartScrollTargetBehavior {
        .init(matching: components, majorAlignment: majorAlignment, limitBehavior: limitBehavior)
    }

    public static func valueAligned<X: Plottable & Numeric, Y: Plottable & Numeric>(
        xUnit: X, yUnit: Y, xMajorAlignment: MajorValueAlignment<X>? = nil,
        yMajorAlignment: MajorValueAlignment<Y>? = nil, limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) -> ValueAlignedChartScrollTargetBehavior
    where Self == ValueAlignedChartScrollTargetBehavior {
        .init(xUnit: xUnit, yUnit: yUnit, xMajorAlignment: xMajorAlignment, yMajorAlignment: yMajorAlignment,
              limitBehavior: limitBehavior)
    }

    public static func valueAligned(
        xMatching xComponents: DateComponents, yMatching yComponents: DateComponents,
        xMajorAlignment: MajorValueAlignment<Date>? = nil, yMajorAlignment: MajorValueAlignment<Date>? = nil,
        limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) -> ValueAlignedChartScrollTargetBehavior
    where Self == ValueAlignedChartScrollTargetBehavior {
        .init(xMatching: xComponents, yMatching: yComponents, xMajorAlignment: xMajorAlignment,
              yMajorAlignment: yMajorAlignment, limitBehavior: limitBehavior)
    }

    public static func valueAligned<Y: Plottable & Numeric>(
        xMatching xComponents: DateComponents, yUnit: Y, xMajorAlignment: MajorValueAlignment<Date>? = nil,
        yMajorAlignment: MajorValueAlignment<Y>? = nil, limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) -> ValueAlignedChartScrollTargetBehavior
    where Self == ValueAlignedChartScrollTargetBehavior {
        .init(xMatching: xComponents, yUnit: yUnit, xMajorAlignment: xMajorAlignment,
              yMajorAlignment: yMajorAlignment, limitBehavior: limitBehavior)
    }

    public static func valueAligned<X: Plottable & Numeric>(
        xUnit: X, yMatching yComponents: DateComponents, xMajorAlignment: MajorValueAlignment<X>? = nil,
        yMajorAlignment: MajorValueAlignment<Date>? = nil, limitBehavior: ValueAlignedLimitBehavior = .automatic
    ) -> ValueAlignedChartScrollTargetBehavior
    where Self == ValueAlignedChartScrollTargetBehavior {
        .init(xUnit: xUnit, yMatching: yComponents, xMajorAlignment: xMajorAlignment,
              yMajorAlignment: yMajorAlignment, limitBehavior: limitBehavior)
    }
}

extension View {
    nonisolated public func chartScrollableAxes(_ axes: Axis.Set) -> some View {
        changingChart { $0.scroll.axes = axes }
    }

    nonisolated public func chartXVisibleDomain<P: Plottable & Numeric>(length: P) -> some View {
        let number = plotValue(length).number
        return changingChart { $0.scroll.visibleX = number }
    }

    nonisolated public func chartYVisibleDomain<P: Plottable & Numeric>(length: P) -> some View {
        let number = plotValue(length).number
        return changingChart { $0.scroll.visibleY = number }
    }

    // The forms below are the ones programs built for earlier releases ask for.
    nonisolated public func chartXVisibleDomain<P: Plottable & Numeric>(length: P, start: P?) -> some View {
        let number = plotValue(length).number, first = start.map { plotValue($0) }
        return changingChart { ($0.scroll.visibleX, $0.scroll.x.initial) = (number, first) }
    }

    nonisolated public func chartYVisibleDomain<P: Plottable & Numeric>(length: P, start: P?) -> some View {
        let number = plotValue(length).number, first = start.map { plotValue($0) }
        return changingChart { ($0.scroll.visibleY, $0.scroll.y.initial) = (number, first) }
    }

    nonisolated public func chartXScrollPosition(initial: some Plottable) -> some View {
        chartScrollPosition(initialX: initial)
    }

    nonisolated public func chartYScrollPosition(initial: some Plottable) -> some View {
        chartScrollPosition(initialY: initial)
    }

    nonisolated public func chartXScrollPosition<P: Plottable>(_ position: Binding<P>) -> some View {
        chartScrollPosition(x: position)
    }

    nonisolated public func chartYScrollPosition<P: Plottable>(_ position: Binding<P>) -> some View {
        chartScrollPosition(y: position)
    }

    nonisolated public func chartScrollTargetBehavior(
        _ behavior: some ChartScrollTargetBehavior
    ) -> some View {
        changingChart { $0.scroll.behavior = behavior }
    }

    nonisolated public func chartScrollPosition(initialX: some Plottable) -> some View {
        let value = plotValue(initialX)
        return changingChart { $0.scroll.x.initial = value }
    }

    nonisolated public func chartScrollPosition(initialY: some Plottable) -> some View {
        let value = plotValue(initialY)
        return changingChart { $0.scroll.y.initial = value }
    }

    nonisolated public func chartScrollPosition<P: Plottable>(x: Binding<P>) -> some View {
        changingChart {
            $0.scroll.x.read = { plotValue(x.wrappedValue) }
            $0.scroll.x.write = { if let value = typedValue($0, as: P.self) { x.wrappedValue = value } }
        }
    }

    nonisolated public func chartScrollPosition<P: Plottable>(y: Binding<P>) -> some View {
        changingChart {
            $0.scroll.y.read = { plotValue(y.wrappedValue) }
            $0.scroll.y.write = { if let value = typedValue($0, as: P.self) { y.wrappedValue = value } }
        }
    }
}
