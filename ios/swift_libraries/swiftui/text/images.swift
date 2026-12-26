// Pictures resolve against the program bundle and the current symbol settings.
//
// Used by Image, Label and text with inline pictures.
// Uses UIKit for loading, tinting and drawing pictures.
//
// Main parts, in order: picture providers, initializers, and the drawing view.

import CoreGraphics
import CoreText
import Foundation
import UIKit

#if canImport(DeveloperToolsSupport)
    import DeveloperToolsSupport
#endif

@usableFromInline
package class AnyImageProviderBox {
    let picture: Picture
    init(_ picture: Picture) { self.picture = picture }
}

struct Picture: Equatable {
    enum Source: Equatable {
        case asset(String, Bundle?)
        case symbol(String)
        case uiImage(UIImage)
        case drawn(DrawnPicture)
    }

    var source: Source
    var label: Text?
    var variable: Double?
    var palette: [Color]?
    var resize: Image.ResizingMode?
    var insets = EdgeInsets()
    var rendering: Image.TemplateRenderingMode?
    var interpolation = Image.Interpolation.medium
    var antialiased = true
    var dynamicRange: Image.DynamicRange?
    var symbolMode: SymbolRenderingMode?
    var colorMode: SymbolColorRenderingMode?
    var variableMode: SymbolVariableValueMode?
}

final class DrawnPicture: Equatable {
    let size: CGSize
    let opaque: Bool
    let mode: ColorRenderingMode
    let render: (inout GraphicsContext) -> Void

    init(
        _ size: CGSize, _ opaque: Bool, _ mode: ColorRenderingMode, _ render: @escaping (inout GraphicsContext) -> Void
    ) {
        (self.size, self.opaque, self.mode, self.render) = (size, opaque, mode, render)
    }

    static func == (lhs: DrawnPicture, rhs: DrawnPicture) -> Bool { lhs === rhs }

    func image(_ environment: EnvironmentValues) -> UIImage? {
        guard size.width.isFinite, size.height.isFinite, size.width > 0, size.height > 0 else { return nil }
        let format = UIGraphicsImageRendererFormat()
        format.scale = environment.displayScale
        format.opaque = opaque
        format.preferredRange = mode == .extendedLinear ? .extended : .standard
        return UIGraphicsImageRenderer(size: size, format: format).image { renderer in
            var context = GraphicsContext(renderer.cgContext, CGRect(origin: .zero, size: size), environment)
            render(&context)
        }
    }
}

@frozen
public struct Image: Equatable, @unchecked Sendable {
    @usableFromInline package var provider: AnyImageProviderBox

    private init(_ picture: Picture) { provider = AnyImageProviderBox(picture) }
    public static func == (lhs: Image, rhs: Image) -> Bool { lhs.provider.picture == rhs.provider.picture }

    public enum Scale: Hashable, Sendable { case small, medium, large }
    public enum TemplateRenderingMode: Hashable, Sendable { case template, original }
    public enum Interpolation: Hashable, Sendable { case none, low, medium, high }
    public enum ResizingMode: Hashable, Sendable { case tile, stretch }

    @frozen public enum Orientation: UInt8, CaseIterable, Hashable, Sendable {
        case up, upMirrored, down, downMirrored, left, leftMirrored, right, rightMirrored

        var uiOrientation: UIImage.Orientation {
            switch self {
            case .up: return .up
            case .upMirrored: return .upMirrored
            case .down: return .down
            case .downMirrored: return .downMirrored
            case .left: return .left
            case .leftMirrored: return .leftMirrored
            case .right: return .right
            case .rightMirrored: return .rightMirrored
            }
        }
    }

    public struct DynamicRange: Hashable, Sendable {
        let value: Int
        public static let standard = DynamicRange(value: 0)
        public static let constrainedHigh = DynamicRange(value: 1)
        public static let high = DynamicRange(value: 2)
    }

    public static let _mainNamedBundle: Bundle? = .main

    public init(_ name: String, bundle: Bundle? = nil) {
        self.init(Picture(source: .asset(name, bundle), label: Text(LocalizedStringKey(name))))
    }
    public init(_ name: String, bundle: Bundle? = nil, label: Text) {
        self.init(Picture(source: .asset(name, bundle), label: label))
    }
    public init(decorative name: String, bundle: Bundle? = nil) {
        self.init(Picture(source: .asset(name, bundle)))
    }
    public init(systemName: String) { self.init(Picture(source: .symbol(systemName))) }
    public init(_internalSystemName systemName: String) { self.init(systemName: systemName) }
    public init(systemName: String, variableValue: Double?) {
        self.init(Picture(source: .symbol(systemName), variable: variableValue))
    }
    public init(_internalSystemName systemName: String, variableValue: Double?) {
        self.init(systemName: systemName, variableValue: variableValue)
    }
    public init(_ name: String, variableValue: Double?, bundle: Bundle? = nil) {
        self.init(name, variableValue: variableValue, bundle: bundle, label: Text(LocalizedStringKey(name)))
    }
    public init(_ name: String, variableValue: Double?, bundle: Bundle? = nil, label: Text) {
        self.init(Picture(source: .asset(name, bundle), label: label, variable: variableValue))
    }
    public init(decorative name: String, variableValue: Double?, bundle: Bundle? = nil) {
        self.init(Picture(source: .asset(name, bundle), variable: variableValue))
    }
    public init(_systemName systemName: String, colorPalette: [Color]? = nil) {
        self.init(Picture(source: .symbol(systemName), palette: colorPalette))
    }
    public init(_internalSystemName systemName: String, colorPalette: [Color]? = nil) {
        self.init(_systemName: systemName, colorPalette: colorPalette)
    }
    public init(uiImage: UIImage) { self.init(Picture(source: .uiImage(uiImage))) }
    public init(
        size: CGSize, label: Text? = nil, opaque: Bool = false, colorMode: ColorRenderingMode = .nonLinear,
        renderer: @escaping (inout GraphicsContext) -> Void
    ) {
        self.init(Picture(source: .drawn(DrawnPicture(size, opaque, colorMode, renderer)), label: label))
    }
    #if canImport(DeveloperToolsSupport)
        public init(_ resource: ImageResource) { self.init(resource.name, bundle: resource.bundle) }
    #endif
    public init(_ cgImage: CGImage, scale: CGFloat, orientation: Orientation = .up, label: Text) {
        let image = UIImage(cgImage: cgImage, scale: scale, orientation: orientation.uiOrientation)
        self.init(Picture(source: .uiImage(image), label: label))
    }
    public init(decorative cgImage: CGImage, scale: CGFloat, orientation: Orientation = .up) {
        self.init(uiImage: UIImage(cgImage: cgImage, scale: scale, orientation: orientation.uiOrientation))
    }

    private func changing(_ change: (inout Picture) -> Void) -> Image {
        var picture = provider.picture
        change(&picture)
        return Image(picture)
    }

    public func resizable(capInsets: EdgeInsets = EdgeInsets(), resizingMode: ResizingMode = .stretch) -> Image {
        changing { picture in
            picture.resize = resizingMode
            picture.insets = capInsets
        }
    }
    public func renderingMode(_ renderingMode: TemplateRenderingMode?) -> Image {
        changing { $0.rendering = renderingMode }
    }
    public func interpolation(_ interpolation: Interpolation) -> Image { changing { $0.interpolation = interpolation } }
    public func antialiased(_ isAntialiased: Bool) -> Image { changing { $0.antialiased = isAntialiased } }
    public func allowedDynamicRange(_ range: DynamicRange?) -> Image { changing { $0.dynamicRange = range } }
    public func symbolRenderingMode(_ mode: SymbolRenderingMode?) -> Image { changing { $0.symbolMode = mode } }
    public func symbolColorRenderingMode(_ mode: SymbolColorRenderingMode?) -> Image {
        changing { $0.colorMode = mode }
    }
    public func symbolVariableValueMode(_ mode: SymbolVariableValueMode?) -> Image {
        changing { $0.variableMode = mode }
    }

    func resolved(_ environment: EnvironmentValues) -> UIImage? {
        let picture = provider.picture
        let original: UIImage?
        let isSymbol: Bool
        switch picture.source {
        case let .asset(name, bundle):
            original = UIImage(named: name, in: bundle, compatibleWith: environment.traits)
            isSymbol = false
        case let .uiImage(image):
            original = image
            isSymbol = image.isSymbolImage
        case let .drawn(picture):
            original = picture.image(environment)
            isSymbol = false
        case let .symbol(name):
            original = symbol(name, picture, environment)
            isSymbol = true
        }
        guard var image = original else { return nil }

        let mode = picture.symbolMode ?? environment.symbolRenderingMode
        if picture.rendering == .template
            || (picture.rendering == nil
                && (image.renderingMode == .alwaysTemplate
                    || (isSymbol && mode != .multicolor && mode != .palette)))
        {
            let tint = environment.textSettings.color?.provider.uiColor(environment) ?? UIColor.label
            image = image.withTintColor(tint.resolvedColor(with: environment.traits), renderingMode: .alwaysOriginal)
        } else if picture.rendering == .original {
            image = image.withRenderingMode(.alwaysOriginal)
        }
        if let resize = picture.resize {
            let insets = picture.insets
            let rtl = environment.layoutDirection == .rightToLeft
            image = image.resizableImage(
                withCapInsets: UIEdgeInsets(
                    top: insets.top, left: rtl ? insets.trailing : insets.leading,
                    bottom: insets.bottom, right: rtl ? insets.leading : insets.trailing
                ), resizingMode: resize == .tile ? .tile : .stretch)
        }
        return image
    }

    private func symbol(_ name: String, _ picture: Picture, _ environment: EnvironmentValues) -> UIImage? {
        let font = TextRunStyle(environment).attributes(environment)[.font] as? UIFont ?? UIFont.systemFont(ofSize: 17)
        let scale: UIImage.SymbolScale
        switch environment.imageScale {
        case .small: scale = .small
        case .medium: scale = .medium
        case .large: scale = .large
        }
        let fontWeight = (environment.textSettings.weight ?? environment.font?.provider.choice.weight ?? .regular)
        let weights: [Font.Weight] = [.ultraLight, .thin, .light, .regular, .medium, .semibold, .bold, .heavy, .black]
        let position = weights.firstIndex(of: fontWeight) ?? 3
        let weight = UIImage.SymbolWeight(rawValue: position + 1) ?? .regular
        var configuration = UIImage.SymbolConfiguration(pointSize: font.pointSize, weight: weight, scale: scale)
        let mode = picture.symbolMode ?? environment.symbolRenderingMode
        if let palette = picture.palette, !palette.isEmpty,
            UIImage.SymbolConfiguration.responds(to: NSSelectorFromString("configurationWithPaletteColors:"))
        {
            configuration = configuration.applying(
                UIImage.SymbolConfiguration(
                    paletteColors: palette.map { $0.provider.uiColor(environment) }))
        } else if mode == .multicolor,
            UIImage.SymbolConfiguration.responds(to: NSSelectorFromString("configurationPreferringMulticolor"))
        {
            let selector = NSSelectorFromString("configurationPreferringMulticolor")
            if let colors = UIImage.SymbolConfiguration.perform(selector)?.takeUnretainedValue()
                as? UIImage.SymbolConfiguration
            {
                configuration = configuration.applying(colors)
            }
        } else if mode == .hierarchical,
            UIImage.SymbolConfiguration.responds(to: NSSelectorFromString("configurationWithHierarchicalColor:"))
        {
            let color = environment.textSettings.color?.provider.uiColor(environment) ?? UIColor.label
            configuration = configuration.applying(UIImage.SymbolConfiguration(hierarchicalColor: color))
        }
        let styled = environment.symbolVariants.applying(to: name)
        if let variable = picture.variable,
            UIImage.responds(to: NSSelectorFromString("systemImageNamed:variableValue:configuration:"))
        {
            let value = min(max(variable, 0), 1)
            if let image = UIImage(__systemName: styled, variableValue: value, with: configuration) {
                return image
            }
        }
        return UIImage(systemName: styled, withConfiguration: configuration)
            ?? UIImage(systemName: name, withConfiguration: configuration)
    }
}

private final class PictureView: UIView {
    var picture: UIImage?
    var interpolation = Image.Interpolation.medium
    var antialiased = true
    var redacted = false
    var effect: PictureEffect? {
        didSet {
            guard effect != oldValue else { return }
            layer.removeAnimation(forKey: "symbol effect")
            effect?.apply(to: layer)
        }
    }

    override func draw(_ rect: CGRect) {
        guard let context = UIGraphicsGetCurrentContext() else { return }
        if redacted {
            UIColor.label.withAlphaComponent(0.2).setFill()
            UIBezierPath(roundedRect: bounds, cornerRadius: 3).fill()
            return
        }
        context.saveGState()
        defer { context.restoreGState() }
        switch interpolation {
        case .none: context.interpolationQuality = .none
        case .low: context.interpolationQuality = .low
        case .medium: context.interpolationQuality = .medium
        case .high: context.interpolationQuality = .high
        }
        context.setShouldAntialias(antialiased)
        picture?.draw(in: bounds)
    }
}

extension Image: View {
    public typealias Body = Never

    nonisolated public static func _makeView(view: _GraphValue<Image>, inputs: _ViewInputs) -> _ViewOutputs {
        onMain {
            let value = view.value
            let environment = inputs.environment
            let picture = value.provider.picture
            let resolved = value.resolved(environment)
            let natural = resolved?.size ?? .zero
            let surface = inputs.node.kept["picture surface"] as? PictureView ?? PictureView()
            inputs.node.kept["picture surface"] = surface
            surface.picture = resolved
            surface.effect = resolved?.isSymbolImage == true ? environment.pictureEffect : nil
            surface.interpolation = picture.interpolation
            surface.antialiased = picture.antialiased
            surface.redacted = environment.redactionReasons.contains(.placeholder)
            surface.isOpaque = false
            surface.contentMode = .redraw
            surface.isUserInteractionEnabled = false
            surface.isAccessibilityElement = picture.label != nil
            surface.accessibilityLabel = picture.label?._resolveText(in: environment)
            surface.setNeedsDisplay()
            var item = Item.showing(surface, inputs) { offer in
                guard picture.resize != nil else { return natural }
                return offer.replacingUnspecifiedDimensions(by: natural)
            }
            if let image = resolved,
                image.responds(to: NSSelectorFromString("hasBaseline")),
                (image.value(forKey: "hasBaseline") as? NSNumber)?.boolValue == true
            {
                let baseline = (image.value(forKey: "baselineOffsetFromBottom") as? NSNumber)?.doubleValue ?? 0
                item.guide = { key, size in
                    guard
                        key == VerticalAlignment.firstTextBaseline.key
                            || key == VerticalAlignment.lastTextBaseline.key
                    else { return nil }
                    return size.height - CGFloat(baseline)
                }
            }
            let made = item
            return _ViewOutputs(items: { [made] })
        }
    }

    nonisolated public static func _viewListCount(inputs: _ViewListCountInputs) -> Int? { 1 }
}

let inlinePictureAttribute = NSAttributedString.Key("SwiftUIInlinePicture")

private final class InlinePicture: AnyTextStorage {
    let image: Image
    init(_ image: Image) { self.image = image }
    override func matches(_ other: AnyTextStorage) -> Bool { image == (other as? InlinePicture)?.image }
    override func runs(_ environment: EnvironmentValues, _ style: TextRunStyle, _ now: Date) -> NSAttributedString {
        var environment = environment
        environment.font = style.font
        environment.textSettings = style.settings
        guard let picture = image.resolved(environment) else { return NSAttributedString(string: "") }
        return inlinePicture(picture, attributes: style.attributes(environment))
    }
}

private func inlinePicture(_ picture: UIImage, attributes source: [NSAttributedString.Key: Any]) -> NSAttributedString {
    let pointer = Unmanaged.passRetained(picture).toOpaque()
    var callbacks = CTRunDelegateCallbacks(
        version: kCTRunDelegateVersion1,
        dealloc: { Unmanaged<UIImage>.fromOpaque($0).release() },
        getAscent: {
            let image = Unmanaged<UIImage>.fromOpaque($0).takeUnretainedValue()
            return max(0, image.size.height - inlinePictureDescent(image))
        },
        getDescent: { inlinePictureDescent(Unmanaged<UIImage>.fromOpaque($0).takeUnretainedValue()) },
        getWidth: { Unmanaged<UIImage>.fromOpaque($0).takeUnretainedValue().size.width })
    guard let delegate = CTRunDelegateCreate(&callbacks, pointer) else {
        Unmanaged<UIImage>.fromOpaque(pointer).release()
        return NSAttributedString(string: "")
    }
    var attributes = source
    attributes[inlinePictureAttribute] = picture
    attributes[NSAttributedString.Key(kCTRunDelegateAttributeName as String)] = delegate
    return NSAttributedString(string: "\u{FFFC}", attributes: attributes)
}

func inlinePictureDescent(_ image: UIImage) -> CGFloat {
    let selector = NSSelectorFromString("baselineOffsetFromBottom")
    guard image.responds(to: selector) else { return 0 }
    let value = (image.value(forKey: "baselineOffsetFromBottom") as? NSNumber)?.doubleValue ?? 0
    return max(0, CGFloat(value))
}

extension Text {
    public init(_ image: Image) { self.init(storage: InlinePicture(image)) }
}

extension LocalizedStringKey.StringInterpolation {
    public mutating func appendInterpolation(_ image: Image) { appendInterpolation(Text(image)) }
}

extension Image {
    public struct Resolved: View {
        let image: Image
        public typealias Body = Never

        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            make(view.value.image, "resolved image", inputs)
        }
    }
}
