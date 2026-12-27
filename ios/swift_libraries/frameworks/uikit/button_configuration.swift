// A value describing the title, image and appearance of a button
//
// Used by buttons and unavailable content views.
// Uses UIKit button configuration objects and associated values.
//
// Main parts, in order: configuration values, button setup, and Objective-C bridging.

import Foundation

extension UIButton {
    public struct Configuration: Hashable {
        public enum Size: Hashable {
            case mini, small, medium, large

            init(ordinal: Int) {
                switch ordinal {
                case 1: self = .small
                case 2: self = .mini
                case 3: self = .large
                default: self = .medium
                }
            }

            var ordinal: Int {
                switch self {
                case .medium: return 0
                case .small: return 1
                case .mini: return 2
                case .large: return 3
                }
            }
        }

        public enum TitleAlignment: Hashable {
            case automatic, leading, center, trailing

            init(ordinal: Int) {
                switch ordinal {
                case 1: self = .leading
                case 2: self = .center
                case 3: self = .trailing
                default: self = .automatic
                }
            }

            var ordinal: Int {
                switch self {
                case .automatic: return 0
                case .leading: return 1
                case .center: return 2
                case .trailing: return 3
                }
            }
        }

        public enum CornerStyle: Hashable {
            case fixed, dynamic, small, medium, large, capsule

            init(ordinal: Int) {
                switch ordinal {
                case -1: self = .fixed
                case 1: self = .small
                case 2: self = .medium
                case 3: self = .large
                case 4: self = .capsule
                default: self = .dynamic
                }
            }

            var ordinal: Int {
                switch self {
                case .fixed: return -1
                case .dynamic: return 0
                case .small: return 1
                case .medium: return 2
                case .large: return 3
                case .capsule: return 4
                }
            }
        }

        public enum MacIdiomStyle: Hashable {
            case automatic, bordered, borderless, borderlessTinted

            init(ordinal: Int) {
                switch ordinal {
                case 1: self = .bordered
                case 2: self = .borderless
                case 3: self = .borderlessTinted
                default: self = .automatic
                }
            }

            var ordinal: Int {
                switch self {
                case .automatic: return 0
                case .bordered: return 1
                case .borderless: return 2
                case .borderlessTinted: return 3
                }
            }
        }

        public enum Indicator: Hashable {
            case automatic, none, popup

            init(ordinal: Int) {
                switch ordinal {
                case 1: self = .none
                case 2: self = .popup
                default: self = .automatic
                }
            }

            var ordinal: Int {
                switch self {
                case .automatic: return 0
                case .none: return 1
                case .popup: return 2
                }
            }
        }

        var native: NativeConfiguration

        init(native: NSObject) { self.native = NativeConfiguration(native, copy: true) }

        public static func plain() -> Configuration {
            Configuration(native: makeUIKitObject("UIButtonConfiguration", factory: "plainButtonConfiguration"))
        }

        public static func tinted() -> Configuration {
            Configuration(native: makeUIKitObject("UIButtonConfiguration", factory: "tintedButtonConfiguration"))
        }

        public static func gray() -> Configuration {
            Configuration(native: makeUIKitObject("UIButtonConfiguration", factory: "grayButtonConfiguration"))
        }

        public static func filled() -> Configuration {
            Configuration(native: makeUIKitObject("UIButtonConfiguration", factory: "filledButtonConfiguration"))
        }

        public static func borderless() -> Configuration {
            Configuration(native: makeUIKitObject("UIButtonConfiguration", factory: "borderlessButtonConfiguration"))
        }

        public static func bordered() -> Configuration {
            Configuration(native: makeUIKitObject("UIButtonConfiguration", factory: "borderedButtonConfiguration"))
        }

        public static func borderedTinted() -> Configuration {
            Configuration(
                native: makeUIKitObject(
                    "UIButtonConfiguration", factory: "borderedTintedButtonConfiguration"))
        }

        public static func borderedProminent() -> Configuration {
            Configuration(
                native: makeUIKitObject(
                    "UIButtonConfiguration", factory: "borderedProminentButtonConfiguration"))
        }

        public static func glass() -> Configuration {
            Configuration(native: makeUIKitObject("UIButtonConfiguration", factory: "glassButtonConfiguration"))
        }

        public static func prominentGlass() -> Configuration {
            Configuration(
                native: makeUIKitObject(
                    "UIButtonConfiguration", factory: "prominentGlassButtonConfiguration"))
        }

        public static func clearGlass() -> Configuration {
            Configuration(native: makeUIKitObject("UIButtonConfiguration", factory: "clearGlassButtonConfiguration"))
        }

        public static func prominentClearGlass() -> Configuration {
            Configuration(
                native: makeUIKitObject(
                    "UIButtonConfiguration", factory: "prominentClearGlassButtonConfiguration"))
        }

        public var background: UIBackgroundConfiguration {
            get { native.get("background", or: nil as NSObject?).map { UIBackgroundConfiguration(native: $0) }
                    ?? UIBackgroundConfiguration.clear() }
            set { native.set(newValue.native.object, for: "background") }
        }

        public var cornerStyle: CornerStyle {
            get { CornerStyle(ordinal: native.get("cornerStyle", or: 0)) }
            set { native.set(newValue.ordinal, for: "cornerStyle") }
        }

        public var buttonSize: Size {
            get { Size(ordinal: native.get("buttonSize", or: 0)) }
            set { native.set(newValue.ordinal, for: "buttonSize") }
        }

        public var macIdiomStyle: MacIdiomStyle {
            get { MacIdiomStyle(ordinal: native.get("macIdiomStyle", or: 0)) }
            set { native.set(newValue.ordinal, for: "macIdiomStyle") }
        }

        public var baseForegroundColor: UIColor? {
            get { native.get("baseForegroundColor", or: nil as UIColor?) }
            set { native.set(newValue, for: "baseForegroundColor") }
        }

        public var baseBackgroundColor: UIColor? {
            get { native.get("baseBackgroundColor", or: nil as UIColor?) }
            set { native.set(newValue, for: "baseBackgroundColor") }
        }

        public var image: UIImage? {
            get { native.get("image", or: nil as UIImage?) }
            set { native.set(newValue, for: "image") }
        }

        public var imageColorTransformer: UIConfigurationColorTransformer? {
            get { native.colorTransformer("imageColorTransformer") }
            set { native.setColorTransformer(newValue, for: "imageColorTransformer") }
        }

        public var preferredSymbolConfigurationForImage: UIImage.SymbolConfiguration? {
            get { native.get("preferredSymbolConfigurationForImage", or: nil as UIImage.SymbolConfiguration?) }
            set { native.set(newValue, for: "preferredSymbolConfigurationForImage") }
        }

        public var showsActivityIndicator: Bool {
            get { native.get("showsActivityIndicator", or: false) }
            set { native.set(newValue, for: "showsActivityIndicator") }
        }

        public var activityIndicatorColorTransformer: UIConfigurationColorTransformer? {
            get { native.colorTransformer("activityIndicatorColorTransformer") }
            set { native.setColorTransformer(newValue, for: "activityIndicatorColorTransformer") }
        }

        public var title: String? {
            get { native.get("title", or: nil as String?) }
            set { native.set(newValue, for: "title") }
        }

        public var attributedTitle: AttributedString? {
            get { swiftAttributes(native.get("attributedTitle", or: nil as NSAttributedString?)) }
            set { native.set(nativeAttributes(newValue), for: "attributedTitle") }
        }

        public var titleTextAttributesTransformer: UIConfigurationTextAttributesTransformer? {
            get { native.textTransformer("titleTextAttributesTransformer") }
            set { native.setTextTransformer(newValue, for: "titleTextAttributesTransformer") }
        }

        public var subtitle: String? {
            get { native.get("subtitle", or: nil as String?) }
            set { native.set(newValue, for: "subtitle") }
        }

        public var attributedSubtitle: AttributedString? {
            get { swiftAttributes(native.get("attributedSubtitle", or: nil as NSAttributedString?)) }
            set { native.set(nativeAttributes(newValue), for: "attributedSubtitle") }
        }

        public var subtitleTextAttributesTransformer: UIConfigurationTextAttributesTransformer? {
            get { native.textTransformer("subtitleTextAttributesTransformer") }
            set { native.setTextTransformer(newValue, for: "subtitleTextAttributesTransformer") }
        }

        public var indicator: Indicator {
            get { Indicator(ordinal: native.get("indicator", or: 0)) }
            set { native.set(newValue.ordinal, for: "indicator") }
        }

        public var indicatorColorTransformer: UIConfigurationColorTransformer? {
            get { native.colorTransformer("indicatorColorTransformer") }
            set { native.setColorTransformer(newValue, for: "indicatorColorTransformer") }
        }

        public var symbolContentTransition: UISymbolContentTransition? {
            get { native.get("symbolContentTransition", or: nil as UISymbolContentTransition?) }
            set { native.set(newValue, for: "symbolContentTransition") }
        }

        public var contentInsets: NSDirectionalEdgeInsets {
            get {
                native.insets(
                    "contentInsets", or: NSDirectionalEdgeInsets(top: 7, leading: 12, bottom: 7, trailing: 12))
            }
            set { native.setInsets(newValue, for: "contentInsets") }
        }

        public var imagePlacement: NSDirectionalRectEdge {
            get {
                let leading = NSDirectionalRectEdge.leading.rawValue
                return NSDirectionalRectEdge(rawValue: native.get("imagePlacement", or: leading))
            }
            set { native.set(newValue.rawValue, for: "imagePlacement") }
        }

        public var imagePadding: CGFloat {
            get { native.get("imagePadding", or: CGFloat.zero) }
            set { native.set(newValue, for: "imagePadding") }
        }

        public var titlePadding: CGFloat {
            get { native.get("titlePadding", or: CGFloat(1)) }
            set { native.set(newValue, for: "titlePadding") }
        }

        public var titleAlignment: TitleAlignment {
            get { TitleAlignment(ordinal: native.get("titleAlignment", or: 0)) }
            set { native.set(newValue.ordinal, for: "titleAlignment") }
        }

        public var automaticallyUpdateForSelection: Bool {
            get { native.get("automaticallyUpdateForSelection", or: true) }
            set { native.set(newValue, for: "automaticallyUpdateForSelection") }
        }

        public var titleLineBreakMode: NSLineBreakMode {
            get { lineBreakMode("titleLineBreakMode") }
            set { native.set(newValue.rawValue, for: "titleLineBreakMode") }
        }

        public var subtitleLineBreakMode: NSLineBreakMode {
            get { lineBreakMode("subtitleLineBreakMode") }
            set { native.set(newValue.rawValue, for: "subtitleLineBreakMode") }
        }

        private func lineBreakMode(_ key: String) -> NSLineBreakMode {
            let usual = NSLineBreakMode.byTruncatingTail
            return NSLineBreakMode(rawValue: native.get(key, or: usual.rawValue)) ?? usual
        }

        public var imageReservation: CGFloat {
            get { native.get("imageReservation", or: CGFloat.zero) }
            set { native.set(newValue, for: "imageReservation") }
        }

        public func updated(for button: UIButton) -> Configuration {
            var result = self
            result.native = native.updated("updatedConfigurationForButton:", with: button)
            return result
        }

        public mutating func setDefaultContentInsets() {
            native.call("setDefaultContentInsets", forgetting: "contentInsets")
        }

        public static func == (lhs: Self, rhs: Self) -> Bool {
            lhs.valuesForEquality == rhs.valuesForEquality
        }

        public func hash(into hasher: inout Hasher) { hasher.combine(valuesForEquality) }

        private var valuesForEquality: [AnyHashable] {
            [
                AnyHashable(background),
                AnyHashable(cornerStyle),
                AnyHashable(buttonSize),
                AnyHashable(macIdiomStyle),
                AnyHashable(baseForegroundColor),
                AnyHashable(baseBackgroundColor),
                AnyHashable(image),
                AnyHashable(imageColorTransformer?.identity),
                AnyHashable(preferredSymbolConfigurationForImage),
                AnyHashable(showsActivityIndicator),
                AnyHashable(activityIndicatorColorTransformer?.identity),
                AnyHashable(title),
                AnyHashable(attributedTitle),
                AnyHashable(titleTextAttributesTransformer?.identity),
                AnyHashable(subtitle),
                AnyHashable(attributedSubtitle),
                AnyHashable(subtitleTextAttributesTransformer?.identity),
                AnyHashable(indicator),
                AnyHashable(indicatorColorTransformer?.identity),
                AnyHashable(symbolContentTransition),
                AnyHashable(configurationInsets(contentInsets)),
                AnyHashable(imagePlacement.rawValue),
                AnyHashable(imagePadding),
                AnyHashable(titlePadding),
                AnyHashable(titleAlignment),
                AnyHashable(automaticallyUpdateForSelection),
                AnyHashable(titleLineBreakMode),
                AnyHashable(subtitleLineBreakMode),
                AnyHashable(imageReservation),
            ]
        }
    }

    @MainActor @preconcurrency public convenience init(configuration: Configuration, primaryAction: UIAction? = nil) {
        self.init(type: .system, primaryAction: primaryAction)
        self.configuration = configuration
    }

    // The Swift value is kept too: it holds what UIKit's configuration object has no place for.
    @MainActor @preconcurrency public var configuration: Configuration? {
        get {
            guard let current = value(forKey: "configuration") as? NSObject else { return nil }
            return associatedValue(self, &buttonConfigurationKey) ?? Configuration(native: current)
        }
        set {
            associate(newValue, with: self, &buttonConfigurationKey)
            setValue(newValue?.styledNative, forKey: "configuration")
        }
    }
}

private var buttonConfigurationKey: UInt8 = 0

extension UIButton.Configuration {
    fileprivate var styledNative: NSObject {
        var styled = native
        if let transformer = titleTextAttributesTransformer, let text = attributedTitle ?? title.map(plainText) {
            styled.set(nativeAttributes(transformed(text, by: transformer)), for: "attributedTitle")
        }
        if let transformer = subtitleTextAttributesTransformer,
            let text = attributedSubtitle ?? subtitle.map(plainText)
        {
            styled.set(nativeAttributes(transformed(text, by: transformer)), for: "attributedSubtitle")
        }
        return styled.object
    }

    private func plainText(_ text: String) -> AttributedString { AttributedString(text) }

    private func transformed(
        _ text: AttributedString, by transformer: UIConfigurationTextAttributesTransformer
    ) -> AttributedString {
        var result = text
        result.mergeAttributes(transformer(AttributeContainer()), mergePolicy: .keepNew)
        return result
    }
}

extension UIButton.Configuration: _ObjectiveCBridgeable {
    public typealias _ObjectiveCType = __UIButtonConfiguration

    @_semantics("convertToObjectiveC")
    public func _bridgeToObjectiveC() -> _ObjectiveCType { native.object.copy() as! _ObjectiveCType }

    public static func _forceBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) {
        result = Self(native: input)
    }

    public static func _conditionallyBridgeFromObjectiveC(_ input: _ObjectiveCType, result: inout Self?) -> Bool {
        _forceBridgeFromObjectiveC(input, result: &result)
        return true
    }

    @_effects(readonly)
    public static func _unconditionallyBridgeFromObjectiveC(_ object: _ObjectiveCType?) -> Self {
        object.map { Self(native: $0) } ?? .plain()
    }
}
