// The underscored view methods, and the small values that go with them.
//
// Used by programs that call these methods or read these values.
// Uses the public modifiers that do the same.
//
// Main parts, in order: view methods, telling of changed settings, and small values.

import UIKit

extension View {
    @MainActor @preconcurrency
    public func _addingBackgroundGroup() -> some View { return compositingGroup() }

    nonisolated public func _fixedSize() -> some View { return fixedSize() }

    @MainActor @preconcurrency
    public func _onEnvironmentChange<Value: Equatable>(
        _ keyPath: KeyPath<EnvironmentValues, Value>, perform action: @escaping (_ newValue: Value) -> Void
    ) -> some View {
        return modifier(EnvironmentChange(keyPath: keyPath) { _, new in action(new) })
    }

    @MainActor @preconcurrency
    public func _onEnvironmentChange<Value: Equatable>(
        _ keyPath: KeyPath<EnvironmentValues, Value>,
        perform action: @escaping (_ oldValue: Value?, _ newValue: Value) -> Void
    ) -> some View {
        return modifier(EnvironmentChange(keyPath: keyPath, action: action))
    }
}

/// Tells of a setting when the view is first made and each time the setting is another one.
private nonisolated struct EnvironmentChange<Value: Equatable>: ViewModifier {
    let keyPath: KeyPath<EnvironmentValues, Value>
    let action: (Value?, Value) -> Void
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let node = inputs.node
        let now = inputs.environment[keyPath: modifier.value.keyPath]
        let last = (node.kept["environment value"] as? Kept<Value>)?.value
        if last != now {
            node.kept["environment value"] = Kept(value: now)
            let action = modifier.value.action
            node.updates.afterwards(.changed) { action(last, now) }
        }
        return body(_Graph(), inputs)
    }
}

extension _LayoutTraits: CustomStringConvertible {
    public var description: String { return "_LayoutTraits()" }
}

/// The kind of device that the interface is made for.
public struct AnyInterfaceIdiom: Equatable {
    let idiom: UIUserInterfaceIdiom
}

extension _GraphInputs {
    public static var defaultInterfaceIdiom: AnyInterfaceIdiom { return AnyInterfaceIdiom(idiom: .phone) }
}

extension _HStackLayout {
    public static var implicitRoot: _HStackLayout { return _HStackLayout() }
}

extension _VStackLayout {
    public static var implicitRoot: _VStackLayout { return _VStackLayout() }
}

extension _ZStackLayout {
    public static var implicitRoot: _ZStackLayout { return _ZStackLayout() }
}

public protocol TopLeftGlobalSpaceConstant {
    static var isEnabled: Bool { get }
}

extension MainActor {
    @MainActor @preconcurrency
    public static func assumeIsolatedUnsafe<Answer: Sendable>(
        radar: String, _ operation: @MainActor () throws -> Answer
    ) rethrows -> Answer {
        return try operation()
    }
}
