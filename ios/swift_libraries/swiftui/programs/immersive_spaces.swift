// Holds immersive scenes and answers requests from a phone app.
//
// Used by shared apps that declare an immersive scene on other devices.
// Uses the scene and environment protocols to keep those declarations available.
//
// Main parts, in order: content builder, scene, and environment actions.

@MainActor @preconcurrency
public protocol ImmersiveSpaceContent {
    associatedtype Body: ImmersiveSpaceContent
    @ImmersiveSpaceContentBuilder var body: Body { get }
}

@resultBuilder
public struct ImmersiveSpaceContentBuilder {
    public static func buildBlock<Content: ImmersiveSpaceContent>(_ content: Content) -> Content { return content }
}

extension ImmersiveSpaceContent where Body == Never {
    public var body: Never { return fatalError("This immersive content has no body") }
}

extension Never: ImmersiveSpaceContent {}
extension EmptyView: ImmersiveSpaceContent {}

nonisolated public struct ImmersiveSpace<Content: ImmersiveSpaceContent, Data: Codable & Hashable>: Scene {
    private let identifier: String?
    private let makeContent: (Binding<Data?>) -> Content
    private let initialValue: (() -> Data)?

    private init(identifier: String?, make: @escaping (Binding<Data?>) -> Content, initial: (() -> Data)? = nil) {
        (self.identifier, makeContent, initialValue) = (identifier, make, initial)
    }

    public init(
        id: String, for type: Data.Type,
        @ImmersiveSpaceContentBuilder content: @escaping (Binding<Data?>) -> Content
    ) {
        self.init(identifier: id, make: content)
    }

    public init(for type: Data.Type, @ImmersiveSpaceContentBuilder content: @escaping (Binding<Data?>) -> Content) {
        self.init(identifier: nil, make: content)
    }

    public init(
        id: String, for type: Data.Type = Data.self,
        @ImmersiveSpaceContentBuilder content: @escaping (Binding<Data>) -> Content, defaultValue: @escaping () -> Data
    ) {
        self.init(identifier: id, make: { content(Self.required($0, defaultValue)) }, initial: defaultValue)
    }

    public init(
        for type: Data.Type = Data.self,
        @ImmersiveSpaceContentBuilder content: @escaping (Binding<Data>) -> Content, defaultValue: @escaping () -> Data
    ) {
        self.init(identifier: nil, make: { content(Self.required($0, defaultValue)) }, initial: defaultValue)
    }

    private static func required(_ binding: Binding<Data?>, _ defaultValue: @escaping () -> Data) -> Binding<Data> {
        return Binding(get: { binding.wrappedValue ?? defaultValue() }, set: { binding.wrappedValue = $0 })
    }

    public var body: some Scene { return _EmptyScene() }
}

extension ImmersiveSpace where Data == Never {
    public init(@ImmersiveSpaceContentBuilder content: @escaping () -> Content) {
        self.init(identifier: nil, make: { _ in content() })
    }

    public init(id: String, @ImmersiveSpaceContentBuilder content: () -> Content) {
        let retained = content()
        self.init(identifier: id, make: { _ in retained })
    }
}

@MainActor
public struct OpenImmersiveSpaceAction: Sendable {
    public enum Result: Hashable, Sendable { case opened, userCancelled, error }
    @discardableResult public func callAsFunction(id: String) async -> Result { return .error }
    @discardableResult public func callAsFunction<D: Codable & Hashable>(value: D) async -> Result { return .error }
    @discardableResult public func callAsFunction<D: Codable & Hashable>(id: String, value: D) async -> Result {
        return .error
    }
}

@MainActor
public struct DismissImmersiveSpaceAction {
    public func callAsFunction() async {}
}

extension EnvironmentValues {
    public var openImmersiveSpace: OpenImmersiveSpaceAction { return onMain { OpenImmersiveSpaceAction() } }
    public var dismissImmersiveSpace: DismissImmersiveSpaceAction { return onMain { DismissImmersiveSpaceAction() } }
}
