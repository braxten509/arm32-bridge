// Small view helpers that compiled programs call without naming them.
//
// Used by code the compiler copied into programs from SwiftUI's own declarations.
// Uses the usual padding, shape filling and view engine.
//
// Main parts, in order: padding and layers, direct engine calls, and small value types.

import CoreGraphics
import Foundation

struct IgnoresAutomaticPaddingKey: EnvironmentKey { static let defaultValue = false }
struct BackgroundLayerKey: EnvironmentKey { static let defaultValue = 0 }

private struct AutomaticPadding: ViewModifier {
    let insets: EdgeInsets?
    @Environment(\.[setting: SettingKind<IgnoresAutomaticPaddingKey>()]) private var isIgnored

    func body(content: Content) -> some View {
        return content.modifier(_PaddingLayout(edges: .all, insets: isIgnored ? EdgeInsets() : insets))
    }
}

private nonisolated struct DefaultContext: ViewModifier {
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        var inside = inputs
        inside.around = inputs.around.alone
        return body(_Graph(), inside)
    }
}

extension View {
    public func _automaticPadding(_ edgeInsets: EdgeInsets? = nil) -> some View {
        return modifier(AutomaticPadding(insets: edgeInsets))
    }

    public func _ignoresAutomaticPadding(_ ignoresPadding: Bool) -> some View {
        return environment(\.[setting: SettingKind<IgnoresAutomaticPaddingKey>()], ignoresPadding)
    }

    public func _tightPadding() -> some View { return padding(8) }

    /// Makes backgrounds inside take the next of the system's background colors, to stand out.
    public func _addingBackgroundLayer() -> some View {
        return transformEnvironment(\.[setting: SettingKind<BackgroundLayerKey>()]) { $0 += 1 }
    }

    nonisolated public func _defaultContext() -> some View { return modifier(DefaultContext()) }

    public static func makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return _makeView(view: view, inputs: inputs)
    }

    public static func makeMapKitView(
        inputs: _ViewInputs, _ body: (MapKitGraphInputs, _ViewInputs) -> Any
    ) -> Any {
        return body(MapKitGraphInputs(environment: inputs.environment), inputs)
    }

    /// A phone's map takes taps on its marks only through its own selection, so there is nothing to hand over.
    public static func mapKitMakeSelectionEnabled<Value: Hashable>(
        forType: Value.Type, inputs: _ViewInputs
    ) -> _GraphValue<(Value) -> Bool>? { return nil }
}

extension ViewModifier {
    public static func makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return _makeView(modifier: modifier, inputs: inputs, body: body) }
}

public struct MapKitGraphInputs {
    var environment: EnvironmentValues
}

@frozen
nonisolated public struct _ForegroundLayerViewModifier: ViewModifier, Animatable {
    @inlinable nonisolated public init() {}
    public typealias AnimatableData = EmptyAnimatableData
    public typealias Body = Never

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs { return body(_Graph(), inputs) }
}

extension _VAlignment {
    public static func == (first: Self, second: Self) -> Bool {
        switch (first, second) {
        case (.top, .top), (.center, .center), (.bottom, .bottom): return true
        default: return false
        }
    }
}

@frozen
public enum SemanticRequirement: Hashable {
    case linkedOnOrAfter, deployedOnOrAfter

    public static func == (first: Self, second: Self) -> Bool {
        switch (first, second) {
        case (.linkedOnOrAfter, .linkedOnOrAfter), (.deployedOnOrAfter, .deployedOnOrAfter): return true
        default: return false
        }
    }
}

/// Programs ask before checking which thread they are on; ours runs all of their calls on the main one.
public struct EnableRuntimeConcurrencyCheck {
    public static var isEnabled: Bool { return false }
}

public struct _ArchivedViewHostDelegate_URLConfiguration {
    public var url: URL
    public var isSensitive: Bool

    public init(url: URL, isSensitive: Bool = false) {
        self.url = url
        self.isSensitive = isSensitive
    }
}
