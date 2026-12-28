// Previews of widgets and live activities that a program declares; Xcode's canvas would show them.
//
// Used by widget extensions' `#Preview` declarations, whose records are compiled into the program.
// Uses DeveloperToolsSupport's preview record.
//
// Main parts, in order: the preview context, the builders, and the preview initialisers.

import ActivityKit
import AppIntents
import Foundation
import SwiftUI

public struct WidgetPreviewContext: PreviewContext {
    let family: WidgetFamily

    public init(family: WidgetFamily) { self.family = family }

    public subscript<Key: PreviewContextKey>(key: Key.Type) -> Key.Value { Key.defaultValue }
}

@resultBuilder
public struct PreviewTimelineBuilder {
    public static func buildExpression(_ entry: some TimelineEntry) -> [any TimelineEntry] { [entry] }

    public static func buildPartialBlock(first: [any TimelineEntry]) -> [any TimelineEntry] { first }

    public static func buildPartialBlock(
        accumulated: [any TimelineEntry], next: [any TimelineEntry]
    ) -> [any TimelineEntry] {
        accumulated + next
    }

    public static func buildArray(_ components: [[any TimelineEntry]]) -> [any TimelineEntry] {
        components.flatMap { $0 }
    }
}

public enum ActivityPreviewViewKind: Sendable {
    case content
    case dynamicIsland(ActivityPreviewViewKind.DynamicIslandPreviewViewState)

    public enum DynamicIslandPreviewViewState: Sendable {
        case compact
        case minimal
        case expanded
    }
}

extension ActivityPreviewViewKind.DynamicIslandPreviewViewState: Equatable, Hashable {}

@resultBuilder
public struct PreviewActivityBuilder<A> where A: ActivityAttributes {
    public static func buildExpression(_ contentState: A.ContentState) -> [A.ContentState] { [contentState] }

    public static func buildPartialBlock(first: [A.ContentState]) -> [A.ContentState] { first }

    public static func buildPartialBlock(
        accumulated: [A.ContentState], next: [A.ContentState]
    ) -> [A.ContentState] {
        accumulated + next
    }

    public static func buildArray(_ components: [[A.ContentState]]) -> [A.ContentState] { components.flatMap { $0 } }
}

extension ActivityAttributes {
    public func previewContext(
        _ contentState: Self.ContentState, isStale: Bool = false, viewKind: ActivityPreviewViewKind
    ) -> some View {
        EmptyView()
    }
}

extension Preview {
    @MainActor public init(
        _ name: String? = nil, as family: WidgetFamily, widget: @escaping () -> some Widget,
        @PreviewTimelineBuilder timeline: @escaping @MainActor () async -> [any TimelineEntry]
    ) {
        self.init(name: name, traits: [], pages: [{ widget() }])
    }

    @MainActor public init(
        _ name: String? = nil, as family: WidgetFamily, widget: @escaping () -> some Widget,
        timelineProvider: @escaping () -> some TimelineProvider
    ) {
        self.init(name: name, traits: [], pages: [{ widget() }])
    }

    @MainActor public init<Provider: IntentTimelineProvider>(
        _ name: String? = nil, as family: WidgetFamily, using intent: Provider.Intent,
        widget: @escaping () -> some Widget, timelineProvider: @escaping () -> Provider
    ) {
        self.init(name: name, traits: [], pages: [{ widget() }])
    }

    @MainActor public init<Provider: AppIntentTimelineProvider>(
        _ name: String? = nil, as family: WidgetFamily, using intent: Provider.Intent,
        widget: @escaping () -> some Widget, timelineProvider: @escaping () -> Provider
    ) {
        self.init(name: name, traits: [], pages: [{ widget() }])
    }

    @MainActor public init<Attributes: ActivityAttributes>(
        _ name: String? = nil, as viewKind: ActivityPreviewViewKind, using attributes: Attributes,
        widget: @escaping () -> some Widget,
        @PreviewActivityBuilder<Attributes> contentStates: @escaping @MainActor () async -> [Attributes.ContentState]
    ) {
        self.init(name: name, traits: [], pages: [{ widget() }])
    }
}
