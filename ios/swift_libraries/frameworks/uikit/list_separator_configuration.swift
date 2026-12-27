// The lines a list draws above and below its rows.
//
// Used by list layout configurations and their per-row separator handlers.
// Uses UIKit's Objective-C separator configuration to pass through separator handlers.
//
// Main parts, in order: the values, equality, descriptions, then the Objective-C bridge.

import Foundation
import ObjectiveC

public struct UIListSeparatorConfiguration: Hashable {
    public enum Visibility: Hashable {
        case automatic
        case visible
        case hidden

        init(ordinal: Int) {
            switch ordinal {
            case 1: self = .visible
            case 2: self = .hidden
            default: self = .automatic
            }
        }

        var ordinal: Int {
            switch self {
            case .automatic: return 0
            case .visible: return 1
            case .hidden: return 2
            }
        }
    }

    public var topSeparatorVisibility: Visibility = .automatic
    public var bottomSeparatorVisibility: Visibility = .automatic
    public static let automaticInsets = NSDirectionalEdgeInsets(
        top: .greatestFiniteMagnitude, leading: .greatestFiniteMagnitude, bottom: .greatestFiniteMagnitude,
        trailing: .greatestFiniteMagnitude)
    public var topSeparatorInsets = UIListSeparatorConfiguration.automaticInsets
    public var bottomSeparatorInsets = UIListSeparatorConfiguration.automaticInsets
    public var color: UIColor = .separator
    public var multipleSelectionColor: UIColor = .separator
    public var visualEffect: UIVisualEffect?
    private var appearance: UICollectionLayoutListConfiguration.Appearance

    public init(listAppearance: UICollectionLayoutListConfiguration.Appearance) {
        appearance = listAppearance
    }

    public static func == (a: UIListSeparatorConfiguration, b: UIListSeparatorConfiguration) -> Bool {
        a.compared == b.compared
    }

    public func hash(into hasher: inout Hasher) { hasher.combine(compared) }

    private var compared: [AnyHashable] {
        [
            AnyHashable(topSeparatorVisibility), AnyHashable(bottomSeparatorVisibility),
            AnyHashable(configurationInsets(topSeparatorInsets)),
            AnyHashable(configurationInsets(bottomSeparatorInsets)), AnyHashable(color),
            AnyHashable(multipleSelectionColor), AnyHashable(visualEffect),
        ]
    }
}

extension UIListSeparatorConfiguration: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "topSeparatorVisibility": topSeparatorVisibility,
            "bottomSeparatorVisibility": bottomSeparatorVisibility,
            "topSeparatorInsets": topSeparatorInsets,
            "bottomSeparatorInsets": bottomSeparatorInsets,
            "color": color,
            "multipleSelectionColor": multipleSelectionColor,
            "visualEffect": visualEffect as Any,
        ], displayStyle: .struct)
    }
}

extension UIListSeparatorConfiguration: _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __UIListSeparatorConfiguration

    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> _ObjectiveCType {
        let object = makeNative("UIListSeparatorConfiguration", "initWithListAppearance:", appearance.ordinal)
        var values = NativeConfiguration(object)
        values.set(topSeparatorVisibility.ordinal, for: "topSeparatorVisibility")
        values.set(bottomSeparatorVisibility.ordinal, for: "bottomSeparatorVisibility")
        values.setInsets(topSeparatorInsets, for: "topSeparatorInsets")
        values.setInsets(bottomSeparatorInsets, for: "bottomSeparatorInsets")
        values.set(color, for: "color")
        values.set(multipleSelectionColor, for: "multipleSelectionColor")
        values.set(visualEffect, for: "visualEffect")
        return unsafeDowncast(values.object, to: _ObjectiveCType.self)
    }

    public static func _forceBridgeFromObjectiveC(_ source: _ObjectiveCType, result: inout Self?) {
        var made = Self(listAppearance: .plain)
        let values = NativeConfiguration(source)
        made.topSeparatorVisibility = Visibility(ordinal: values.get("topSeparatorVisibility", or: 0))
        made.bottomSeparatorVisibility = Visibility(ordinal: values.get("bottomSeparatorVisibility", or: 0))
        made.topSeparatorInsets = values.insets("topSeparatorInsets", or: automaticInsets)
        made.bottomSeparatorInsets = values.insets("bottomSeparatorInsets", or: automaticInsets)
        made.color = values.get("color", or: UIColor.separator)
        made.multipleSelectionColor = values.get("multipleSelectionColor", or: UIColor.separator)
        made.visualEffect = values.get("visualEffect", or: nil as UIVisualEffect?)
        result = made
    }

    public static func _conditionallyBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) -> Bool {
        _forceBridgeFromObjectiveC(input, result: &result)
        return true
    }

    @_effects(readonly)
    public static func _unconditionallyBridgeFromObjectiveC(_ configuration: _ObjectiveCType?) -> Self {
        var result: Self?
        if let configuration { _forceBridgeFromObjectiveC(configuration, result: &result) }
        return result ?? Self(listAppearance: .plain)
    }
}
