// Smaller newer calls of files, saved objects, web requests, bundles, ranges, text encodings and errors.
//
// Used by: programs and the other files of this library. Uses: the Objective-C calls with the same meaning.
// Main parts, in order: `FileHandle`, `NSCoder`, `URLRequest`, `URLResourceValues`, `URLResource`, `Bundle`, ranges,
// encodings, errors, places.

internal import _FoundationICU

extension FileHandle {
    /// The rest of the file, or nothing at its end.
    public func readToEnd() throws -> Data? {
        let data = try __readDataToEndOfFileAndReturnError()
        return data.isEmpty ? nil : data
    }

    /// Up to `count` bytes, or nothing at the end of the file.
    public func read(upToCount count: Int) throws -> Data? {
        let data = try __readDataUp(toLength: count)
        return data.isEmpty ? nil : data
    }

    /// The current place in the file.
    public func offset() throws -> UInt64 {
        var place: UInt64 = 0
        try __getOffset(&place)
        return place
    }

    @discardableResult
    public func seekToEnd() throws -> UInt64 {
        var place: UInt64 = 0
        try __seekToEndReturningOffset(&place)
        return place
    }

    public func write<T>(contentsOf data: T) throws where T : DataProtocol {
        for region in data.regions {
            let bytes = region.withUnsafeBytes { Data($0) }
            try __write(bytes, error: ())
        }
    }
}

extension NSCoder {
    @nonobjc public func decodeArrayOfObjects<DecodedObject>(
        ofClass cls: DecodedObject.Type, forKey key: String
    ) -> [DecodedObject]? where DecodedObject : NSObject, DecodedObject : NSSecureCoding {
        __decodeArrayOfObjects(of: cls, forKey: key) as? [DecodedObject]
    }

    @nonobjc public func decodeArrayOfObjects(ofClasses classes: [AnyClass], forKey key: String) -> [Any]? {
        __decodeArrayOfObjects(ofClasses: Self.set(classes), forKey: key)
    }

    @nonobjc public func decodeDictionary<DecodedKey, DecodedObject>(
        withKeyClass keyClass: DecodedKey.Type, objectClass: DecodedObject.Type, forKey key: String
    ) -> [DecodedKey : DecodedObject]?
    where DecodedKey : NSObject, DecodedKey : NSCopying, DecodedKey : NSSecureCoding, DecodedObject : NSObject,
    DecodedObject : NSSecureCoding {
        __decodeDictionary(withKeysOf: keyClass, objectsOf: objectClass, forKey: key) as? [DecodedKey : DecodedObject]
    }

    @nonobjc public func decodeDictionary(
        withKeysOfClasses keyClasses: [AnyClass], objectsOfClasses classes: [AnyClass], forKey key: String
    ) -> [AnyHashable : Any]? {
        __decodeDictionary(withKeysOfClasses: Self.set(keyClasses), objectsOfClasses: Self.set(classes), forKey: key)
    }

    private static func set(_ classes: [AnyClass]) -> Set<AnyHashable> { NSSet(array: classes) as! Set<AnyHashable> }
}

extension URLRequest {
    public var assumesHTTP3Capable: Bool {
        get { _handle.map { $0.assumesHTTP3Capable } }
        set { _applyMutation { $0.assumesHTTP3Capable = newValue } }
    }

    /// Who asked: the program itself, or a person who followed a link.
    public var attribution: NSURLRequest.Attribution {
        get { _handle.map { $0.attribution } }
        set { _applyMutation { $0.attribution = newValue } }
    }

    public var requiresDNSSECValidation: Bool {
        get { _handle.map { $0.requiresDNSSECValidation } }
        set { _applyMutation { $0.requiresDNSSECValidation = newValue } }
    }

    public var allowsPersistentDNS: Bool {
        get { _handle.map { $0.allowsPersistentDNS } }
        set { _applyMutation { $0.allowsPersistentDNS = newValue } }
    }

    public var allowsUltraConstrainedNetworkAccess: Bool {
        get { _handle.map { $0.allowsUltraConstrainedNetworkAccess } }
        set { _applyMutation { $0.allowsUltraConstrainedNetworkAccess = newValue } }
    }

    public var cookiePartitionIdentifier: String? {
        get { _handle.map { $0.cookiePartitionIdentifier } }
        set { _applyMutation { $0.cookiePartitionIdentifier = newValue } }
    }
}

extension URLResourceValues {
    private func value<Value>(_ key: URLResourceKey) -> Value? { allValues[key] as? Value }

    public var directoryEntryCount: Int? { value(.directoryEntryCountKey) }
    public var fileContentIdentifier: Int64? { (value(.fileContentIdentifierKey) as NSNumber?)?.int64Value }
    public var fileIdentifier: UInt64? { (value(.fileIdentifierKey) as NSNumber?)?.uint64Value }
    public var isPurgeable: Bool? { value(.isPurgeableKey) }
    public var isSparse: Bool? { value(.isSparseKey) }
    public var mayHaveExtendedAttributes: Bool? { value(.mayHaveExtendedAttributesKey) }
    public var mayShareFileContent: Bool? { value(.mayShareFileContentKey) }
    public var volumeMountFromLocation: String? { value(.volumeMountFromLocationKey) }
    public var volumeSubtype: Int? { value(.volumeSubtypeKey) }
    public var volumeTypeName: String? { value(.volumeTypeNameKey) }
    public var ubiquitousItemIsExcludedFromSync: Bool? {
        get { value(.ubiquitousItemIsExcludedFromSyncKey) }
        set { _set(.ubiquitousItemIsExcludedFromSyncKey, newValue: newValue) }
    }
    public var ubiquitousItemIsSyncPaused: Bool? { value(.ubiquitousItemIsSyncPausedKey) }
    public var ubiquitousItemSupportedSyncControls: NSFileManagerSupportedSyncControls? {
        (value(.ubiquitousItemSupportedSyncControlsKey) as NSNumber?).map { .init(rawValue: $0.uintValue) }
    }
}

/// A file inside a bundle, found when it is needed, in the best language for a place.
public struct URLResource : Hashable, Codable, Sendable {
    public let bundle: Bundle
    public let name: String
    public let subdirectory: String?
    public var locale: Locale

    public init(name: String, subdirectory: String? = nil, locale: Locale = .current, bundle: Bundle = .main) {
        self.name = name
        self.subdirectory = subdirectory
        self.locale = locale
        self.bundle = bundle
    }

    private enum CodingKeys : CodingKey {
        case bundlePath
        case name
        case subdirectory
        case locale
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(bundle.bundlePath, forKey: .bundlePath)
        try container.encode(name, forKey: .name)
        try container.encodeIfPresent(subdirectory, forKey: .subdirectory)
        try container.encode(locale, forKey: .locale)
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let path = try container.decode(String.self, forKey: .bundlePath)
        guard let bundle = Bundle(path: path) else {
            throw DecodingError.dataCorruptedError(
                forKey: .bundlePath, in: container, debugDescription: "No bundle at \(path)"
            )
        }
        self.bundle = bundle
        name = try container.decode(String.self, forKey: .name)
        subdirectory = try container.decodeIfPresent(String.self, forKey: .subdirectory)
        locale = try container.decode(Locale.self, forKey: .locale)
    }
}

extension URL {
    /// The place of a bundle's file, or nothing when it isn't there.
    public init?(resource: URLResource) {
        let language = Bundle.preferredLocalizations(
            from: resource.bundle.localizations, forPreferences: [resource.locale.identifier]
        ).first
        let found = language.flatMap {
            resource.bundle.url(
                forResource: resource.name, withExtension: nil, subdirectory: resource.subdirectory, localization: $0
            )
        }
        guard let place = found ?? resource.bundle.url(
            forResource: resource.name, withExtension: nil, subdirectory: resource.subdirectory
        )
        else { return nil }
        self = place
    }
}

extension Bundle {
    /// The text for a key in the best of some languages.
    public func localizedString(
        forKey key: String, value: String?, table tableName: String?, localizations: [Locale.Language]
    ) -> String {
        for name in Bundle.preferredLocalizations(
            from: self.localizations, forPreferences: localizations.map(\.maximalIdentifier)
        ) {
            guard let path = path(forResource: name, ofType: "lproj"), let inner = Bundle(path: path) else { continue }
            let text = inner.localizedString(forKey: key, value: "\u{0}", table: tableName)
            if text != "\u{0}" { return text }
        }
        return localizedString(forKey: key, value: value, table: tableName)
    }
}

extension IndexSet {
    /// The same numbers as a set of ranges, or nothing when some are below zero.
    public init?(integersIn indices: RangeSet<Int>) {
        self.init()
        for range in indices.ranges {
            guard range.lowerBound >= 0 else { return nil }
            insert(integersIn: range)
        }
    }
}

extension RangeSet where Bound == Int {
    public init(_ indexSet: IndexSet) { self.init(indexSet.rangeView.map { $0 }) }
}

extension String.Encoding {
    /// The public name of the encoding, like `utf-8`.
    public var ianaName: String? {
        let number = CFStringConvertNSStringEncodingToEncoding(rawValue)
        return number == kCFStringEncodingInvalidId ? nil : CFStringConvertEncodingToIANACharSetName(number) as String?
    }

    public init?(ianaName charsetName: String) {
        let number = CFStringConvertIANACharSetNameToEncoding(charsetName as CFString)
        guard number != kCFStringEncodingInvalidId else { return nil }
        self.init(rawValue: CFStringConvertEncodingToNSStringEncoding(number))
    }
}

extension CocoaError {
    /// The errors behind this one.
    public var underlyingErrors: [any Error] {
        var found: [any Error] = []
        if let one = userInfo[NSUnderlyingErrorKey] as? any Error { found.append(one) }
        if let more = userInfo[NSMultipleUnderlyingErrorsKey] as? [any Error] { found += more }
        return found
    }
}

extension Locale {
    public init(languageComponents: Locale.Language.Components) { self.init(identifier: languageComponents.identifier) }
}

// Saved as its number.
extension ComparisonResult : Codable {}
