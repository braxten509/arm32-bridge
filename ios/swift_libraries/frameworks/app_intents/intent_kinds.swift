// The kinds of intent the system treats in a special way: deleting, undoing, long work, searching and workouts.
//
// Used by apps' intents.
// Uses `app_intent.swift` and the entities. Nothing on this phone starts these by itself; the app's buttons can.
//
// Main parts, in order: deleting and undoing, long and cancelled work, searching and playing, and workouts.

import Foundation

public protocol DeleteIntent: SystemIntent {
    associatedtype Entity: AppEntity
    associatedtype Target: AppEntityCollectionValue = [Entity]

    var entities: [Entity] { get }
    var target: Target { get }
}

extension DeleteIntent {
    public var target: Target {
        // An intent says either what its entities are or what its target is.
        guard let all = entities as? Target else { fatalError("A delete intent has to say what it deletes") }
        return all
    }
}

extension DeleteIntent where Entity == Target.ValueType {
    public var entities: [Entity] { target as? [Entity] ?? [] }
}

extension DeleteIntent where Entity == Target.Element, Target: Sequence, Target.Element == Target.ValueType {
    public var entities: [Entity] { Array(target) }
}

public protocol UndoableIntent: SystemIntent {}

extension UndoableIntent {
    /// The system offers no undo for intents on this phone.
    @MainActor public var undoManager: UndoManager? { nil }
}

public struct IntentCancellationReason: Sendable, Equatable, CustomDebugStringConvertible {
    private let name: String

    public static var timeout: IntentCancellationReason { IntentCancellationReason(name: "timeout") }
    public static var userCancelled: IntentCancellationReason { IntentCancellationReason(name: "userCancelled") }

    public var debugDescription: String { name }
}

public protocol CancellableIntent: AppIntent {}

extension CancellableIntent {
    public func withIntentCancellationHandler<T>(
        operation: () async throws -> T, onCancel handler: @Sendable (IntentCancellationReason) -> Void,
        isolation: isolated (any Actor)? = #isolation
    ) async rethrows -> T {
        try await withTaskCancellationHandler(
            operation: operation, onCancel: { handler(.userCancelled) }, isolation: isolation)
    }
}

public struct LongRunningTaskOptions: OptionSet, Sendable {
    public let rawValue: Int

    public init(rawValue: Int) { self.rawValue = rawValue }

    public static let requiresGPU = LongRunningTaskOptions(rawValue: 1)
}

public protocol LongRunningIntent: ProgressReportingIntent {}

extension LongRunningIntent {
    @discardableResult
    public func performBackgroundTask<T>(
        options: LongRunningTaskOptions = [], operation: @escaping () async throws -> T
    ) async throws -> T {
        try await operation()
    }

    @discardableResult
    public func performBackgroundTask<T>(
        options: LongRunningTaskOptions = [], operation: @escaping () async throws -> T,
        onCancel: @escaping @Sendable (IntentCancellationReason) -> Void
    ) async throws -> T where Self: CancellableIntent {
        try await withTaskCancellationHandler {
            try await operation()
        } onCancel: {
            onCancel(.userCancelled)
        }
    }
}

public struct RunSystemShortcutIntent: SystemIntent {
    public static let title: LocalizedStringResource = "Run Shortcut"
    public static let persistentIdentifier: String = "RunSystemShortcutIntent"

    public init() {}

    public init(shortcut: SystemShortcut) {}

    public func perform() async throws -> IntentResultContainer<Never, Never, Never, Never> {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }
}

public protocol ShowInAppSearchResultsIntent: SystemIntent {
    associatedtype Criteria: SearchCriteria

    static var searchScopes: Criteria.SearchScopes { get }
    var criteria: Criteria { get set }
}

extension ShowInAppSearchResultsIntent {
    public static var openAppWhenRun: Bool { true }
}

extension ShowInAppSearchResultsIntent where Criteria == StringSearchCriteria {
    public static var searchScopes: [StringSearchScope] { [.general] }
}

extension ShowInAppSearchResultsIntent where Criteria.SearchScopes == Void {
    public static var searchScopes: Void { () }
}

public protocol PlayVideoIntent: SystemIntent {
    static var supportedCategories: [VideoCategory] { get }
    var term: String { get set }
}

extension PlayVideoIntent {
    public static var openAppWhenRun: Bool { true }
}

/// An intent that a language model on the phone may call as a tool. This phone has no such model.
public protocol ToolIntent: AppIntent {}

public protocol PauseWorkoutIntent: SystemIntent {}
public protocol ResumeWorkoutIntent: SystemIntent {}
public protocol StartDiveIntent: SystemIntent {}
public protocol PushToTalkTransmissionIntent: SystemIntent {}

public protocol StartWorkoutIntent: InstanceDisplayRepresentable, SystemIntent {
    associatedtype WorkoutStyle: AppValue

    var workoutStyle: WorkoutStyle { get set }
    static var suggestedWorkouts: [Self] { get }
}

extension StartWorkoutIntent {
    public static var openAppWhenRun: Bool { true }

    public static func invalidateSuggestedWorkouts() {}

    public init(style: WorkoutStyle) {
        self.init()
        workoutStyle = style
    }
}

extension CameraCaptureIntent {
    /// What the app last handed to its camera extension, kept for the next launch.
    public static var appContext: AppContext? {
        get async throws {
            guard let saved = UserDefaults.standard.data(forKey: cameraContextKey) else { return nil }
            return try JSONDecoder().decode(AppContext.self, from: saved)
        }
    }

    public static func updateAppContext(_ newContext: AppContext?) async throws {
        let saved = try newContext.map { try JSONEncoder().encode($0) }
        UserDefaults.standard.set(saved, forKey: cameraContextKey)
    }

    private static var cameraContextKey: String { "GameBridgeCameraContext." + persistentIdentifier }
}
