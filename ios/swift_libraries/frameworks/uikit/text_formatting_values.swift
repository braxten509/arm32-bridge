// Describes the formatting of chosen text and the changes a formatting panel asks for.
//
// Used by text editors that show the system's formatting panel.
// Uses the panel's Objective-C names for alignments, lists, and highlights.
//
// Main parts, in order: own styles, changes, the description of chosen text, and small makers.

import Foundation
import ObjectiveC

extension UITextFormattingViewController {
    public struct FormattingStyle: Equatable {
        public let styleKey: String
        public let title: LocalizedStringResource
        public let attributes: AttributeContainer

        public init(styleKey: String, title: LocalizedStringResource, attributes: AttributeContainer) {
            self.styleKey = styleKey
            self.title = title
            self.attributes = attributes
        }

        public init(styleKey: String, title: LocalizedStringResource, attributes: [NSAttributedString.Key: Any]) {
            let sample = NSAttributedString(string: " ", attributes: attributes)
            self.init(
                styleKey: styleKey, title: title,
                attributes: AttributedString(sample).runs.first?.attributes ?? AttributeContainer())
        }

        public static func == (a: FormattingStyle, b: FormattingStyle) -> Bool {
            a.styleKey == b.styleKey && a.title.key == b.title.key && a.attributes == b.attributes
        }
    }

    public enum ChangeValue {
        case undefined
        case bold(Bool)
        case italic(Bool)
        case underline(Bool)
        case strikethrough(Bool)
        case font(UIFont)
        case fontSize(Double)
        case increaseFontSize
        case decreaseFontSize
        case textColor(UIColor)
        case textList(UITextFormattingViewController.TextList?)
        case textAlignment(UITextFormattingViewController.TextAlignment)
        case lineHeightPointSize(Double)
        case increaseIndentation
        case decreaseIndentation
        case highlight(UITextFormattingViewController.Highlight?)
        case formattingStyle(String)
    }

    public struct FormattingDescriptor {
        public var fonts: [UIFont]
        public var textColors: [UIColor]
        public var lineHeight: Double?
        public var underlinePresent: Bool
        public var strikethroughPresent: Bool
        public var textAlignments: Set<UITextFormattingViewController.TextAlignment>
        public var textLists: Set<UITextFormattingViewController.TextList>
        public var highlights: Set<UITextFormattingViewController.Highlight>
        public var formattingStyleKey: String?

        public init() {
            fonts = []
            textColors = []
            lineHeight = nil
            underlinePresent = false
            strikethroughPresent = false
            textAlignments = []
            textLists = []
            highlights = []
            formattingStyleKey = nil
        }

        private mutating func add(_ attributes: [NSAttributedString.Key: Any]) {
            if let font = attributes[.font] as? UIFont, !fonts.contains(font) { fonts.append(font) }
            if let color = attributes[.foregroundColor] as? UIColor, !textColors.contains(color) {
                textColors.append(color)
            }
            if (attributes[.underlineStyle] as? Int ?? 0) != 0 { underlinePresent = true }
            if (attributes[.strikethroughStyle] as? Int ?? 0) != 0 { strikethroughPresent = true }
            guard let paragraph = attributes[.paragraphStyle] as? NSParagraphStyle else { return }
            if paragraph.minimumLineHeight > 0 { lineHeight = Double(paragraph.minimumLineHeight) }
            textAlignments.insert(UITextFormattingViewController.TextAlignment(nsTextAlignment: paragraph.alignment))
            for list in paragraph.textLists {
                switch list.markerFormat {
                case .disc: textLists.insert(.disc)
                case .decimal: textLists.insert(.decimal)
                case .hyphen: textLists.insert(.hyphen)
                default: textLists.insert(.other)
                }
            }
        }

        public init(string: NSAttributedString, range: NSRange) {
            self.init()
            if range.length == 0 {
                if string.length > 0 {
                    add(string.attributes(at: min(range.location, string.length - 1), effectiveRange: nil))
                }
                return
            }
            string.enumerateAttributes(in: range, options: []) { attributes, _, _ in add(attributes) }
        }

        public init(attributes: [NSAttributedString.Key: Any]) {
            self.init()
            add(attributes)
        }

        public init(string: some AttributedStringProtocol) {
            var copy = AttributedString()
            copy.append(string)
            let whole = NSAttributedString(copy)
            self.init(string: whole, range: NSRange(location: 0, length: whole.length))
        }

        public init(attributes: AttributeContainer) {
            self.init(string: AttributedString(" ", attributes: attributes))
        }
    }
}

extension UITextFormattingViewController.TextAlignment {
    public init(nsTextAlignment: NSTextAlignment) {
        switch nsTextAlignment {
        case .left: self = .left
        case .center: self = .center
        case .right: self = .right
        case .justified: self = .justified
        default: self = .natural
        }
    }

    public var nsTextAlignment: NSTextAlignment {
        switch self {
        case .left: return .left
        case .center: return .center
        case .right: return .right
        case .justified: return .justified
        default: return .natural
        }
    }
}

extension UITextFormattingViewController.Component {
    public static func component(
        _ componentKey: UITextFormattingViewController.ComponentKey,
        _ preferredSize: UITextFormattingViewController.ComponentSize
    ) -> UITextFormattingViewController.Component {
        UITextFormattingViewController.Component(componentKey: componentKey, preferredSize: preferredSize)
    }
}

extension UITextFormattingViewController.ComponentGroup {
    public static func group(
        _ components: [UITextFormattingViewController.Component]
    ) -> UITextFormattingViewController.ComponentGroup {
        UITextFormattingViewController.ComponentGroup(components: components)
    }
}

private final class StyleList {
    let styles: [UITextFormattingViewController.FormattingStyle]
    init(_ styles: [UITextFormattingViewController.FormattingStyle]) { self.styles = styles }
}

private var stylesKey: UInt8 = 0

extension UITextFormattingViewController.Configuration {
    public var formattingStyles: [UITextFormattingViewController.FormattingStyle]? {
        get { (objc_getAssociatedObject(self, &stylesKey) as? StyleList)?.styles }
        set {
            objc_setAssociatedObject(
                self, &stylesKey, newValue.map { StyleList($0) }, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        }
    }
}
