// The fill, border, image and shadow used behind a UIKit view
//
// Used by cells, buttons and content views.
// Uses UIKit configuration objects and color transformers.
//
// Main parts, in order: background values, state updates, and shadow properties.

import Foundation

private let marginEdgesKey = "edgesAddingLayoutMarginsToBackgroundInsets"

public struct UIBackgroundConfiguration: Hashable {
    var native: NativeConfiguration

    init(native: NSObject) { self.native = NativeConfiguration(native, copy: true) }

    public static func clear() -> UIBackgroundConfiguration {
        UIBackgroundConfiguration(native: makeUIKitObject("UIBackgroundConfiguration", factory: "clearConfiguration"))
    }

    public static func listCell() -> UIBackgroundConfiguration {
        UIBackgroundConfiguration(
            native: makeUIKitObject(
                "UIBackgroundConfiguration", factory: "listCellConfiguration"))
    }

    public static func listHeader() -> UIBackgroundConfiguration {
        UIBackgroundConfiguration(
            native: makeUIKitObject(
                "UIBackgroundConfiguration", factory: "listHeaderConfiguration"))
    }

    public static func listFooter() -> UIBackgroundConfiguration {
        UIBackgroundConfiguration(
            native: makeUIKitObject(
                "UIBackgroundConfiguration", factory: "listFooterConfiguration"))
    }

    public static func listAccompaniedSidebarCell() -> UIBackgroundConfiguration {
        UIBackgroundConfiguration(
            native: makeUIKitObject(
                "UIBackgroundConfiguration", factory: "listAccompaniedSidebarCellConfiguration"))
    }

    public static func listPlainCell() -> UIBackgroundConfiguration {
        UIBackgroundConfiguration(
            native: makeUIKitObject(
                "UIBackgroundConfiguration", factory: "listPlainCellConfiguration"))
    }

    public static func listPlainHeaderFooter() -> UIBackgroundConfiguration {
        UIBackgroundConfiguration(
            native: makeUIKitObject(
                "UIBackgroundConfiguration", factory: "listPlainHeaderFooterConfiguration"))
    }

    public static func listGroupedCell() -> UIBackgroundConfiguration {
        UIBackgroundConfiguration(
            native: makeUIKitObject(
                "UIBackgroundConfiguration", factory: "listGroupedCellConfiguration"))
    }

    public static func listGroupedHeaderFooter() -> UIBackgroundConfiguration {
        UIBackgroundConfiguration(
            native: makeUIKitObject(
                "UIBackgroundConfiguration", factory: "listGroupedHeaderFooterConfiguration"))
    }

    public static func listSidebarHeader() -> UIBackgroundConfiguration {
        UIBackgroundConfiguration(
            native: makeUIKitObject(
                "UIBackgroundConfiguration", factory: "listSidebarHeaderConfiguration"))
    }

    public static func listSidebarCell() -> UIBackgroundConfiguration {
        UIBackgroundConfiguration(
            native: makeUIKitObject(
                "UIBackgroundConfiguration", factory: "listSidebarCellConfiguration"))
    }

    public var customView: UIView? {
        get { native.get("customView", or: nil as UIView?) }
        set { native.set(newValue, for: "customView") }
    }

    public var cornerRadius: CGFloat {
        get { native.get("cornerRadius", or: CGFloat.zero) }
        set { native.set(newValue, for: "cornerRadius") }
    }

    public var backgroundInsets: NSDirectionalEdgeInsets {
        get { native.insets("backgroundInsets") }
        set { native.setInsets(newValue, for: "backgroundInsets") }
    }

    public var edgesAddingLayoutMarginsToBackgroundInsets: NSDirectionalRectEdge {
        get { NSDirectionalRectEdge(rawValue: native.get(marginEdgesKey, or: 0)) }
        set { native.set(newValue.rawValue, for: marginEdgesKey) }
    }

    public var backgroundColor: UIColor? {
        get { native.get("backgroundColor", or: nil as UIColor?) }
        set { native.set(newValue, for: "backgroundColor") }
    }

    public var backgroundColorTransformer: UIConfigurationColorTransformer? {
        get { native.colorTransformer("backgroundColorTransformer") }
        set { native.setColorTransformer(newValue, for: "backgroundColorTransformer") }
    }

    public var visualEffect: UIVisualEffect? {
        get { native.get("visualEffect", or: nil as UIVisualEffect?) }
        set { native.set(newValue, for: "visualEffect") }
    }

    public var image: UIImage? {
        get { native.get("image", or: nil as UIImage?) }
        set { native.set(newValue, for: "image") }
    }

    public var imageContentMode: UIView.ContentMode {
        get { UIView.ContentMode(rawValue: native.get("imageContentMode", or: UIView.ContentMode.scaleToFill.rawValue))
                ?? UIView.ContentMode.scaleToFill }
        set { native.set(newValue.rawValue, for: "imageContentMode") }
    }

    public var strokeColor: UIColor? {
        get { native.get("strokeColor", or: nil as UIColor?) }
        set { native.set(newValue, for: "strokeColor") }
    }

    public var strokeColorTransformer: UIConfigurationColorTransformer? {
        get { native.colorTransformer("strokeColorTransformer") }
        set { native.setColorTransformer(newValue, for: "strokeColorTransformer") }
    }

    public var strokeWidth: CGFloat {
        get { native.get("strokeWidth", or: CGFloat.zero) }
        set { native.set(newValue, for: "strokeWidth") }
    }

    public var strokeOutset: CGFloat {
        get { native.get("strokeOutset", or: CGFloat.zero) }
        set { native.set(newValue, for: "strokeOutset") }
    }

    public var shadowProperties: UIShadowProperties {
        get { native.get("shadowProperties", or: nil as NSObject?).map { UIShadowProperties(native: $0) }
                ?? UIShadowProperties() }
        set { native.set(newValue.native.object, for: "shadowProperties") }
    }

    public func updated(for state: any UIConfigurationState) -> UIBackgroundConfiguration {
        let object = native.object.perform(
            NSSelectorFromString("updatedConfigurationForState:"), with: nativeConfigurationState(state)
        )?.takeUnretainedValue() as! NSObject
        return UIBackgroundConfiguration(native: object)
    }

    public func resolvedBackgroundColor(for tintColor: UIColor) -> UIColor {
        let base = backgroundColor ?? tintColor
        return backgroundColorTransformer?(base) ?? base
    }

    public func resolvedStrokeColor(for tintColor: UIColor) -> UIColor {
        let base = strokeColor ?? tintColor
        return strokeColorTransformer?(base) ?? base
    }

    public static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.valuesForEquality == rhs.valuesForEquality
    }

    public func hash(into hasher: inout Hasher) { hasher.combine(valuesForEquality) }

    private var valuesForEquality: [AnyHashable] {
        [
            AnyHashable(customView),
            AnyHashable(cornerRadius),
            AnyHashable(configurationInsets(backgroundInsets)),
            AnyHashable(edgesAddingLayoutMarginsToBackgroundInsets.rawValue),
            AnyHashable(backgroundColor),
            AnyHashable(backgroundColorTransformer?.identity),
            AnyHashable(visualEffect),
            AnyHashable(image),
            AnyHashable(imageContentMode),
            AnyHashable(strokeColor),
            AnyHashable(strokeColorTransformer?.identity),
            AnyHashable(strokeWidth),
            AnyHashable(strokeOutset),
            AnyHashable(shadowProperties),
        ]
    }
}

extension UIBackgroundConfiguration: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "customView": customView as Any,
            "cornerRadius": cornerRadius as Any,
            "backgroundInsets": backgroundInsets as Any,
            "edgesAddingLayoutMarginsToBackgroundInsets": edgesAddingLayoutMarginsToBackgroundInsets as Any,
            "backgroundColor": backgroundColor as Any,
            "backgroundColorTransformer": backgroundColorTransformer as Any,
            "visualEffect": visualEffect as Any,
            "image": image as Any,
            "imageContentMode": imageContentMode as Any,
            "strokeColor": strokeColor as Any,
            "strokeColorTransformer": strokeColorTransformer as Any,
            "strokeWidth": strokeWidth as Any,
            "strokeOutset": strokeOutset as Any,
            "shadowProperties": shadowProperties as Any,
        ], displayStyle: .struct)
    }
}

public struct UIShadowProperties: Hashable {
    var native: NativeConfiguration

    init(native: NSObject) { self.native = NativeConfiguration(native, copy: true) }

    init() { native = NativeConfiguration(makeUIKitObject("UIShadowProperties", factory: "new")) }

    public var color: UIColor {
        get { native.get("color", or: UIColor.black) }
        set { native.set(newValue, for: "color") }
    }

    public var opacity: CGFloat {
        get { native.get("opacity", or: CGFloat.zero) }
        set { native.set(newValue, for: "opacity") }
    }

    public var radius: CGFloat {
        get { native.get("radius", or: CGFloat.zero) }
        set { native.set(newValue, for: "radius") }
    }

    public var offset: CGSize {
        get { native.size("offset") }
        set { native.setSize(newValue, for: "offset") }
    }

    public var path: UIBezierPath? {
        get { native.get("path", or: nil as UIBezierPath?) }
        set { native.set(newValue, for: "path") }
    }

    public static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.valuesForEquality == rhs.valuesForEquality
    }

    public func hash(into hasher: inout Hasher) { hasher.combine(valuesForEquality) }

    private var valuesForEquality: [AnyHashable] {
        [
            AnyHashable(color),
            AnyHashable(opacity),
            AnyHashable(radius),
            AnyHashable(configurationSize(offset)),
            AnyHashable(path),
        ]
    }
}

extension UIShadowProperties: CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    public var description: String { configurationDescription(customMirror) }
    public var debugDescription: String { description }
    public var customMirror: Mirror {
        Mirror(self, children: [
            "color": color as Any,
            "opacity": opacity as Any,
            "radius": radius as Any,
            "offset": offset as Any,
            "path": path as Any,
        ], displayStyle: .struct)
    }
}
