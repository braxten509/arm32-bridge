// Hands views and scenes their model context and makes the container an app asks for.
//
// Used by programs that import SwiftData and SwiftUI. Apple keeps this in `_SwiftData_SwiftUI`,
// and so do we. Uses our `SwiftUI` environment and SwiftData's containers.
//
// Main parts, in order: the setting, the modifiers of views, those of scenes and making a container.

import Foundation
import SwiftData
import SwiftUI

@_exported import Observation
@_exported import SwiftData

/// Where no container was given: an empty one in memory, so reading the setting never fails.
private enum NoContainer {
    static let context: ModelContext = {
        let memory = ModelConfiguration(isStoredInMemoryOnly: true)
        // An empty schema in memory has no file that could be missing or wrong.
        let container = try! ModelContainer(for: Schema([]), configurations: [memory])
        return ModelContext(container)
    }()
}

private struct ModelContextKey: EnvironmentKey {
    static var defaultValue: ModelContext { NoContainer.context }
}

extension EnvironmentValues {
    public var modelContext: ModelContext {
        get { self[ModelContextKey.self] }
        set { self[ModelContextKey.self] = newValue }
    }
}

extension ModelContext {
    public var debugDescription: String {
        "ModelContext(container: \(Unmanaged.passUnretained(container).toOpaque()), "
            + "hasChanges: \(hasChanges), autosaveEnabled: \(autosaveEnabled))"
    }
}

/// What a `modelContainer(for:)` asks for.
struct ContainerRequest {
    let types: [any PersistentModel.Type]
    let inMemory: Bool
    let autosaves: Bool
    let undoes: Bool
    let onSetup: (Result<ModelContainer, any Error>) -> Void
}

/// Makes the container the first time it is needed and keeps it.
final class ContainerHolder {
    private var made: ModelContext?

    @MainActor func context(_ request: ContainerRequest) -> ModelContext {
        if let made { return made }
        do {
            let settings = ModelConfiguration(isStoredInMemoryOnly: request.inMemory)
            let container = try ModelContainer(for: Schema(request.types), configurations: [settings])
            let context = container.mainContext
            context.autosaveEnabled = request.autosaves
            if request.undoes { context.undoManager = UndoManager() }
            made = context
            request.onSetup(.success(container))
            return context
        } catch {
            made = NoContainer.context
            request.onSetup(.failure(error))
            return NoContainer.context
        }
    }
}

private struct ContainerSetup: ViewModifier {
    let request: ContainerRequest
    @State fileprivate var holder = ContainerHolder()

    func body(content: Content) -> some View {
        content.environment(\.modelContext, holder.context(request))
    }
}

extension View {
    @preconcurrency @MainActor
    public func modelContext(_ modelContext: ModelContext) -> some View {
        environment(\.modelContext, modelContext)
    }

    @preconcurrency @MainActor
    public func modelContainer(_ container: ModelContainer) -> some View {
        environment(\.modelContext, container.mainContext)
    }

    @preconcurrency @MainActor
    public func modelContainer(
        for modelType: any PersistentModel.Type, inMemory: Bool = false, isAutosaveEnabled: Bool = true,
        isUndoEnabled: Bool = false, onSetup: @escaping (Result<ModelContainer, any Error>) -> Void = { _ in }
    ) -> some View {
        modelContainer(
            for: [modelType], inMemory: inMemory, isAutosaveEnabled: isAutosaveEnabled,
            isUndoEnabled: isUndoEnabled, onSetup: onSetup)
    }

    @preconcurrency @MainActor
    public func modelContainer(
        for modelTypes: [any PersistentModel.Type], inMemory: Bool = false, isAutosaveEnabled: Bool = true,
        isUndoEnabled: Bool = false, onSetup: @escaping (Result<ModelContainer, any Error>) -> Void = { _ in }
    ) -> some View {
        modifier(ContainerSetup(request: ContainerRequest(
            types: modelTypes, inMemory: inMemory, autosaves: isAutosaveEnabled, undoes: isUndoEnabled,
            onSetup: onSetup)))
    }
}

extension Scene {
    @preconcurrency @MainActor
    public func modelContext(_ modelContext: ModelContext) -> some Scene {
        modifier(_EnvironmentKeyWritingModifier(keyPath: \EnvironmentValues.modelContext, value: modelContext))
    }

    @preconcurrency @MainActor
    public func modelContainer(_ container: ModelContainer) -> some Scene {
        modelContext(container.mainContext)
    }

    @preconcurrency @MainActor
    public func modelContainer(
        for modelType: any PersistentModel.Type, inMemory: Bool = false, isAutosaveEnabled: Bool = true,
        isUndoEnabled: Bool = false, onSetup: @escaping (Result<ModelContainer, any Error>) -> Void = { _ in }
    ) -> some Scene {
        modelContainer(
            for: [modelType], inMemory: inMemory, isAutosaveEnabled: isAutosaveEnabled,
            isUndoEnabled: isUndoEnabled, onSetup: onSetup)
    }

    /// A scene is made again only with its app, so the holder keeps one container for each request.
    @preconcurrency @MainActor
    public func modelContainer(
        for modelTypes: [any PersistentModel.Type], inMemory: Bool = false, isAutosaveEnabled: Bool = true,
        isUndoEnabled: Bool = false, onSetup: @escaping (Result<ModelContainer, any Error>) -> Void = { _ in }
    ) -> some Scene {
        let request = ContainerRequest(
            types: modelTypes, inMemory: inMemory, autosaves: isAutosaveEnabled, undoes: isUndoEnabled,
            onSetup: onSetup)
        return modelContext(SceneContainers.holder(for: request).context(request))
    }
}

/// The containers of scenes: an app's body runs again and again, and each must stay the same.
@MainActor
private enum SceneContainers {
    private static var holders: [String: ContainerHolder] = [:]

    static func holder(for request: ContainerRequest) -> ContainerHolder {
        let key = request.types.map { String(reflecting: $0) }.joined(separator: ",") + " \(request.inMemory)"
        if let known = holders[key] { return known }
        let made = ContainerHolder()
        holders[key] = made
        return made
    }
}
