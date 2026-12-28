// The choices a parameter of one kind can be declared with: control styles, ranges, typing options and sizes.
//
// Used by the parameter initialisers and by apps that read them back from `$parameter`.
// Uses `intent_parameter.swift`'s record of what was declared.
//
// Main parts, in order: numbers, dates and durations, texts, yes and no, and sizes of lists.

import Foundation

extension IntentParameter {
    public typealias InclusiveRange<Bound> = (lowerBound: Bound, upperBound: Bound) where Bound: Comparable
}

extension String {
    public struct IntentInputOptions {
        public enum KeyboardType {
            case `default`
            case asciiCapable
            case numbersAndPunctuation
            case URL
            case numberPad
            case phonePad
            case namePhonePad
            case emailAddress
            case decimalPad
            case twitter
            case webSearch
            case asciiCapableNumberPad
        }

        public enum CapitalizationType {
            case none
            case words
            case sentences
            case allCharacters
        }

        public var keyboardType: String.IntentInputOptions.KeyboardType
        public var capitalizationType: String.IntentInputOptions.CapitalizationType
        public var multiline: Bool
        public var autocorrect: Bool
        public var smartQuotes: Bool
        public var smartDashes: Bool

        public init(
            keyboardType: _const String.IntentInputOptions.KeyboardType = .asciiCapable,
            capitalizationType: _const String.IntentInputOptions.CapitalizationType = .sentences,
            multiline: _const Bool = false, autocorrect: _const Bool = true, smartQuotes: _const Bool = true,
            smartDashes: _const Bool = true
        ) {
            self.keyboardType = keyboardType
            self.capitalizationType = capitalizationType
            self.multiline = multiline
            self.autocorrect = autocorrect
            self.smartQuotes = smartQuotes
            self.smartDashes = smartDashes
        }
    }
}

extension Bool {
    public struct IntentDisplayName {
        public let `true`: LocalizedStringResource
        public let `false`: LocalizedStringResource

        public init(true: LocalizedStringResource, false: LocalizedStringResource) {
            self.`true` = `true`
            self.`false` = `false`
        }
    }
}

public enum IntentWidgetFamily: _IntentValue, Sendable {
    case systemSmall
    case systemMedium
    case systemLarge
    case systemExtraLarge
    case systemExtraLargePortrait
    case accessoryCorner
    case accessoryCircular
    case accessoryRectangular
    case accessoryInline

    public typealias ValueType = IntentWidgetFamily
    public typealias UnwrappedType = IntentWidgetFamily
    public typealias Specification = EmptyResolverSpecification<IntentWidgetFamily>

    public static var defaultResolverSpecification = EmptyResolverSpecification<IntentWidgetFamily>()
}

public struct IntentCollectionSize: ExpressibleByIntegerLiteral, Equatable {
    let smallest: Int
    let largest: Int

    public init(min: _const Int, max: _const Int) {
        smallest = min
        largest = max
    }

    public init(exactly: _const Int) {
        smallest = exactly
        largest = exactly
    }

    public init(integerLiteral value: Int) {
        smallest = value
        largest = value
    }

    public static func == (a: IntentCollectionSize, b: IntentCollectionSize) -> Bool {
        a.smallest == b.smallest && a.largest == b.largest
    }
}
