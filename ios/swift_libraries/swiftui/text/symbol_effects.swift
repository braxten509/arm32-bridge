// Animates the layer that draws a symbol when an effect is active.
//
// Used by symbol images and symbol transitions.
// Uses the view environment and Core Animation keyframes.
//
// Main parts, in order: effect state, layer animation, and symbol modifiers.

import QuartzCore

#if canImport(Symbols)
    import Symbols
#endif

struct PictureEffect: Equatable {
    let name: String
    let continuous: Bool
    let change: Int
}

private struct PictureEffectKey: EnvironmentKey { static let defaultValue: PictureEffect? = nil }
extension EnvironmentValues {
    var pictureEffect: PictureEffect? {
        get { self[PictureEffectKey.self] }
        set { self[PictureEffectKey.self] = newValue }
    }
}

extension PictureEffect {
    func apply(to layer: CALayer) {
        let name = self.name.lowercased()
        let animation: CAKeyframeAnimation
        if name.contains("rotate") {
            animation = CAKeyframeAnimation(keyPath: "transform.rotation")
            animation.values = [0, Double.pi, 2 * Double.pi]
        } else if name.contains("bounce") || name.contains("wiggle") {
            animation = CAKeyframeAnimation(keyPath: "transform.translation.y")
            animation.values = [0, -5, 2, 0]
        } else if name.contains("pulse") || name.contains("variable") {
            animation = CAKeyframeAnimation(keyPath: "opacity")
            animation.values = [1, 0.35, 1]
        } else {
            animation = CAKeyframeAnimation(keyPath: "transform.scale")
            animation.values = [1, 1.18, 1]
        }
        animation.duration = 0.65
        animation.repeatCount = continuous ? .infinity : 0
        layer.add(animation, forKey: "symbol effect")
    }
}

#if canImport(Symbols)
    @frozen
    nonisolated public struct _IndefiniteSymbolEffectModifier: ViewModifier, _GraphInputsModifier {
        @usableFromInline internal var config: SymbolEffectConfiguration
        @usableFromInline internal var options: SymbolEffectOptions
        @usableFromInline internal var isActive: Bool
        public typealias Body = Never

        @usableFromInline
        internal init<Effect: IndefiniteSymbolEffect & SymbolEffect>(
            effect: Effect, options: SymbolEffectOptions, isActive: Bool
        ) {
            (config, self.options, self.isActive) = (effect.configuration, options, isActive)
        }

        public static func _makeInputs(modifier: _GraphValue<Self>, inputs: inout _GraphInputs) {
            let value = modifier.value
            inputs.environment.pictureEffect =
                value.isActive
                ? PictureEffect(name: String(reflecting: value.config), continuous: true, change: 0) : nil
        }

        public static func _makeView(
            modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
        ) -> _ViewOutputs {
            var graph = _GraphInputs(environment: inputs.environment)
            _makeInputs(modifier: modifier, inputs: &graph)
            var changed = inputs
            changed.environment = graph.environment
            return body(_Graph(), changed)
        }
    }

    @frozen
    nonisolated public struct _DiscreteSymbolEffectModifier<Value: Equatable>: ViewModifier, _GraphInputsModifier {
        @usableFromInline internal var config: SymbolEffectConfiguration
        @usableFromInline internal var options: SymbolEffectOptions
        @usableFromInline internal var value: Value
        public typealias Body = Never

        @usableFromInline
        internal init<Effect: DiscreteSymbolEffect & SymbolEffect>(
            effect: Effect, options: SymbolEffectOptions, value: Value
        ) {
            (config, self.options, self.value) = (effect.configuration, options, value)
        }

        public static func _makeInputs(modifier: _GraphValue<Self>, inputs: inout _GraphInputs) {
            inputs.environment.pictureEffect = PictureEffect(
                name: String(reflecting: modifier.value.config), continuous: false, change: 0)
        }

        public static func _makeView(
            modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
        ) -> _ViewOutputs {
            let value = modifier.value
            let previous = inputs.node.kept["symbol value"] as? (Value, Int)
            let count = (previous?.1 ?? 0) + (previous.map { $0.0 == value.value ? 0 : 1 } ?? 0)
            inputs.node.kept["symbol value"] = (value.value, count)
            var changed = inputs
            if count > 0 {
                changed.environment.pictureEffect = PictureEffect(
                    name: String(reflecting: value.config), continuous: false, change: count)
            }
            return body(_Graph(), changed)
        }
    }

    @frozen
    @MainActor @preconcurrency
    public struct SymbolEffectTransition: Transition {
        @usableFromInline internal var config: SymbolEffectConfiguration
        @usableFromInline internal var options: SymbolEffectOptions

        public init<Effect: SymbolEffect & TransitionSymbolEffect>(effect: Effect, options: SymbolEffectOptions) {
            (config, self.options) = (effect.configuration, options)
        }
        public static let properties = TransitionProperties()
        nonisolated public func _makeContentTransition(transition: inout _Transition_ContentTransition) {
            transition.content = .init(kind: .symbol(String(reflecting: config)))
        }
        public func body(content: Content, phase: TransitionPhase) -> some View {
            content.opacity(phase.isIdentity ? 1 : 0).scaleEffect(phase.isIdentity ? 1 : 0.8)
        }
    }

    extension Transition where Self == SymbolEffectTransition {
        public static func symbolEffect<Effect: SymbolEffect & TransitionSymbolEffect>(
            _ effect: Effect, options: SymbolEffectOptions = .default
        ) -> Self {
            Self(effect: effect, options: options)
        }
        public static var symbolEffect: Self { symbolEffect(.automatic) }
    }

    extension ContentTransition {
        public static func symbolEffect<Effect: SymbolEffect & ContentTransitionSymbolEffect>(
            _ effect: Effect, options: SymbolEffectOptions = .default
        ) -> Self { .init(kind: .symbol(String(reflecting: effect.configuration))) }
        public static var symbolEffect: Self { symbolEffect(.automatic) }
    }

    extension View {
        @export(implementation)
        nonisolated public func symbolEffect<Effect: IndefiniteSymbolEffect & SymbolEffect>(
            _ effect: Effect, options: SymbolEffectOptions = .default, isActive: Bool = true
        ) -> some View {
            modifier(_IndefiniteSymbolEffectModifier(effect: effect, options: options, isActive: isActive))
        }

        nonisolated public func symbolEffect<Effect: DiscreteSymbolEffect & SymbolEffect, Value: Equatable>(
            _ effect: Effect, options: SymbolEffectOptions = .default, value: Value
        ) -> some View {
            modifier(_DiscreteSymbolEffectModifier(effect: effect, options: options, value: value))
        }
    }
#endif

#if canImport(Symbols)
    @frozen nonisolated public struct _ConditionalSymbolEffectModifier: ViewModifier, _GraphInputsModifier {
        @usableFromInline internal var config: SymbolEffectConfiguration
        @usableFromInline internal var options: SymbolEffectOptions
        @usableFromInline internal var condition: Bool
        public typealias Body = Never

        @usableFromInline
        internal init<Effect: DiscreteSymbolEffect & SymbolEffect>(
            effect: Effect, options: SymbolEffectOptions, condition: Bool
        ) {
            (config, self.options, self.condition) = (effect.configuration, options, condition)
        }

        public static func _makeInputs(modifier: _GraphValue<Self>, inputs: inout _GraphInputs) {
            let value = modifier.value
            if value.condition {
                inputs.environment.pictureEffect = PictureEffect(
                    name: String(reflecting: value.config), continuous: false, change: 1)
            }
        }
    }
#endif

@frozen nonisolated public struct _SymbolEffectsRemovedModifier: ViewModifier, _GraphInputsModifier {
    @usableFromInline internal var isEnabled: Bool
    public typealias Body = Never

    @usableFromInline internal init(isEnabled: Bool) { self.isEnabled = isEnabled }

    public static func _makeInputs(modifier: _GraphValue<Self>, inputs: inout _GraphInputs) {
        if modifier.value.isEnabled { inputs.environment.pictureEffect = nil }
    }
}

extension View {
    nonisolated public func symbolEffectsRemoved(_ isEnabled: Bool = true) -> some View {
        modifier(_SymbolEffectsRemovedModifier(isEnabled: isEnabled))
    }
}
