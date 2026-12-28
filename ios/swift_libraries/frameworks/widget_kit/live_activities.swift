// How a live activity looks: on the lock screen and in the Dynamic Island.
//
// Used by widget extensions with an `ActivityConfiguration`; `widget_host.swift` draws the lock screen view.
// Uses ActivityKit's attributes and `configurations.swift`'s record.
//
// Main parts, in order: the views' context, activity families, the island's parts, and the configuration.

import ActivityKit
import Foundation
import SwiftUI

public struct ActivityViewContext<Attributes> where Attributes: ActivityAttributes {
    public let activityID: String
    public let attributes: Attributes
    public let state: Attributes.ContentState
    public let isStale: Bool
}

public enum ActivityFamily: Equatable {
    case small
    case medium
}

extension ActivityFamily: Codable, CustomStringConvertible, RawRepresentable {
    public typealias RawValue = Int

    public init?(rawValue: Int) {
        switch rawValue {
        case 0: self = .small
        case 1: self = .medium
        default: return nil
        }
    }

    public var rawValue: Int {
        switch self {
        case .small: 0
        case .medium: 1
        }
    }

    public var description: String {
        switch self {
        case .small: "small"
        case .medium: "medium"
        }
    }
}

extension ActivityFamily: Hashable {}

public struct SupportedActivityFamiliesEnvironmentKey: EnvironmentKey {
    public static var defaultValue: Set<ActivityFamily> { [.medium] }
}

private struct ActivityFamilyKey: EnvironmentKey {
    static let defaultValue = ActivityFamily.medium
}

extension EnvironmentValues {
    public var activityFamily: ActivityFamily {
        get { self[ActivityFamilyKey.self] }
        set { self[ActivityFamilyKey.self] = newValue }
    }

    public var supportedActivityFamilies: Set<ActivityFamily> {
        get { self[SupportedActivityFamiliesEnvironmentKey.self] }
        set { self[SupportedActivityFamiliesEnvironmentKey.self] = newValue }
    }
}

public struct DynamicIslandMode: Equatable {
    let kind: Int

    public static let expanded = DynamicIslandMode(kind: 0)
    public static let compactLeading = DynamicIslandMode(kind: 1)
    public static let compactTrailing = DynamicIslandMode(kind: 2)
    public static let minimal = DynamicIslandMode(kind: 3)

    public static func == (a: DynamicIslandMode, b: DynamicIslandMode) -> Bool { a.kind == b.kind }
}

public struct DynamicIslandExpandedRegionVerticalPlacement: Equatable {
    let kind: Int

    public static let `default` = DynamicIslandExpandedRegionVerticalPlacement(kind: 0)
    public static let belowIfTooWide = DynamicIslandExpandedRegionVerticalPlacement(kind: 1)

    public static func == (
        a: DynamicIslandExpandedRegionVerticalPlacement, b: DynamicIslandExpandedRegionVerticalPlacement
    ) -> Bool {
        a.kind == b.kind
    }
}

public struct DynamicIslandExpandedRegionPosition {
    let kind: Int

    public static let leading = DynamicIslandExpandedRegionPosition(kind: 0)
    public static let trailing = DynamicIslandExpandedRegionPosition(kind: 1)
    public static let center = DynamicIslandExpandedRegionPosition(kind: 2)
    public static let bottom = DynamicIslandExpandedRegionPosition(kind: 3)
}

public struct DynamicIslandExpandedRegion<Content> where Content: View {
    let position: DynamicIslandExpandedRegionPosition
    let priority: Double
    let content: Content

    public init(
        _ position: DynamicIslandExpandedRegionPosition, priority: Double = 0, @ViewBuilder content: () -> Content
    ) {
        self.position = position
        self.priority = priority
        self.content = content()
    }

    public var _viewRepresentation: some View { content }

    public func contentMargins(_ edges: Edge.Set = .all, _ length: Double) -> DynamicIslandExpandedRegion<Content> {
        self
    }
}

public struct DynamicIslandExpandedContent<Content> where Content: View {
    @usableFromInline internal var content: Content

    @usableFromInline internal init(@ViewBuilder content: () -> Content) { self.content = content() }
}

@resultBuilder
public struct DynamicIslandExpandedContentBuilder {
    @_alwaysEmitIntoClient public static func buildPartialBlock<C: View>(
        first: DynamicIslandExpandedRegion<C>
    ) -> DynamicIslandExpandedContent<some View> {
        DynamicIslandExpandedContent {
            first._viewRepresentation
        }
    }

    @_alwaysEmitIntoClient public static func buildPartialBlock<C: View>(
        first: DynamicIslandExpandedContent<C>
    ) -> DynamicIslandExpandedContent<some View> {
        first
    }

    @_alwaysEmitIntoClient public static func buildPartialBlock<C0: View, C1: View>(
        accumulated: DynamicIslandExpandedContent<C0>, next: DynamicIslandExpandedRegion<C1>
    ) -> DynamicIslandExpandedContent<some View> {
        DynamicIslandExpandedContent {
            accumulated.content
            next._viewRepresentation
        }
    }

    @_alwaysEmitIntoClient public static func buildPartialBlock<C0: View, C1: View>(
        accumulated: DynamicIslandExpandedContent<C0>, next: DynamicIslandExpandedContent<C1>
    ) -> DynamicIslandExpandedContent<some View> {
        DynamicIslandExpandedContent {
            accumulated.content
            next.content
        }
    }
}

/// The island's views. This phone has no Dynamic Island, so only the lock screen view is ever drawn.
public struct DynamicIsland {
    let expanded: () -> Any
    let compact: [() -> Any]
    var link: URL?
    var tint: Color?

    public init<Expanded: View, CompactLeading: View, CompactTrailing: View, Minimal: View>(
        @DynamicIslandExpandedContentBuilder expanded: @escaping () -> DynamicIslandExpandedContent<Expanded>,
        @ViewBuilder compactLeading: @escaping () -> CompactLeading,
        @ViewBuilder compactTrailing: @escaping () -> CompactTrailing,
        @ViewBuilder minimal: @escaping () -> Minimal
    ) {
        self.expanded = { expanded() }
        compact = [{ compactLeading() }, { compactTrailing() }, { minimal() }]
    }

    public func widgetURL(_ url: URL?) -> DynamicIsland {
        var changed = self
        changed.link = url
        return changed
    }

    public func keylineTint(_ color: Color?) -> DynamicIsland {
        var changed = self
        changed.tint = color
        return changed
    }

    public func contentMargins(
        _ edges: Edge.Set = .all, _ length: Double, for mode: DynamicIslandMode
    ) -> DynamicIsland {
        self
    }
}

public struct ActivityConfiguration<Attributes>: WidgetConfiguration where Attributes: ActivityAttributes {
    let draw: @MainActor (String, Data, Data, Bool) -> AnyView?

    public init<Content: View>(
        for attributesType: Attributes.Type,
        @ViewBuilder content: @escaping (ActivityViewContext<Attributes>) -> Content,
        dynamicIsland: @escaping (ActivityViewContext<Attributes>) -> DynamicIsland
    ) {
        draw = { id, attributes, state, isStale in
            let decoder = JSONDecoder()
            guard let attributes = try? decoder.decode(Attributes.self, from: attributes),
                let state = try? decoder.decode(Attributes.ContentState.self, from: state)
            else { return nil }
            let context = ActivityViewContext<Attributes>(
                activityID: id, attributes: attributes, state: state, isStale: isStale)
            return AnyView(content(context))
        }
    }

    public var body: some WidgetConfiguration {
        let draw = self.draw
        return RecordedConfiguration {
            let record = WidgetRecord(role: .activity, kind: String(describing: Attributes.self))
            record.activityName = String(describing: Attributes.self)
            record.activity = draw
            return record
        }
    }
}

extension ActivityConfiguration: Sendable {}
