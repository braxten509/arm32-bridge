// Describes how numbers and text appear in log messages.
//
// Used by log interpolation.
// Uses Swift values to keep formatting separate from delayed log values.
//
// Main parts, in order: privacy, alignment, integer formats, and floating-point formats.

@frozen public struct OSLogPrivacy {
    @usableFromInline enum PrivacyOption: Hashable {
        case `private`, `public`, sensitive, auto
    }

    public enum Mask: Hashable {
        case hash, none, _mailName, _mailAddress, _mailSubject, _mailSummary
        case _mailAccount, _mailbox, _mailboxPath, _mailAttachmentFileName
    }

    public enum _MailMask: Hashable {
        case name, address, subject, summary, account, mailbox, mailboxPath, attachmentFileName
    }

    // Apple's library has this name although its interface does not list it.
    public static func mail(_ kind: _MailMask) -> Self {
        let mask: Mask
        switch kind {
        case .name: mask = ._mailName
        case .address: mask = ._mailAddress
        case .subject: mask = ._mailSubject
        case .summary: mask = ._mailSummary
        case .account: mask = ._mailAccount
        case .mailbox: mask = ._mailbox
        case .mailboxPath: mask = ._mailboxPath
        case .attachmentFileName: mask = ._mailAttachmentFileName
        }
        return Self(privacy: .private, mask: mask)
    }

    @usableFromInline var privacy: PrivacyOption
    @usableFromInline var mask: Mask

    @usableFromInline init(privacy: PrivacyOption, mask: Mask) {
        self.privacy = privacy
        self.mask = mask
    }
    public static var `public`: Self { Self(privacy: .public, mask: .none) }
    public static var `private`: Self { Self(privacy: .private, mask: .none) }
    public static var sensitive: Self { Self(privacy: .sensitive, mask: .none) }
    public static var auto: Self { Self(privacy: .auto, mask: .none) }
    public static func `private`(mask: Mask) -> Self { Self(privacy: .private, mask: mask) }
    public static func sensitive(mask: Mask) -> Self { Self(privacy: .sensitive, mask: mask) }
    public static func auto(mask: Mask) -> Self { Self(privacy: .auto, mask: mask) }

    @usableFromInline var argumentFlag: UInt8 {
        switch privacy {
        case .private: return 1
        case .public: return 2
        case .sensitive: return 5
        case .auto: return 0
        }
    }

    @usableFromInline var isAtleastPrivate: Bool { privacy == .private || privacy == .sensitive }
    @usableFromInline var needsPrivacySpecifier: Bool { privacy != .auto || mask == .hash }
    @usableFromInline var hasMask: Bool { mask != .none }
    @usableFromInline var maskValue: UInt64 {
        var result: UInt64 = 0
        for (offset, byte) in maskSpecifier.utf8.enumerated() {
            result |= UInt64(byte) << (8 * offset)
        }
        return result
    }

    @usableFromInline var maskSpecifier: String {
        switch mask {
        case ._mailName: return "mailname"
        case ._mailAddress: return "mailaddr"
        case ._mailSubject: return "mailsubj"
        case ._mailSummary: return "mailsumm"
        case ._mailAccount: return "mailacco"
        case ._mailbox: return "mailbox"
        case ._mailboxPath: return "mailmbup"
        case ._mailAttachmentFileName: return "mailatta"
        case .none, .hash: return "hash"
        }
    }

    @usableFromInline var privacySpecifier: String? {
        let spelling: String
        switch privacy {
        case .private: spelling = "private"
        case .public: spelling = "public"
        case .sensitive: spelling = "sensitive"
        case .auto: return nil
        }
        return hasMask ? spelling + ",mask." + maskSpecifier : spelling
    }
}

@usableFromInline enum OSLogCollectionBound: Hashable { case start, end }

@frozen public struct OSLogStringAlignment {
    @usableFromInline var minimumColumnWidth: (() -> Int)?
    @usableFromInline var anchor: OSLogCollectionBound

    @usableFromInline init(minimumColumnWidth: (() -> Int)? = nil, anchor: OSLogCollectionBound = .end) {
        self.minimumColumnWidth = minimumColumnWidth
        self.anchor = anchor
    }

    public static var none: Self { Self() }

    public static func right(columns: @autoclosure @escaping () -> Int) -> Self {
        Self(minimumColumnWidth: columns, anchor: .end)
    }

    public static func left(columns: @autoclosure @escaping () -> Int) -> Self {
        Self(minimumColumnWidth: columns, anchor: .start)
    }

    var modifier: String {
        guard minimumColumnWidth != nil else { return "" }
        return anchor == .start ? "-*" : "*"
    }
}

@frozen public struct OSLogIntegerFormatting {
    @usableFromInline var radix: Int
    @usableFromInline var explicitPositiveSign: Bool
    @usableFromInline var includePrefix: Bool
    @usableFromInline var uppercase: Bool
    @usableFromInline var minDigits: (() -> Int)?

    @usableFromInline init(
        radix: Int = 10, explicitPositiveSign: Bool = false, includePrefix: Bool = false,
        uppercase: Bool = false, minDigits: (() -> Int)?
    ) {
        self.radix = radix
        self.explicitPositiveSign = explicitPositiveSign
        self.includePrefix = includePrefix
        self.uppercase = uppercase
        self.minDigits = minDigits
    }

    public static var decimal: Self { Self(radix: 10, minDigits: nil) }

    public static func decimal(
        explicitPositiveSign: Bool = false
    ) -> Self {
        Self(radix: 10, explicitPositiveSign: explicitPositiveSign,
             minDigits: nil)
    }

    public static func decimal(
        explicitPositiveSign: Bool = false,
        minDigits: @autoclosure @escaping () -> Int
    ) -> Self {
        Self(radix: 10, explicitPositiveSign: explicitPositiveSign,
             minDigits: minDigits)
    }

    public static var hex: Self { Self(radix: 16, minDigits: nil) }

    public static func hex(
        explicitPositiveSign: Bool = false, includePrefix: Bool = false, uppercase: Bool = false
    ) -> Self {
        Self(radix: 16, explicitPositiveSign: explicitPositiveSign, includePrefix: includePrefix, uppercase: uppercase,
             minDigits: nil)
    }

    public static func hex(
        explicitPositiveSign: Bool = false, includePrefix: Bool = false, uppercase: Bool = false,
        minDigits: @autoclosure @escaping () -> Int
    ) -> Self {
        Self(radix: 16, explicitPositiveSign: explicitPositiveSign, includePrefix: includePrefix, uppercase: uppercase,
             minDigits: minDigits)
    }

    public static var octal: Self { Self(radix: 8, minDigits: nil) }

    public static func octal(
        explicitPositiveSign: Bool = false, includePrefix: Bool = false, uppercase: Bool = false
    ) -> Self {
        Self(radix: 8, explicitPositiveSign: explicitPositiveSign, includePrefix: includePrefix, uppercase: uppercase,
             minDigits: nil)
    }

    public static func octal(
        explicitPositiveSign: Bool = false, includePrefix: Bool = false, uppercase: Bool = false,
        minDigits: @autoclosure @escaping () -> Int
    ) -> Self {
        Self(radix: 8, explicitPositiveSign: explicitPositiveSign, includePrefix: includePrefix, uppercase: uppercase,
             minDigits: minDigits)
    }

    @usableFromInline var _prefix: String {
        guard includePrefix else { return "" }
        switch radix {
        case 2: return "0b"
        case 8: return "0o"
        case 16: return "0x"
        default: return ""
        }
    }

    @usableFromInline static func formatSpecifierLengthModifier<Number: FixedWidthInteger>(
        _ type: Number.Type
    ) -> String? {
        switch type {
        case is Int8.Type, is UInt8.Type: return "hh"
        case is Int16.Type, is UInt16.Type: return "h"
        case is Int32.Type, is UInt32.Type: return ""
        case is Int.Type, is UInt.Type: return "l"
        case is Int64.Type, is UInt64.Type: return "ll"
        default: return nil
        }
    }
}

@frozen public struct OSLogFloatFormatting {
    @usableFromInline var explicitPositiveSign: Bool
    @usableFromInline var uppercase: Bool
    @usableFromInline var precision: (() -> Int)?
    @usableFromInline enum Notation: Hashable { case hex, fixed, exponential, hybrid }
    @usableFromInline var notation: Notation

    @usableFromInline init(
        explicitPositiveSign: Bool = false, uppercase: Bool = false,
        precision: (() -> Int)?, notation: Notation
    ) {
        self.explicitPositiveSign = explicitPositiveSign
        self.uppercase = uppercase
        self.precision = precision
        self.notation = notation
    }

    public static var fixed: Self { Self(precision: nil, notation: .fixed) }

    public static func fixed(explicitPositiveSign: Bool = false, uppercase: Bool = false) -> Self {
        Self(explicitPositiveSign: explicitPositiveSign, uppercase: uppercase, precision: nil, notation: .fixed)
    }

    public static func fixed(
        precision: @autoclosure @escaping () -> Int, explicitPositiveSign: Bool = false, uppercase: Bool = false
    ) -> Self {
        Self(explicitPositiveSign: explicitPositiveSign, uppercase: uppercase,
             precision: precision, notation: .fixed)
    }

    public static var hex: Self { Self(precision: nil, notation: .hex) }

    public static func hex(explicitPositiveSign: Bool = false, uppercase: Bool = false) -> Self {
        Self(explicitPositiveSign: explicitPositiveSign, uppercase: uppercase, precision: nil, notation: .hex)
    }

    public static var exponential: Self { Self(precision: nil, notation: .exponential) }

    public static func exponential(explicitPositiveSign: Bool = false, uppercase: Bool = false) -> Self {
        Self(explicitPositiveSign: explicitPositiveSign, uppercase: uppercase, precision: nil, notation: .exponential)
    }

    public static func exponential(
        precision: @autoclosure @escaping () -> Int, explicitPositiveSign: Bool = false, uppercase: Bool = false
    ) -> Self {
        Self(explicitPositiveSign: explicitPositiveSign, uppercase: uppercase,
             precision: precision, notation: .exponential)
    }

    public static var hybrid: Self { Self(precision: nil, notation: .hybrid) }

    public static func hybrid(explicitPositiveSign: Bool = false, uppercase: Bool = false) -> Self {
        Self(explicitPositiveSign: explicitPositiveSign, uppercase: uppercase, precision: nil, notation: .hybrid)
    }

    public static func hybrid(
        precision: @autoclosure @escaping () -> Int, explicitPositiveSign: Bool = false, uppercase: Bool = false
    ) -> Self {
        Self(explicitPositiveSign: explicitPositiveSign, uppercase: uppercase,
             precision: precision, notation: .hybrid)
    }

    @usableFromInline static func _formatStringLengthModifier<Number: FloatingPoint>(
        _ type: Number.Type
    ) -> String? {
        type == Float.self || type == Double.self ? "" : nil
    }

    var conversion: String {
        switch notation {
        case .fixed: return uppercase ? "F" : "f"
        case .exponential: return uppercase ? "E" : "e"
        case .hybrid: return uppercase ? "G" : "g"
        case .hex: return uppercase ? "A" : "a"
        }
    }
}

func logTags(_ privacy: OSLogPrivacy, attributes: String) -> String {
    let tags = [attributes, privacy.privacySpecifier ?? ""].filter { !$0.isEmpty }.joined(separator: ",")
    return tags.isEmpty ? "" : "{" + tags + "}"
}
