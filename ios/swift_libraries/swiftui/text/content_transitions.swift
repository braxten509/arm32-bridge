// Sets how changed content moves within a view that remains in place.
//
// Used by Text when its displayed words change.
// Uses the environment for the transition and Movement for its progress.
//
// Main parts, in order: transition choices and view settings.

public struct ContentTransition: Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        case identity
        case opacity
        case interpolate
        case numeric(Bool)
        case number(Double)
        case symbol(String)
    }

    let kind: Kind
    public static let identity = Self(kind: .identity)
    public static let opacity = Self(kind: .opacity)
    public static let interpolate = Self(kind: .interpolate)

    public static func numericText(countsDown: Bool = false) -> Self { Self(kind: .numeric(countsDown)) }
    public static func numericText(value: Double) -> Self { Self(kind: .number(value)) }
}

private struct ContentTransitionKey: EnvironmentKey {
    static let defaultValue = ContentTransition.identity
}

private struct ContentLayerKey: EnvironmentKey { static let defaultValue = false }

extension EnvironmentValues {
    public var contentTransition: ContentTransition {
        get { self[ContentTransitionKey.self] }
        set { self[ContentTransitionKey.self] = newValue }
    }
    public var contentTransitionAddsDrawingGroup: Bool {
        get { self[ContentLayerKey.self] }
        set { self[ContentLayerKey.self] = newValue }
    }
}

extension View {
    nonisolated public func contentTransition(_ transition: ContentTransition) -> some View {
        environment(\.contentTransition, transition)
    }
}
