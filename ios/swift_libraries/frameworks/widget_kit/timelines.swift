// What a widget shows over time: its sizes, entries, reload policies and the providers that make them.
//
// Used by widget extensions, and by `widget_host.swift` when a picture of a widget is asked for.
// Uses AppIntents' and Intents' configurations.
//
// Main parts, in order: families, entries and timelines, the provider's context, the three kinds of providers, and
// recommendations and relevance.

@_exported import WidgetKit
@_exported import DeveloperToolsSupport
import AppIntents
import Foundation
import Intents
import SwiftUI

public enum WidgetFamily: Int, RawRepresentable, CustomDebugStringConvertible, CustomStringConvertible, Sendable {
    // Apple's numbers; 4 is the watch's corner, which an iPhone refuses.
    case systemSmall = 0
    case systemMedium = 1
    case systemLarge = 2
    case systemExtraLarge = 3
    case systemExtraLargePortrait = 8
    case accessoryCorner = 4
    case accessoryCircular = 5
    case accessoryRectangular = 6
    case accessoryInline = 7

    public init?(rawValue: Int) {
        switch rawValue {
        case 0: self = .systemSmall
        case 1: self = .systemMedium
        case 2: self = .systemLarge
        case 3: self = .systemExtraLarge
        case 5: self = .accessoryCircular
        case 6: self = .accessoryRectangular
        case 7: self = .accessoryInline
        case 8: self = .systemExtraLargePortrait
        default: return nil
        }
    }

    public var debugDescription: String { description }

    public var description: String {
        switch self {
        case .systemSmall: "systemSmall"
        case .systemMedium: "systemMedium"
        case .systemLarge: "systemLarge"
        case .systemExtraLarge: "systemExtraLarge"
        case .systemExtraLargePortrait: "systemExtraLargePortrait"
        case .accessoryCorner: "accessoryCorner"
        case .accessoryCircular: "accessoryCircular"
        case .accessoryRectangular: "accessoryRectangular"
        case .accessoryInline: "accessoryInline"
        }
    }
}

extension WidgetFamily: Hashable {}

public struct TimelineEntryRelevance: Codable, Hashable {
    public var score: Float
    public var duration: TimeInterval

    public init(score: Float, duration: TimeInterval = 0.0) {
        self.score = score
        self.duration = duration
    }
}

public protocol TimelineEntry {
    var date: Date { get }
    var relevance: TimelineEntryRelevance? { get }
}

extension TimelineEntry {
    public var relevance: TimelineEntryRelevance? { nil }
}

// Only a date, as Apple's: none means "at the end", the far future "never".
public struct TimelineReloadPolicy: Equatable {
    let date: Date?

    public static let atEnd = TimelineReloadPolicy(date: nil)
    public static let never = TimelineReloadPolicy(date: .distantFuture)

    public static func after(_ date: Date) -> TimelineReloadPolicy { TimelineReloadPolicy(date: date) }

    public static func == (a: TimelineReloadPolicy, b: TimelineReloadPolicy) -> Bool { a.date == b.date }
}

public struct Timeline<EntryType> where EntryType: TimelineEntry {
    public let entries: [EntryType]
    public let policy: TimelineReloadPolicy

    public init(entries: [EntryType], policy: TimelineReloadPolicy) {
        self.entries = entries
        self.policy = policy
    }
}

public struct TimelineProviderContext {
    @dynamicMemberLookup
    public struct EnvironmentVariants {
        public subscript<T>(dynamicMember keyPath: WritableKeyPath<EnvironmentValues, T>) -> [T]? {
            self[keyPath]
        }

        public subscript<T>(keyPath: WritableKeyPath<EnvironmentValues, T>) -> [T]? {
            [EnvironmentValues()[keyPath: keyPath]]
        }
    }

    public let environmentVariants: TimelineProviderContext.EnvironmentVariants
    public let family: WidgetFamily
    public let isPreview: Bool
    public let displaySize: CGSize

    init(family: WidgetFamily, isPreview: Bool, displaySize: CGSize) {
        environmentVariants = EnvironmentVariants()
        self.family = family
        self.isPreview = isPreview
        self.displaySize = displaySize
    }
}

public protocol TimelineProvider {
    associatedtype Entry: TimelineEntry
    typealias Context = TimelineProviderContext

    func placeholder(in context: Context) -> Entry
    @preconcurrency func getSnapshot(in context: Context, completion: @escaping @Sendable (Entry) -> Void)
    @preconcurrency func getTimeline(in context: Context, completion: @escaping @Sendable (Timeline<Entry>) -> Void)
    func relevance() async -> WidgetRelevance<Void>
}

extension TimelineProvider {
    public func relevance() async -> WidgetRelevance<Void> { WidgetRelevance([]) }
}

public protocol AppIntentTimelineProvider {
    associatedtype Entry: TimelineEntry
    associatedtype Intent: WidgetConfigurationIntent
    typealias Context = TimelineProviderContext

    func recommendations() -> [AppIntentRecommendation<Intent>]
    func placeholder(in context: Context) -> Entry
    func snapshot(for configuration: Intent, in context: Context) async -> Entry
    func timeline(for configuration: Intent, in context: Context) async -> Timeline<Entry>
    func relevance() async -> WidgetRelevance<Intent>
    // The forms that answer through a closure; each of the two kinds is made from the other.
    func getSnapshot(for configuration: Intent, in context: Context, completion: @escaping (Entry) -> Void)
    func getTimeline(for configuration: Intent, in context: Context, completion: @escaping (Timeline<Entry>) -> Void)
}

extension AppIntentTimelineProvider {
    public func getSnapshot(for configuration: Intent, in context: Context, completion: @escaping (Entry) -> Void) {
        let carried = Unchecked((provider: self, intent: configuration, context: context, done: completion))
        Task {
            let asked = carried.value
            asked.done(await asked.provider.snapshot(for: asked.intent, in: asked.context))
        }
    }

    public func getTimeline(
        for configuration: Intent, in context: Context, completion: @escaping (Timeline<Entry>) -> Void
    ) {
        let carried = Unchecked((provider: self, intent: configuration, context: context, done: completion))
        Task {
            let asked = carried.value
            asked.done(await asked.provider.timeline(for: asked.intent, in: asked.context))
        }
    }

    public func snapshot(for configuration: Intent, in context: Context) async -> Entry {
        await withCheckedContinuation { continuation in
            getSnapshot(for: configuration, in: context) { entry in
                continuation.resume(returning: Unchecked(entry).value)
            }
        }
    }

    public func timeline(for configuration: Intent, in context: Context) async -> Timeline<Entry> {
        await withCheckedContinuation { continuation in
            getTimeline(for: configuration, in: context) { timeline in
                continuation.resume(returning: Unchecked(timeline).value)
            }
        }
    }
}

extension AppIntentTimelineProvider {
    public func relevance() async -> WidgetRelevance<Intent> { WidgetRelevance([]) }

    public func recommendations() -> [AppIntentRecommendation<Intent>] { [] }
}

public protocol IntentTimelineProvider {
    associatedtype Entry: TimelineEntry
    associatedtype Intent: INIntent
    typealias Context = TimelineProviderContext

    func recommendations() -> [IntentRecommendation<Intent>]
    func placeholder(in context: Context) -> Entry
    @preconcurrency func getSnapshot(
        for configuration: Intent, in context: Context, completion: @escaping @Sendable (Entry) -> Void)
    @preconcurrency func getTimeline(
        for configuration: Intent, in context: Context, completion: @escaping @Sendable (Timeline<Entry>) -> Void)
    func relevance() async -> WidgetRelevance<Intent>
}

extension IntentTimelineProvider {
    public func recommendations() -> [IntentRecommendation<Intent>] { [] }

    public func relevance() async -> WidgetRelevance<Intent> { WidgetRelevance([]) }
}

public struct AppIntentRecommendation<Intent> where Intent: WidgetConfigurationIntent {
    let intent: Intent
    let text: Text

    public init(intent: Intent, description: Text) {
        self.intent = intent
        text = description
    }

    public init(intent: Intent, description: LocalizedStringKey) {
        self.init(intent: intent, description: Text(description))
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public init(intent: Intent, description: LocalizedStringResource) {
        self.init(intent: intent, description: Text(description))
    }

    @_disfavoredOverload
    public init(intent: Intent, description: some StringProtocol) {
        self.init(intent: intent, description: Text(description))
    }
}

public struct IntentRecommendation<T> where T: INIntent {
    let intent: T
    let text: Text

    public init(intent: T, description: Text) {
        self.intent = intent
        text = description
    }

    public init(intent: T, description: LocalizedStringKey) {
        self.init(intent: intent, description: Text(description))
    }

    @_disfavoredOverload @_alwaysEmitIntoClient
    public init(intent: T, description: LocalizedStringResource) {
        self.init(intent: intent, description: Text(description))
    }

    @_disfavoredOverload
    public init<S: StringProtocol>(intent: T, description: S) {
        self.init(intent: intent, description: Text(description))
    }
}

/// When a widget is worth showing in a smart stack, which this phone doesn't have.
public struct WidgetRelevance<Configuration> {
    let attributes: [WidgetRelevanceAttribute<Configuration>]

    public init(_ attributes: [WidgetRelevanceAttribute<Configuration>]) { self.attributes = attributes }
}

public struct WidgetRelevanceAttribute<Configuration> {
    let group: WidgetRelevanceGroup?
}

public struct WidgetRelevanceGroup {
    let name: String

    public static func named(_ name: String) -> WidgetRelevanceGroup { WidgetRelevanceGroup(name: name) }

    public static let ungrouped = WidgetRelevanceGroup(name: "ungrouped")
    public static let automatic = WidgetRelevanceGroup(name: "automatic")
}

extension WidgetRelevanceAttribute where Configuration == () {
    public init(group: WidgetRelevanceGroup) { self.group = group }

    public init(context: RelevantContext) { group = nil }
}

extension WidgetRelevanceAttribute where Configuration: WidgetConfigurationIntent {
    public init(configuration: Configuration, group: WidgetRelevanceGroup) { self.group = group }

    public init(configuration: Configuration, context: RelevantContext) { group = nil }
}

extension WidgetRelevanceAttribute where Configuration: INIntent {
    public init(configuration: Configuration, group: WidgetRelevanceGroup) { self.group = group }

    public init(configuration: Configuration, context: RelevantContext) { group = nil }
}
