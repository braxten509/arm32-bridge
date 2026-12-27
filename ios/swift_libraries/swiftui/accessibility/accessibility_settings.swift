// Reads accessibility preferences from the platform and supports view overrides.
//
// Used by views that adapt presentation to assistive technology.
// Uses UIKit's accessibility settings and the environment's override storage.
//
// Main parts, in order: platform settings and view preferences.

import Darwin
import UIKit

private func accessibilitySwitch(_ name: String, default fallback: Bool = false) -> Bool {
    guard let function = dlsym(UnsafeMutableRawPointer(bitPattern: -2), name) else { return fallback }
    return unsafeBitCast(function, to: (@convention(c) () -> Bool).self)()
}

private struct AccessibilityEnabledSetting: EnvironmentKey {
    static var defaultValue: Bool {
        return UIAccessibility.isVoiceOverRunning || UIAccessibility.isSwitchControlRunning
    }
}

private struct CrossFadeSetting: EnvironmentKey {
    static var defaultValue: Bool { return accessibilitySwitch("UIAccessibilityPrefersCrossFadeTransitions") }
}

struct DragIndicatorSetting: EnvironmentKey {
    static let defaultValue = Visibility.automatic
}

private struct SpeechSettings: EnvironmentKey {
    struct Values: Equatable {
        var pitch = 0.0
        var punctuation = false
        var queued = false
        var spells = false
    }
    static let defaultValue = Values()
}

extension EnvironmentValues {
    public var accessibilityEnabled: Bool {
        get { return self[AccessibilityEnabledSetting.self] }
        set { self[AccessibilityEnabledSetting.self] = newValue }
    }

    public var accessibilityPrefersCrossFadeTransitions: Bool {
        get { return self[CrossFadeSetting.self] }
        set { self[CrossFadeSetting.self] = newValue }
    }

    public var accessibilityDifferentiateWithoutColor: Bool {
        return accessibilitySwitch("UIAccessibilityShouldDifferentiateWithoutColor")
    }

    public var accessibilityDimFlashingLights: Bool {
        return accessibilitySwitch("UIAccessibilityIsDimFlashingLightsEnabled")
    }

    public var accessibilityInvertColors: Bool { return UIAccessibility.isInvertColorsEnabled }

    public var accessibilityLargeContentViewerEnabled: Bool {
        return accessibilitySwitch("UIAccessibilityIsLargeContentViewerEnabled")
    }

    public var accessibilityPlayAnimatedImages: Bool {
        return accessibilitySwitch("UIAccessibilityIsAnimatedImagesEnabled", default: true)
    }

    public var accessibilityQuickActionsEnabled: Bool {
        return accessibilitySwitch("UIAccessibilityIsQuickActionsEnabled")
    }

    public var accessibilityReduceHighlightingEffects: Bool {
        return accessibilitySwitch("UIAccessibilityIsReduceHighlightingEffectsEnabled")
    }

    public var accessibilityReduceTransparency: Bool { return UIAccessibility.isReduceTransparencyEnabled }

    public var accessibilityShowBorders: Bool {
        return accessibilitySwitch("UIAccessibilityShowBordersEnabled")
    }

    public var accessibilityShowButtonShapes: Bool {
        return accessibilitySwitch("UIAccessibilityButtonShapesEnabled")
    }

    public var accessibilitySwitchControlEnabled: Bool { return UIAccessibility.isSwitchControlRunning }
    public var accessibilityVoiceOverEnabled: Bool { return UIAccessibility.isVoiceOverRunning }

    var presentationDragIndicator: Visibility {
        get { return self[DragIndicatorSetting.self] }
        set { self[DragIndicatorSetting.self] = newValue }
    }

    fileprivate var speech: SpeechSettings.Values {
        get { return self[SpeechSettings.self] }
        set { self[SpeechSettings.self] = newValue }
    }
}

extension View {
    nonisolated public func presentationDragIndicator(_ visibility: Visibility) -> some View {
        return environment(\.presentationDragIndicator, visibility).sheetOption { $0.dragIndicator = visibility }
    }

    nonisolated public func speechAdjustedPitch(_ value: Double) -> some View {
        return environment(\.speech.pitch, value)
    }

    nonisolated public func speechAlwaysIncludesPunctuation(_ value: Bool = true) -> some View {
        return environment(\.speech.punctuation, value)
    }

    nonisolated public func speechAnnouncementsQueued(_ value: Bool = true) -> some View {
        return environment(\.speech.queued, value)
    }

    nonisolated public func speechSpellsOutCharacters(_ value: Bool = true) -> some View {
        return environment(\.speech.spells, value)
    }
}


extension EnvironmentValues {
    public var _accessibilityDifferentiateWithoutColor: Bool { return accessibilityDifferentiateWithoutColor }
    public var _accessibilityInvertColors: Bool { return accessibilityInvertColors }
    public var _accessibilityLargeContentViewerEnabled: Bool { return accessibilityLargeContentViewerEnabled }
    public var _accessibilityQuickActionsEnabled: Bool { return accessibilityQuickActionsEnabled }
    public var _accessibilityReduceMotion: Bool { return accessibilityReduceMotion }
    public var _accessibilityReduceTransparency: Bool { return accessibilityReduceTransparency }
}

@frozen nonisolated public struct _AccessibilityIgnoresInvertColorsViewModifier: ViewModifier {
    @usableFromInline let active: Bool
    public typealias Body = Never

    @usableFromInline init(active: Bool) { self.active = active }

    public static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs, body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        let description = AccessibilityDescription(changes: [{
            $0.accessibilityIgnoresInvertColors = modifier.value.active
        }])
        return AccessibilityAttachmentModifier._makeView(
            modifier: _GraphValue(AccessibilityAttachmentModifier(description: description)),
            inputs: inputs, body: body)
    }
}


extension UIAccessibilityContrast {
    public init(_ colorSchemeContrast: ColorSchemeContrast?) {
        switch colorSchemeContrast {
        case .standard?: self = .normal
        case .increased?: self = .high
        case nil: self = .unspecified
        }
    }
}
