// Keeps a view's accessibility focus in step with a program's binding.
//
// Used by accessibilityFocused and accessibilityDefaultFocus.
// Uses the accessibility attachment and UIKit focus notifications.
//
// Main parts, in order: state, focus requests, and default focus.

import UIKit

@propertyWrapper @frozen
public struct AccessibilityFocusState<Value: Hashable>: DynamicProperty, ConnectedProperty {
    @propertyWrapper @frozen public struct Binding {
        private var _binding: SwiftUI.Binding<Value>
        fileprivate init(_ binding: SwiftUI.Binding<Value>) { _binding = binding }
        fileprivate var reset: Value? { return (_binding.location as? FocusLocation<Value>)?.initial }
        public var wrappedValue: Value {
            get { return _binding.wrappedValue }
            nonmutating set { _binding.wrappedValue = newValue }
        }
        public var projectedValue: Self { return self }
    }

    var technologies: AccessibilityTechnologies?
    var value: Value
    var location: AnyLocation<Value>?
    var resetValue: Value

    public init() where Value == Bool { value = false; resetValue = false }
    public init<Wrapped>() where Value == Wrapped?, Wrapped: Hashable { value = nil; resetValue = nil }

    public init(for technologies: AccessibilityTechnologies) where Value == Bool {
        self.init()
        self.technologies = technologies
    }

    public init<Wrapped>(for technologies: AccessibilityTechnologies) where Value == Wrapped?, Wrapped: Hashable {
        self.init()
        self.technologies = technologies
    }

    public var wrappedValue: Value {
        get { return location?.read() ?? value }
        nonmutating set { location?.write(newValue, .now) }
    }

    public var projectedValue: Binding {
        return Binding(.init(location: location ?? FocusLocation(resetValue), value: value))
    }

    mutating func connect(_ node: Node, _ place: Int) {
        let storage = node.kept[place] as? FocusLocation<Value> ?? FocusLocation(resetValue)
        node.kept[place] = storage
        location = storage
    }
}

private struct AccessibilityFocusModifier<Value: Hashable>: ViewModifier {
    let binding: AccessibilityFocusState<Value>.Binding
    let match: Value
    typealias Body = Never

    nonisolated static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let value = modifier.value
        let node = inputs.node
        let focused = node.reading { value.binding.wrappedValue == value.match }
        let previous = node.kept["accessibility was focused"] as? Bool ?? false
        node.kept["accessibility was focused"] = focused
        let attachment = AccessibilityAttachmentModifier(
            description: .init(
                changes: [
                    { view in
                        view.changedFocus = { focused in
                            if focused {
                                value.binding.wrappedValue = value.match
                            } else if value.binding.wrappedValue == value.match, let reset = value.binding.reset {
                                value.binding.wrappedValue = reset
                            }
                        }
                        if focused && !previous {
                            node.updates.afterwards { [weak view] in
                                if let view, !node.isGone {
                                    UIAccessibility.post(notification: .layoutChanged, argument: view)
                                }
                            }
                        }
                    }
                ], makesElement: true))
        return AccessibilityAttachmentModifier._makeView(modifier: _GraphValue(attachment), inputs: inputs, body: body)
    }
}

extension View {
    nonisolated public func accessibilityFocused(_ condition: AccessibilityFocusState<Bool>.Binding) -> some View {
        return accessibilityFocused(condition, equals: true)
    }

    nonisolated public func accessibilityFocused<Value: Hashable>(
        _ binding: AccessibilityFocusState<Value>.Binding, equals value: Value
    ) -> some View {
        return modifier(AccessibilityFocusModifier(binding: binding, match: value))
    }

    nonisolated public func accessibilityDefaultFocus<Value: Hashable>(
        _ binding: AccessibilityFocusState<Value>.Binding, _ value: Value
    ) -> some View {
        return onAppear {
            if binding.wrappedValue == binding.reset { binding.wrappedValue = value }
        }
    }
}
