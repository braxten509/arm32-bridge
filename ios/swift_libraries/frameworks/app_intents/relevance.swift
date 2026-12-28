// What an app tells the system is worth showing now: intents for widgets, entities, and what is on screen.
//
// Used by apps and widgets that hint at good moments, and by WidgetKit's relevance entries.
// Uses the intents and entities. This phone makes no suggestions, so the hints are taken and nothing happens.
//
// Main parts, in order: relevant intents, relevant entities, and the things visible on screen.

import CoreGraphics
import Foundation
import ObjectiveC

/// A moment at which something is worth showing; RelevanceKit says which, AppIntents only passes it on.
public struct RelevantContext: Sendable {}

public struct RelevantIntent {
    let intent: any AppIntent
    let widgetKind: String?

    public init<IntentType: WidgetConfigurationIntent>(
        _ intent: IntentType, widgetKind: String, relevance: RelevantContext
    ) {
        self.intent = intent
        self.widgetKind = widgetKind
    }

    public init<IntentType: AppIntent>(_ intent: IntentType, relevance: RelevantContext) {
        self.intent = intent
        widgetKind = nil
    }
}

extension RelevantIntent: CustomDebugStringConvertible {
    public var debugDescription: String { "RelevantIntent(\(type(of: intent)), \(widgetKind ?? ""))" }
}

final public class RelevantIntentManager: Sendable {
    public static let shared = RelevantIntentManager()

    private init() {}

    final public func updateRelevantIntents(_ relevantIntents: [RelevantIntent]) async throws {}

    final public func updateRelevantIntents(_ relevantIntents: [RelevantIntent], for widgetKind: String) async throws {}
}

public struct AudioContext: Hashable, Sendable {
    private let name: String

    public static var nowPlaying: AudioContext { AudioContext(name: "nowPlaying") }
}

public struct AppEntityContext: Hashable, Sendable {
    private let audio: AudioContext

    public static func audio(_ audioContext: AudioContext) -> AppEntityContext {
        AppEntityContext(audio: audioContext)
    }
}

public struct RelevantEntities: Sendable {
    public static let shared = RelevantEntities()

    public func updateEntities(_ entities: [any AppEntity], for context: AppEntityContext) async throws {}
    public func removeEntities(_ entities: [any AppEntity]) async throws {}
    public func removeAllEntities() async throws {}
    public func removeEntities(_ entities: [any AppEntity], from context: AppEntityContext) async throws {}
    public func removeAllEntities(for context: AppEntityContext) async throws {}
}

/// An object that says which entity it shows.
public protocol AppEntityAnnotatable {
    var appEntityIdentifier: EntityIdentifier? { get set }
}

private var shownEntityKey: UInt8 = 0

extension NSUserActivity: AppEntityAnnotatable {
    public var appEntityIdentifier: EntityIdentifier? {
        get { objc_getAssociatedObject(self, &shownEntityKey) as? EntityIdentifier }
        set { objc_setAssociatedObject(self, &shownEntityKey, newValue, .OBJC_ASSOCIATION_RETAIN) }
    }
}

extension NSUserActivity {
    /// The settings of the widget a tap came from. No activity here carries them: widgets are drawn inside the app.
    public func widgetConfigurationIntent<Intent: WidgetConfigurationIntent>(
        of intentType: Intent.Type = Intent.self
    ) -> Intent? {
        nil
    }
}

public struct AppEntityUIElement: Sendable {
    public struct State: Sendable {
        public var isSelected: Bool

        public init(isSelected: Bool = false) { self.isSelected = isSelected }
    }

    public var identifier: EntityIdentifier
    public var bounds: CGRect
    public var state: AppEntityUIElement.State
    public var subelements: [AppEntityUIElement]

    public init(
        identifier: EntityIdentifier, bounds: CGRect, state: AppEntityUIElement.State = .init(),
        subelements: [AppEntityUIElement] = []
    ) {
        self.identifier = identifier
        self.bounds = bounds
        self.state = state
        self.subelements = subelements
    }

    public init<Entity: AppEntity>(
        _ entity: Entity, bounds: CGRect, state: AppEntityUIElement.State = .init(),
        subelements: [AppEntityUIElement] = []
    ) {
        self.init(identifier: EntityIdentifier(for: entity), bounds: bounds, state: state, subelements: subelements)
    }
}

public struct AppEntityUIElementsContext: Sendable {
    public enum ElementsRequest: Hashable, Sendable {
        case visible(rect: CGRect)
        case selected
    }

    public let bounds: CGRect
    public let requests: Set<AppEntityUIElementsContext.ElementsRequest>
    public let _includeAllSelectedUIElements: Bool
}
