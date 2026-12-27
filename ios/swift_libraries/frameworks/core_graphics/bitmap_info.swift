// Reads and combines the parts of a bitmap's description.
//
// Used by callers that describe the pixels of an image or context.
// Uses the masks and raw values of CoreGraphics' C enums.
//
// Main parts, in order: the four parts, the masks, descriptions, and set operations.

@_exported import CoreGraphics

extension CGBitmapInfo {
    @_alwaysEmitIntoClient public init(
        alpha: CGImageAlphaInfo = .none, component: CGImageComponentInfo = .integer,
        byteOrder: CGImageByteOrderInfo = .orderDefault, pixelFormat: CGImagePixelFormatInfo = .packed
    ) {
        self.init(rawValue: alpha.rawValue | component.rawValue | byteOrder.rawValue | pixelFormat.rawValue)
    }

    @_alwaysEmitIntoClient public init(
        alpha: CGImageAlphaInfo = .none, component: CGImageComponentInfo = .integer,
        byteOrder: CGImageByteOrderInfo = .orderDefault
    ) {
        self.init(rawValue: alpha.rawValue | component.rawValue | byteOrder.rawValue)
    }

    @_alwaysEmitIntoClient public var alpha: CGImageAlphaInfo {
        get { .init(rawValue: rawValue & CGBitmapInfo.__alphaInfoMask.rawValue)! }
        set { self = .init(rawValue: (rawValue & ~CGBitmapInfo.__alphaInfoMask.rawValue) | newValue.rawValue) }
    }

    @_alwaysEmitIntoClient public var component: CGImageComponentInfo {
        get { .init(rawValue: rawValue & CGBitmapInfo.__componentInfoMask.rawValue)! }
        set { self = .init(rawValue: (rawValue & ~CGBitmapInfo.__componentInfoMask.rawValue) | newValue.rawValue) }
    }

    @_alwaysEmitIntoClient public var byteOrder: CGImageByteOrderInfo {
        get { .init(rawValue: rawValue & CGBitmapInfo.__byteOrderInfoMask.rawValue)! }
        set { self = .init(rawValue: (rawValue & ~CGBitmapInfo.__byteOrderInfoMask.rawValue) | newValue.rawValue) }
    }

    @_alwaysEmitIntoClient public var pixelFormat: CGImagePixelFormatInfo {
        get { .init(rawValue: rawValue & CGBitmapInfo.__pixelFormatInfoMask.rawValue)! }
        set { self = .init(rawValue: (rawValue & ~CGBitmapInfo.__pixelFormatInfoMask.rawValue) | newValue.rawValue) }
    }

    @_alwaysEmitIntoClient public static var alphaInfoMask: CGBitmapInfo { CGBitmapInfo.__alphaInfoMask }
    @_alwaysEmitIntoClient public static var floatInfoMask: CGBitmapInfo { CGBitmapInfo.__componentInfoMask }
    @_alwaysEmitIntoClient public static var byteOrderMask: CGBitmapInfo { CGBitmapInfo.__byteOrderInfoMask }
}

extension CGBitmapInfo: @retroactive CustomDebugStringConvertible, @retroactive CustomReflectable {
    @_alwaysEmitIntoClient public var debugDescription: String {
        "CGBitmapInfo(alpha: .\(alpha), component: .\(component), byteOrder: .\(byteOrder), "
            + "pixelFormat: .\(pixelFormat))"
    }

    @_alwaysEmitIntoClient public var customMirror: Mirror {
        let children: KeyValuePairs<String, Any> = [
            "alpha": alpha, "component": component, "byteOrder": byteOrder, "pixelFormat": pixelFormat,
        ]
        return Mirror(self, children: children, displayStyle: .struct)
    }
}

extension CGBitmapInfo {
    @_disfavoredOverload @_alwaysEmitIntoClient public init(arrayLiteral: CGBitmapInfo...) {
        self.init()
        for element in arrayLiteral { insert(element) }
    }

    @_alwaysEmitIntoClient public init(_ sequence: some Sequence<CGBitmapInfo>) {
        self.init()
        for element in sequence { insert(element) }
    }

    @_alwaysEmitIntoClient public func union(_ other: CGBitmapInfo) -> CGBitmapInfo {
        CGBitmapInfo(rawValue: rawValue | other.rawValue)
    }

    @_alwaysEmitIntoClient public mutating func formUnion(_ other: CGBitmapInfo) {
        self = CGBitmapInfo(rawValue: rawValue | other.rawValue)
    }

    @_alwaysEmitIntoClient public func intersection(_ other: CGBitmapInfo) -> CGBitmapInfo {
        CGBitmapInfo(rawValue: rawValue & other.rawValue)
    }

    @_alwaysEmitIntoClient public mutating func formIntersection(_ other: CGBitmapInfo) {
        self = CGBitmapInfo(rawValue: rawValue & other.rawValue)
    }

    @_alwaysEmitIntoClient public func symmetricDifference(_ other: CGBitmapInfo) -> CGBitmapInfo {
        CGBitmapInfo(rawValue: rawValue ^ other.rawValue)
    }

    @_alwaysEmitIntoClient public mutating func formSymmetricDifference(_ other: CGBitmapInfo) {
        self = CGBitmapInfo(rawValue: rawValue ^ other.rawValue)
    }

    @_alwaysEmitIntoClient public func contains(_ member: CGBitmapInfo) -> Bool {
        rawValue & member.rawValue == member.rawValue
    }

    @discardableResult
    @_alwaysEmitIntoClient public mutating func insert(
        _ newMember: CGBitmapInfo
    ) -> (inserted: Bool, memberAfterInsert: CGBitmapInfo) {
        let oldMember = intersection(newMember)
        let shouldInsert = oldMember != newMember
        let result = (inserted: shouldInsert, memberAfterInsert: shouldInsert ? newMember : oldMember)
        if shouldInsert { formUnion(newMember) }
        return result
    }

    @discardableResult
    @_alwaysEmitIntoClient public mutating func remove(_ member: CGBitmapInfo) -> CGBitmapInfo? {
        let shared = intersection(member)
        guard !shared.isEmpty else { return nil }
        subtract(member)
        return shared
    }

    @discardableResult
    @_alwaysEmitIntoClient public mutating func update(with newMember: CGBitmapInfo) -> CGBitmapInfo? {
        let shared = intersection(newMember)
        formUnion(newMember)
        return shared.isEmpty ? nil : shared
    }

    @_alwaysEmitIntoClient public func subtracting(_ other: CGBitmapInfo) -> CGBitmapInfo {
        CGBitmapInfo(rawValue: rawValue & ~other.rawValue)
    }

    @_alwaysEmitIntoClient public func isSubset(of other: CGBitmapInfo) -> Bool {
        rawValue & other.rawValue == rawValue
    }

    @_alwaysEmitIntoClient public func isDisjoint(with other: CGBitmapInfo) -> Bool {
        rawValue & other.rawValue == 0
    }

    @_alwaysEmitIntoClient public func isSuperset(of other: CGBitmapInfo) -> Bool {
        rawValue & other.rawValue == other.rawValue
    }

    @_alwaysEmitIntoClient public var isEmpty: Bool { rawValue == 0 }

    @_alwaysEmitIntoClient public mutating func subtract(_ other: CGBitmapInfo) {
        self = CGBitmapInfo(rawValue: rawValue & ~other.rawValue)
    }
}
