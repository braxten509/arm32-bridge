// Carries hover preferences through the view tree.
//
// Used by views and effects that describe a pointer highlight.
// Uses environment settings and the existing hover region modifier.
//
// Main parts, in order: effect composition, built-in effects, and view settings.

public struct _CustomHoverEffectInputs {}
public struct _CustomHoverEffectOutputs {}

public protocol CustomHoverEffect {
    associatedtype Body: CustomHoverEffect
    typealias Content = EmptyHoverEffect
    func body(content: Content) -> Body
    static func _makeCustomHoverEffect(
        effect: _GraphValue<Self>, inputs: _CustomHoverEffectInputs,
        body: @escaping (_CustomHoverEffectInputs) -> _CustomHoverEffectOutputs
    ) -> _CustomHoverEffectOutputs
}

extension CustomHoverEffect {
    public static func _makeCustomHoverEffect(
        effect: _GraphValue<Self>, inputs: _CustomHoverEffectInputs,
        body: @escaping (_CustomHoverEffectInputs) -> _CustomHoverEffectOutputs
    ) -> _CustomHoverEffectOutputs {
        let built = effect.value.body(content: EmptyHoverEffect())
        return Body._makeCustomHoverEffect(effect: _GraphValue(built), inputs: inputs, body: body)
    }

    public func hoverEffectDisabled(_ isDisabled: Bool = true) -> some CustomHoverEffect {
        return GroupHoverEffect(effect: HoverEffect(self), disabled: isDisabled)
    }
}

extension CustomHoverEffect where Self == AutomaticHoverEffect {
    nonisolated public static var automatic: AutomaticHoverEffect { return AutomaticHoverEffect() }
}

extension CustomHoverEffect where Self == HighlightHoverEffect {
    public static var highlight: HighlightHoverEffect { return HighlightHoverEffect() }
}

extension CustomHoverEffect where Self == LiftHoverEffect {
    public static var lift: LiftHoverEffect { return LiftHoverEffect() }
}

extension CustomHoverEffect where Body == Never {
    public func body(content: Content) -> Never { return fatalError("This hover effect has no body") }
}

extension Never: CustomHoverEffect {
    public static func _makeCustomHoverEffect(
        effect: _GraphValue<Self>, inputs: _CustomHoverEffectInputs,
        body: @escaping (_CustomHoverEffectInputs) -> _CustomHoverEffectOutputs
    ) -> _CustomHoverEffectOutputs {
        return body(inputs)
    }
}

public struct EmptyHoverEffect: CustomHoverEffect {
    public typealias Body = Never

    public static func _makeCustomHoverEffect(
        effect: _GraphValue<Self>, inputs: _CustomHoverEffectInputs,
        body: @escaping (_CustomHoverEffectInputs) -> _CustomHoverEffectOutputs
    ) -> _CustomHoverEffectOutputs {
        return body(inputs)
    }
}

public struct AutomaticHoverEffect: CustomHoverEffect {
    public init() {}
    public func body(content: Content) -> some CustomHoverEffect { return content }
}

public struct HighlightHoverEffect: CustomHoverEffect {
    public init() {}
    public func body(content: Content) -> some CustomHoverEffect { return content }
}

public struct LiftHoverEffect: CustomHoverEffect {
    public init() {}
    public func body(content: Content) -> some CustomHoverEffect { return content }
}

public struct HoverEffect: CustomHoverEffect {
    public typealias Body = Never
    private let build: (_CustomHoverEffectInputs, @escaping (_CustomHoverEffectInputs) -> _CustomHoverEffectOutputs)
        -> _CustomHoverEffectOutputs

    public init<Effect: CustomHoverEffect>(_ effect: Effect) {
        build = { Effect._makeCustomHoverEffect(effect: _GraphValue(effect), inputs: $0, body: $1) }
    }

    public static var automatic: Self { return Self(AutomaticHoverEffect()) }
    public static var highlight: Self { return Self(HighlightHoverEffect()) }
    public static var lift: Self { return Self(LiftHoverEffect()) }

    public static func _makeCustomHoverEffect(
        effect: _GraphValue<Self>, inputs: _CustomHoverEffectInputs,
        body: @escaping (_CustomHoverEffectInputs) -> _CustomHoverEffectOutputs
    ) -> _CustomHoverEffectOutputs {
        return effect.value.build(inputs, body)
    }
}

public struct GroupHoverEffect: CustomHoverEffect {
    public typealias Body = Never
    let effect: HoverEffect
    let disabled: Bool

    public static func _makeCustomHoverEffect(
        effect: _GraphValue<Self>, inputs: _CustomHoverEffectInputs,
        body: @escaping (_CustomHoverEffectInputs) -> _CustomHoverEffectOutputs
    ) -> _CustomHoverEffectOutputs {
        guard !effect.value.disabled else { return body(inputs) }
        return HoverEffect._makeCustomHoverEffect(effect: _GraphValue(effect.value.effect), inputs: inputs, body: body)
    }
}

private struct HoverEnabledSetting: EnvironmentKey { static let defaultValue = true }
private struct HoverDefaultSetting: EnvironmentKey { static let defaultValue: HoverEffect? = nil }
private struct HoverChoiceSetting: EnvironmentKey { static let defaultValue = HoverEffect.automatic }

extension EnvironmentValues {
    public var isHoverEffectEnabled: Bool {
        get { return self[HoverEnabledSetting.self] }
        set { self[HoverEnabledSetting.self] = newValue }
    }
}

extension View {
    nonisolated public func defaultHoverEffect(_ effect: HoverEffect?) -> some View {
        return environment(\.[setting: SettingKind<HoverDefaultSetting>()], effect)
    }

    nonisolated public func defaultHoverEffect(_ effect: some CustomHoverEffect) -> some View {
        return environment(\.[setting: SettingKind<HoverDefaultSetting>()], HoverEffect(effect))
    }

    nonisolated public func hoverEffect(_ effect: HoverEffect = .automatic) -> some View {
        return hoverEffect(effect, isEnabled: true)
    }

    nonisolated public func hoverEffect(_ effect: HoverEffect = .automatic, isEnabled: Bool = true) -> some View {
        return environment(\.[setting: SettingKind<HoverChoiceSetting>()], effect).hoverEffectDisabled(!isEnabled)
    }

    nonisolated public func hoverEffect(
        _ effect: some CustomHoverEffect = .automatic, isEnabled: Bool = true
    ) -> some View {
        return hoverEffect(HoverEffect(effect), isEnabled: isEnabled)
    }

    nonisolated public func hoverEffectDisabled(_ disabled: Bool = true) -> some View {
        return transformEnvironment(\.isHoverEffectEnabled) { $0 = $0 && !disabled }
    }
}
