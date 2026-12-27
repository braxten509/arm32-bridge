// Reads and writes the styles of caption text by Swift string positions and ranges.
//
// Used by games that author or show closed captions.
// Uses the caption's UTF-16 position methods, by their selectors.
//
// Main parts, in order: the selectors, reading a style, and changing styles.

@_exported import AVFoundation
import Foundation

@objc private protocol CaptionCalls: NSObjectProtocol {
    var text: String { get }
    @objc(textColorAtIndex:range:)
    func textColor(at index: Int, range: UnsafeMutablePointer<NSRange>) -> Unmanaged<CGColor>?
    @objc(backgroundColorAtIndex:range:)
    func backgroundColor(at index: Int, range: UnsafeMutablePointer<NSRange>) -> Unmanaged<CGColor>?
    @objc(fontWeightAtIndex:range:)
    func fontWeight(at index: Int, range: UnsafeMutablePointer<NSRange>) -> Int
    @objc(fontStyleAtIndex:range:)
    func fontStyle(at index: Int, range: UnsafeMutablePointer<NSRange>) -> Int
    @objc(decorationAtIndex:range:)
    func decoration(at index: Int, range: UnsafeMutablePointer<NSRange>) -> UInt
    @objc(textCombineAtIndex:range:)
    func textCombine(at index: Int, range: UnsafeMutablePointer<NSRange>) -> Int
    @objc(rubyAtIndex:range:)
    func ruby(at index: Int, range: UnsafeMutablePointer<NSRange>) -> AnyObject?
    @objc(setTextColor:inRange:)
    func setTextColor(_ color: CGColor, range: NSRange)
    @objc(setBackgroundColor:inRange:)
    func setBackgroundColor(_ color: CGColor, range: NSRange)
    @objc(setFontWeight:inRange:)
    func setFontWeight(_ weight: Int, range: NSRange)
    @objc(setFontStyle:inRange:)
    func setFontStyle(_ style: Int, range: NSRange)
    @objc(setDecoration:inRange:)
    func setDecoration(_ decoration: UInt, range: NSRange)
    @objc(setTextCombine:inRange:)
    func setTextCombine(_ combine: Int, range: NSRange)
    @objc(setRuby:inRange:)
    func setRuby(_ ruby: AnyObject, range: NSRange)
    @objc(removeTextColorInRange:)
    func removeTextColor(_ range: NSRange)
    @objc(removeBackgroundColorInRange:)
    func removeBackgroundColor(_ range: NSRange)
    @objc(removeFontWeightInRange:)
    func removeFontWeight(_ range: NSRange)
    @objc(removeFontStyleInRange:)
    func removeFontStyle(_ range: NSRange)
    @objc(removeDecorationInRange:)
    func removeDecoration(_ range: NSRange)
    @objc(removeTextCombineInRange:)
    func removeTextCombine(_ range: NSRange)
    @objc(removeRubyInRange:)
    func removeRuby(_ range: NSRange)
}

private func calls(_ object: AnyObject) -> any CaptionCalls {
    unsafeBitCast(object, to: (any CaptionCalls).self)
}

/// Asks for the style at a string position and turns the answer's span into string positions.
private func styled<Value>(
    _ caption: AnyObject, _ index: String.Index,
    _ read: (any CaptionCalls, Int, UnsafeMutablePointer<NSRange>) -> Value
) -> (Value, Range<String.Index>) {
    let text = calls(caption).text
    var span = NSRange(location: 0, length: 0)
    let value = read(calls(caption), index.utf16Offset(in: text), &span)
    return (value, Range(span, in: text) ?? index..<index)
}

extension AVCaption {
    @nonobjc public func textColor(at index: String.Index) -> (CGColor?, Range<String.Index>) {
        styled(self, index) { $0.textColor(at: $1, range: $2)?.takeUnretainedValue() }
    }

    @nonobjc public func backgroundColor(at index: String.Index) -> (CGColor?, Range<String.Index>) {
        styled(self, index) { $0.backgroundColor(at: $1, range: $2)?.takeUnretainedValue() }
    }

    @nonobjc public func fontWeight(at index: String.Index) -> (AVCaption.FontWeight, Range<String.Index>) {
        styled(self, index) { AVCaption.FontWeight(rawValue: $0.fontWeight(at: $1, range: $2))! }
    }

    @nonobjc public func fontStyle(at index: String.Index) -> (AVCaption.FontStyle, Range<String.Index>) {
        styled(self, index) { AVCaption.FontStyle(rawValue: $0.fontStyle(at: $1, range: $2))! }
    }

    @nonobjc public func decoration(at index: String.Index) -> (AVCaption.Decoration, Range<String.Index>) {
        styled(self, index) { AVCaption.Decoration(rawValue: $0.decoration(at: $1, range: $2)) }
    }

    @nonobjc public func textCombine(at index: String.Index) -> (AVCaption.TextCombine, Range<String.Index>) {
        styled(self, index) { AVCaption.TextCombine(rawValue: $0.textCombine(at: $1, range: $2))! }
    }

    @nonobjc public func ruby(at index: String.Index) -> (AVCaption.Ruby?, Range<String.Index>) {
        styled(self, index) { $0.ruby(at: $1, range: $2) as? AVCaption.Ruby }
    }
}

extension AVMutableCaption {
    @nonobjc public func setTextColor(_ textColor: CGColor, in range: NSRange) {
        calls(self).setTextColor(textColor, range: range)
    }

    @nonobjc public func setBackgroundColor(_ backgroundColor: CGColor, in range: NSRange) {
        calls(self).setBackgroundColor(backgroundColor, range: range)
    }

    @nonobjc public func setFontWeight(_ fontWeight: AVCaption.FontWeight, in range: NSRange) {
        calls(self).setFontWeight(fontWeight.rawValue, range: range)
    }

    @nonobjc public func setFontStyle(_ fontStyle: AVCaption.FontStyle, in range: NSRange) {
        calls(self).setFontStyle(fontStyle.rawValue, range: range)
    }

    @nonobjc public func setDecoration(_ decoration: AVCaption.Decoration, in range: NSRange) {
        calls(self).setDecoration(decoration.rawValue, range: range)
    }

    @nonobjc public func setTextCombine(_ textCombine: AVCaption.TextCombine, in range: NSRange) {
        calls(self).setTextCombine(textCombine.rawValue, range: range)
    }

    @nonobjc public func setRuby(_ rubyText: AVCaption.Ruby, in range: NSRange) {
        calls(self).setRuby(rubyText, range: range)
    }

    @nonobjc public func removeTextColor(in range: NSRange) { calls(self).removeTextColor(range) }
    @nonobjc public func removeBackgroundColor(in range: NSRange) { calls(self).removeBackgroundColor(range) }
    @nonobjc public func removeFontWeight(in range: NSRange) { calls(self).removeFontWeight(range) }
    @nonobjc public func removeFontStyle(in range: NSRange) { calls(self).removeFontStyle(range) }
    @nonobjc public func removeDecoration(in range: NSRange) { calls(self).removeDecoration(range) }
    @nonobjc public func removeTextCombine(in range: NSRange) { calls(self).removeTextCombine(range) }
    @nonobjc public func removeRuby(in range: NSRange) { calls(self).removeRuby(range) }
}
