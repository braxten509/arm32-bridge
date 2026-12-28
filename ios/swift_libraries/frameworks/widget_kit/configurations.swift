// The descriptions of widgets: which provider fills them, how their views look, their names and sizes.
//
// Used by widget extensions; `widget_host.swift` reads the records made here to list and draw widgets.
// Uses SwiftUI's widget configurations and the providers beside this file.
//
// Main parts, in order: the record of a widget, the three timeline configurations, and the modifiers.

import AppIntents
import Foundation
import Intents
import SwiftUI

/// Runs `work` as the main thread's own; widgets are only described and drawn there.
func onMain<Answer>(_ work: @MainActor () -> Answer) -> Answer {
    return withoutActuallyEscaping(work) { work in unsafeBitCast(work, to: (() -> Answer).self)() }
}

/// One moment of a widget: when it is shown and what it shows.
struct WidgetMoment {
    let date: Date
    let relevance: TimelineEntryRelevance?
    let view: @MainActor () -> AnyView
}

/// A provider's answer.
struct WidgetAnswer {
    let moments: [WidgetMoment]
    let policy: TimelineReloadPolicy
}

/// Everything a configuration says about one widget.
final class WidgetRecord: @unchecked Sendable {
    enum Role {
        case timeline
        case activity
        case control
    }

    let role: Role
    var kind: String
    var name: Text?
    var about: Text?
    var families: [WidgetFamily] = [.systemSmall, .systemMedium, .systemLarge]
    var marginsDisabled = false
    var backgroundRemovable = true
    /// Asks the provider for its timeline; the answer may come later and on any thread.
    var ask: (@MainActor (TimelineProviderContext, @escaping @Sendable (WidgetAnswer) -> Void) -> Void)?
    /// For live activities: the views for the attributes and content given as JSON.
    var activity: (@MainActor (String, Data, Data, Bool) -> AnyView?)?
    var activityName = ""

    init(role: Role, kind: String) {
        self.role = role
        self.kind = kind
    }
}

/// A configuration that is only its record.
struct RecordedConfiguration: WidgetConfiguration {
    typealias Body = Never

    let record: @MainActor () -> WidgetRecord

    nonisolated static func _makeWidgetConfiguration(
        widget: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return onMain { _WidgetOutputs(_gamebridgeConfigurations: [widget._gamebridgeValue.record()]) }
    }
}

/// A configuration with one thing about it changed.
struct ChangedConfiguration<Content: WidgetConfiguration>: WidgetConfiguration {
    typealias Body = Never

    let content: Content
    let change: @MainActor (WidgetRecord) -> Void

    nonisolated static func _makeWidgetConfiguration(
        widget: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return onMain {
            let value = widget._gamebridgeValue
            let made = _gamebridgeMakeWidget(value.content)
            for case let record as WidgetRecord in made._gamebridgeConfigurations { value.change(record) }
            return made
        }
    }
}

public struct StaticConfiguration<Content>: WidgetConfiguration where Content: View {
    let kind: String
    let ask: @MainActor (TimelineProviderContext, @escaping @Sendable (WidgetAnswer) -> Void) -> Void

    public init<Provider: TimelineProvider>(
        kind: String, provider: Provider, @ViewBuilder content: @escaping (Provider.Entry) -> Content
    ) {
        self.kind = kind
        ask = { context, done in
            let maker = Unchecked(content)
            provider.getTimeline(in: context) { timeline in
                done(answer(timeline, maker.value))
            }
        }
    }

    public var body: some WidgetConfiguration {
        let kind = self.kind
        let ask = self.ask
        return RecordedConfiguration {
            let record = WidgetRecord(role: .timeline, kind: kind)
            record.ask = ask
            return record
        }
    }
}

public struct AppIntentConfiguration<Intent, Content>: WidgetConfiguration
where Intent: WidgetConfigurationIntent, Content: View {
    let kind: String
    let ask: @MainActor (TimelineProviderContext, @escaping @Sendable (WidgetAnswer) -> Void) -> Void

    public init<Provider: AppIntentTimelineProvider>(
        kind: String, intent: Intent.Type = Intent.self, provider: Provider,
        @ViewBuilder content: @escaping (Provider.Entry) -> Content
    ) where Intent == Provider.Intent {
        self.kind = kind
        ask = { context, done in
            let maker = Unchecked(content)
            let source = Unchecked(provider)
            Task {
                // Nobody has edited the widget, so the intent holds the defaults it was declared with.
                let timeline = await source.value.timeline(for: Intent(), in: context)
                done(answer(timeline, maker.value))
            }
        }
    }

    public var body: some WidgetConfiguration {
        let kind = self.kind
        let ask = self.ask
        return RecordedConfiguration {
            let record = WidgetRecord(role: .timeline, kind: kind)
            record.ask = ask
            return record
        }
    }
}

public struct IntentConfiguration<Intent, Content>: WidgetConfiguration where Intent: INIntent, Content: View {
    let kind: String
    let ask: @MainActor (TimelineProviderContext, @escaping @Sendable (WidgetAnswer) -> Void) -> Void

    public init<Provider: IntentTimelineProvider>(
        kind: String, intent: Intent.Type, provider: Provider,
        @ViewBuilder content: @escaping (Provider.Entry) -> Content
    ) where Intent == Provider.Intent {
        self.kind = kind
        ask = { context, done in
            let maker = Unchecked(content)
            provider.getTimeline(for: Intent(), in: context) { timeline in
                done(answer(timeline, maker.value))
            }
        }
    }

    public var body: some WidgetConfiguration {
        let kind = self.kind
        let ask = self.ask
        return RecordedConfiguration {
            let record = WidgetRecord(role: .timeline, kind: kind)
            record.ask = ask
            return record
        }
    }
}

/// Carries a program's closure or provider to the thread its answer comes on.
struct Unchecked<Value>: @unchecked Sendable {
    let value: Value

    init(_ value: Value) { self.value = value }
}

private func answer<Entry: TimelineEntry, Content: View>(
    _ timeline: Timeline<Entry>, _ content: @escaping (Entry) -> Content
) -> WidgetAnswer {
    WidgetAnswer(
        moments: timeline.entries.map { entry in
            WidgetMoment(date: entry.date, relevance: entry.relevance) { AnyView(content(entry)) }
        }, policy: timeline.policy)
}

extension WidgetConfiguration {
    @MainActor private func changed(_ change: @escaping @MainActor (WidgetRecord) -> Void) -> some WidgetConfiguration {
        ChangedConfiguration(content: self, change: change)
    }

    @MainActor public func configurationDisplayName(_ displayName: Text) -> some WidgetConfiguration {
        changed { $0.name = displayName }
    }

    @MainActor public func configurationDisplayName(
        _ displayNameKey: LocalizedStringKey
    ) -> some WidgetConfiguration {
        changed { $0.name = Text(displayNameKey) }
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor
    public func configurationDisplayName(_ displayName: LocalizedStringResource) -> some WidgetConfiguration {
        return configurationDisplayName(Text(displayName))
    }

    @_disfavoredOverload @MainActor
    public func configurationDisplayName<S: StringProtocol>(_ displayName: S) -> some WidgetConfiguration {
        let text = Text(displayName)
        return changed { $0.name = text }
    }

    @MainActor public func description(_ description: Text) -> some WidgetConfiguration {
        changed { $0.about = description }
    }

    @MainActor public func description(_ descriptionKey: LocalizedStringKey) -> some WidgetConfiguration {
        changed { $0.about = Text(descriptionKey) }
    }

    @_disfavoredOverload @_alwaysEmitIntoClient @MainActor
    public func description(_ descriptionResource: LocalizedStringResource) -> some WidgetConfiguration {
        return description(Text(descriptionResource))
    }

    @_disfavoredOverload @MainActor
    public func description<S: StringProtocol>(_ description: S) -> some WidgetConfiguration {
        let text = Text(description)
        return changed { $0.about = text }
    }

    @MainActor public func supportedFamilies(_ families: [WidgetFamily]) -> some WidgetConfiguration {
        changed { $0.families = families }
    }

    @MainActor public func _contentMarginsDisabled() -> some WidgetConfiguration {
        changed { $0.marginsDisabled = true }
    }

    @_alwaysEmitIntoClient @MainActor
    public func contentMarginsDisabled() -> some WidgetConfiguration {
        return _contentMarginsDisabled()
    }

    @MainActor public func _containerBackgroundRemovable(_ isRemovable: Bool) -> some WidgetConfiguration {
        changed { $0.backgroundRemovable = isRemovable }
    }

    @_alwaysEmitIntoClient @MainActor
    public func containerBackgroundRemovable(_ isRemovable: Bool = true) -> some WidgetConfiguration {
        return _containerBackgroundRemovable(isRemovable)
    }

    // Background downloads of a widget are finished by the app's own session on this phone.
    @MainActor public func onBackgroundURLSessionEvents(
        matching matchingString: String,
        _ urlSessionEvent: @escaping (_ identifier: String, _ completion: @escaping () -> Void) -> Void
    ) -> some WidgetConfiguration {
        changed { _ in }
    }

    @MainActor public func onBackgroundURLSessionEvents(
        matching matchingBlock: ((_ identifier: String) -> Bool)? = nil,
        _ urlSessionEvent: @escaping (_ identifier: String, _ completion: @escaping () -> Void) -> Void
    ) -> some WidgetConfiguration {
        changed { _ in }
    }

    @MainActor public func promptsForUserConfiguration() -> some WidgetConfiguration {
        changed { _ in }
    }

    @MainActor public func disfavoredLocations(
        _ locations: [WidgetLocation], for families: [WidgetFamily]
    ) -> some WidgetConfiguration {
        changed { _ in }
    }

    @MainActor public func pushHandler(_ pushHandlerType: any WidgetPushHandler.Type) -> some WidgetConfiguration {
        changed { _ in }
    }

    @MainActor public func supportedMountingStyles(_ styles: [WidgetMountingStyle]) -> some WidgetConfiguration {
        changed { _ in }
    }

    @MainActor public func supplementalActivityFamilies(_ families: [ActivityFamily]) -> some WidgetConfiguration {
        changed { _ in }
    }
}

public struct WidgetLocation: Sendable, Hashable {
    let name: String

    public static let homeScreen = WidgetLocation(name: "homeScreen")
    public static let lockScreen = WidgetLocation(name: "lockScreen")
    public static let standBy = WidgetLocation(name: "standBy")
    public static let iPhoneWidgetsOnMac = WidgetLocation(name: "iPhoneWidgetsOnMac")
    public static let carPlay = WidgetLocation(name: "carPlay")
    public static let smartStack = WidgetLocation(name: "smartStack")
    public static let watchFace = WidgetLocation(name: "watchFace")
}

/// The material a widget is drawn as in a room; a phone has none to choose.
public struct WidgetTexture: Sendable, Hashable {
    let name: String

    public static let glass = WidgetTexture(name: "glass")
    public static let paper = WidgetTexture(name: "paper")

    public static func == (a: WidgetTexture, b: WidgetTexture) -> Bool { a.name == b.name }

    public func hash(into hasher: inout Hasher) { hasher.combine(name) }
}

extension WidgetConfiguration {
    @MainActor public func widgetTexture(_ material: WidgetTexture) -> some WidgetConfiguration {
        ChangedConfiguration(content: self) { _ in }
    }

    // Another kind of widget that stands for this one on a watch.
    @MainActor public func associatedKind(_ associatedKind: String?) -> some WidgetConfiguration {
        ChangedConfiguration(content: self) { _ in }
    }
}

extension StaticConfiguration: Sendable {}
extension AppIntentConfiguration: Sendable {}
extension IntentConfiguration: Sendable {}
