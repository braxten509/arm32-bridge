// Keeps keyboard focus in step with a program's focus binding.
//
// Used by focus modifiers and keyboard handling.
// Uses the update queue and UIKit's first responder.
//
// Main parts, in order: focus state, view bindings, and focus modifiers.

import UIKit

@frozen @propertyWrapper
public struct FocusState<Value: Hashable>: DynamicProperty, ConnectedProperty {
    @frozen @propertyWrapper public struct Binding {
        private var _binding: SwiftUI.Binding<Value>
        fileprivate init(_ binding: SwiftUI.Binding<Value>) { _binding = binding }
        fileprivate var resetValue: Value? {
            return (_binding.location as? FocusLocation<Value>)?.initial
        }
        public var wrappedValue: Value {
            get { return _binding.wrappedValue }
            nonmutating set { _binding.wrappedValue = newValue }
        }
        public var projectedValue: Self { return self }
    }

    var value: Value
    var location: AnyLocation<Value>?
    var resetValue: Value

    public init() where Value == Bool { value = false; resetValue = false }
    public init<Wrapped>() where Value == Wrapped?, Wrapped: Hashable { value = nil; resetValue = nil }

    public var wrappedValue: Value {
        get { return location?.read() ?? value }
        nonmutating set { location?.write(newValue, .now) }
    }

    public var projectedValue: Binding {
        let location = location ?? FocusLocation(resetValue)
        return Binding(.init(location: location, value: value))
    }

    mutating func connect(_ node: Node, _ place: Int) {
        let storage = node.kept[place] as? FocusLocation<Value> ?? FocusLocation(resetValue)
        node.kept[place] = storage
        location = storage
    }
}

final class FocusLocation<Value>: AnyLocation<Value> {
    let initial: Value
    private let storage: KeptValue<Value>

    init(_ value: Value) {
        initial = value
        storage = KeptValue(value)
    }

    override func read() -> Value { return storage.read() }
    override func write(_ value: Value, _ transaction: Transaction) { storage.write(value, transaction) }
    override func watch(_ node: Node) { storage.watch(node) }
}

public struct FocusInteractions: OptionSet, Sendable {
    public var rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public static let activate = Self(rawValue: 1)
    public static let edit = Self(rawValue: 2)
    public static var automatic: Self { return [.activate, .edit] }
}

public struct DefaultFocusEvaluationPriority: Sendable {
    let userInitiated: Bool
    public static let automatic = Self(userInitiated: false)
    public static let userInitiated = Self(userInitiated: true)
}

private struct FocusEffectSetting: EnvironmentKey {
    static let defaultValue = true
}

private struct FocusedSetting: EnvironmentKey {
    static let defaultValue = false
}

private struct NativeFocusSetting: EnvironmentKey {
    static let defaultValue: FocusTarget? = nil
}

extension EnvironmentValues {
    var nativeFocusTarget: FocusTarget? {
        get { self[NativeFocusSetting.self] }
        set { self[NativeFocusSetting.self] = newValue }
    }

    public var isFocusEffectEnabled: Bool {
        get { return self[FocusEffectSetting.self] }
        set { self[FocusEffectSetting.self] = newValue }
    }

    public var isFocused: Bool {
        return self[FocusedSetting.self]
    }
}

final class FocusTarget: PartsView {
    var enabled = true
    weak var nativeResponder: UIView?
    var notify: (Bool) -> Void = { _ in }
    override var canBecomeFirstResponder: Bool { return enabled }
    override var canBecomeFocused: Bool { return enabled }

    override func becomeFirstResponder() -> Bool {
        let result = super.becomeFirstResponder()
        if result { notify(true) }
        return result
    }

    override func resignFirstResponder() -> Bool {
        let result = super.resignFirstResponder()
        if result { notify(false) }
        return result
    }
}

private struct FocusModifier: ViewModifier {
    let enabled: Bool
    let requested: (() -> Bool)?
    let notify: (Bool) -> Void
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        return onMain {
            let node = inputs.node
            let value = modifier.value
            let wanted = node.reading { value.requested?() }
            var inner = inputs
            inner.environment[FocusedSetting.self] = wanted ?? false
            let target = node.kept["focus target"] as? FocusTarget ?? FocusTarget()
            node.kept["focus target"] = target
            node.kept["focus group"] = target
            inner.environment.nativeFocusTarget = target
            return body(_Graph(), inner).changing { item in
                grouped(item, inputs, "focus group") { _ in
                    target.enabled = value.enabled && inputs.environment.isEnabled
                    target.notify = { focused in
                        value.notify(focused)
                        refreshFocusedValues(node)
                    }
                    guard let wanted else { return }
                    node.updates.afterwards {
                        guard !node.isGone else { return }
                        let responder = target.nativeResponder ?? target
                        if wanted && target.enabled && !responder.isFirstResponder {
                            _ = responder.becomeFirstResponder()
                        }
                        if !wanted && responder.isFirstResponder { _ = responder.resignFirstResponder() }
                    }
                }
            }
        }
    }
}

private struct DefaultFocusModifier<Value: Hashable>: ViewModifier {
    let binding: FocusState<Value>.Binding
    let value: Value
    let priority: DefaultFocusEvaluationPriority
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let node = inputs.node
        let setting = modifier.value
        if node.kept["default focus"] == nil {
            node.kept["default focus"] = true
            node.updates.afterwards {
                if !node.isGone { setting.binding.wrappedValue = setting.value }
            }
        }
        return body(_Graph(), inputs)
    }
}

extension View {
    nonisolated public func focused(_ condition: FocusState<Bool>.Binding) -> some View {
        return focusTarget(read: { condition.wrappedValue }, write: { condition.wrappedValue = $0 })
    }

    nonisolated public func focused<Value: Hashable>(_ binding: FocusState<Value>.Binding, equals value: Value)
        -> some View
    {
        let reset = binding.resetValue ?? binding.wrappedValue
        return focusTarget(
            read: { binding.wrappedValue == value },
            write: { focused in
                if focused {
                    binding.wrappedValue = value
                } else if binding.wrappedValue == value {
                    binding.wrappedValue = reset
                }
            })
    }

    nonisolated private func focusTarget(read: @escaping () -> Bool, write: @escaping (Bool) -> Void) -> some View {
        return modifier(FocusModifier(enabled: true, requested: read, notify: write))
    }

    nonisolated public func focusable(_ isFocusable: Bool = true) -> some View {
        return focusable(isFocusable, interactions: .automatic)
    }

    nonisolated public func focusable(_ isFocusable: Bool = true, interactions: FocusInteractions) -> some View {
        return modifier(FocusModifier(enabled: isFocusable && !interactions.isEmpty, requested: nil, notify: { _ in }))
    }

    nonisolated public func defaultFocus<Value: Hashable>(
        _ binding: FocusState<Value>.Binding, _ value: Value, priority: DefaultFocusEvaluationPriority = .automatic
    ) -> some View {
        return modifier(DefaultFocusModifier(binding: binding, value: value, priority: priority))
    }

    nonisolated public func focusEffectDisabled(_ disabled: Bool = true) -> some View {
        return environment(\.isFocusEffectEnabled, !disabled)
    }
}
