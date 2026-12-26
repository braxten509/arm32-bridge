// Holds preview settings declared by an app's source.
//
// Used by preview providers and preview modifiers.
// Uses view traits so the settings travel with their view.
//
// Main parts, in order: preview providers, modifiers, and traits.

import DeveloperToolsSupport

public enum PreviewPlatform: Hashable, Sendable {
    case iOS
    case macOS
    case tvOS
    case watchOS
}

@MainActor @preconcurrency
public protocol _PreviewProvider {
    static var _previews: Any { get }
    static var _platform: PreviewPlatform? { get }
}

@MainActor @preconcurrency
public protocol PreviewProvider: _PreviewProvider {
    associatedtype Previews: View
    @ViewBuilder static var previews: Previews { get }
    static var platform: PreviewPlatform? { get }
}

extension PreviewProvider {
    public static var platform: PreviewPlatform? { return nil }
    public static var _previews: Any { return previews }
    public static var _platform: PreviewPlatform? { return platform }
}

@MainActor
public protocol PreviewModifier {
    associatedtype Context = Void
    associatedtype Body: View
    typealias Content = PreviewModifierContent
    static func makeSharedContext() async throws -> Context
    @ViewBuilder func body(content: Content, context: Context) -> Body
}

extension PreviewModifier where Context == Void {
    @MainActor public static func makeSharedContext() async throws -> Context { return () }
}

nonisolated public struct PreviewModifierContent: View {
    let content: AnyView
    public typealias Body = Never

    nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return make(view.value.content, 0, inputs)
    }
}

public struct PreviewDevice: RawRepresentable, ExpressibleByStringLiteral, Sendable {
    public let rawValue: String
    public init(rawValue: String) { self.rawValue = rawValue }
    public init(stringLiteral: String) { self.init(rawValue: stringLiteral) }
}

public protocol PreviewContextKey {
    associatedtype Value
    static var defaultValue: Value { get }
}

public protocol PreviewContext {
    subscript<Key: PreviewContextKey>(key: Key.Type) -> Key.Value { get }
}

extension PreviewContext {
    public subscript<Key: PreviewContextKey>(key: Key.Type) -> Key.Value { return Key.defaultValue }
}

public struct InterfaceOrientation: CaseIterable, Identifiable, Equatable, Sendable {
    public let id: String
    public static let portrait = Self(id: "portrait")
    public static let portraitUpsideDown = Self(id: "portraitUpsideDown")
    public static let landscapeLeft = Self(id: "landscapeLeft")
    public static let landscapeRight = Self(id: "landscapeRight")
    public static var allCases: [Self] { return [.portrait, .portraitUpsideDown, .landscapeLeft, .landscapeRight] }
}

@usableFromInline
internal struct PreviewDeviceTraitKey: _ViewTraitKey {
    @usableFromInline
    static var defaultValue: PreviewDevice? { return nil }
}

@usableFromInline
internal struct PreviewDisplayNameTraitKey: _ViewTraitKey {
    @usableFromInline
    static var defaultValue: String? { return nil }
}

@usableFromInline
internal struct PreviewContextTraitKey: _ViewTraitKey {
    @usableFromInline
    static var defaultValue: (any PreviewContext)? { return nil }
}

@usableFromInline
internal struct PreviewInterfaceOrientationTraitKey: _ViewTraitKey {
    @usableFromInline
    static var defaultValue: InterfaceOrientation { return .portrait }
}

@usableFromInline
package struct PreviewColorSchemeTraitKey: _ViewTraitKey {
    @usableFromInline
    package static var defaultValue: ColorScheme? { return nil }
}

@usableFromInline
internal struct PreviewLayoutTraitKey: _ViewTraitKey {
    @usableFromInline
    static var defaultValue: PreviewLayout { return .device }
}

extension View {
    nonisolated public func previewLayout(_ value: PreviewLayout) -> some View {
        return _trait(PreviewLayoutTraitKey.self, value)
    }
}

extension View {
    nonisolated public func previewDevice(_ value: PreviewDevice?) -> some View {
        return _trait(PreviewDeviceTraitKey.self, value)
    }

    nonisolated public func previewDisplayName(_ value: String?) -> some View {
        return _trait(PreviewDisplayNameTraitKey.self, value)
    }

    nonisolated public func previewContext<Context: PreviewContext>(_ value: Context) -> some View {
        return _trait(PreviewContextTraitKey.self, value)
    }

    nonisolated public func previewInterfaceOrientation(_ value: InterfaceOrientation) -> some View {
        return _trait(PreviewInterfaceOrientationTraitKey.self, value)
    }
}

extension Preview {
    @MainActor
    public init(
        _ name: String? = nil, traits: PreviewTrait<Preview.ViewTraits>...,
        body: @escaping @MainActor () -> any View
    ) {
        self.init(name: name, traits: traits, pages: [{ AnyView(body()) }])
    }

    @MainActor
    public init<Argument>(
        _ name: String? = nil, traits: PreviewTrait<Preview.ViewTraits>..., arguments: [Argument],
        @ViewBuilder body: @escaping @MainActor (Argument) -> any View
    ) {
        let pages: [@MainActor @Sendable () -> Any] = arguments.map { value in
            return { AnyView(body(value)) }
        }
        self.init(name: name, traits: traits, pages: pages)
    }
}

extension PreviewTrait where T == Preview.ViewTraits {
    @MainActor
    public static func modifier(_ modifier: some PreviewModifier) -> PreviewTrait<T> {
        return PreviewTrait(value: modifier)
    }
}
