// Pixel buffers as Swift values: one that may only be read, one that may be written, and their pool.
//
// Used by games that hand video frames to the media kits.
// Uses the CVPixelBuffer and CVPixelBufferPool calls.
//
// Main parts, in order: what a buffer should be like, the read only buffer, the writable one, pools.

import CoreFoundation
import Foundation
@_exported import CoreVideo

private func failure(_ status: CVReturn) -> NSError {
    NSError(domain: NSOSStatusErrorDomain, code: Int(status))
}

/// What a group of pixel buffers may be like; nothing set means any.
public struct CVPixelBufferAttributes: @unchecked Sendable {
    public var pixelFormatTypes: [OSType] = []
    public var width: Int?
    public var height: Int?
    public var bytesPerRowAlignment: Int?
    public var isMetalCompatible = false

    public init(
        pixelFormatTypes: [OSType] = [], width: Int? = nil, height: Int? = nil,
        bytesPerRowAlignment: Int? = nil, isMetalCompatible: Bool = false
    ) {
        self.pixelFormatTypes = pixelFormatTypes
        self.width = width
        self.height = height
        self.bytesPerRowAlignment = bytesPerRowAlignment
        self.isMetalCompatible = isMetalCompatible
    }

    public init(_ dictionary: [String: Any]) {
        let format = dictionary[kCVPixelBufferPixelFormatTypeKey as String]
        if let one = format as? NSNumber {
            pixelFormatTypes = [one.uint32Value]
        } else {
            pixelFormatTypes = (format as? [NSNumber])?.map { $0.uint32Value } ?? []
        }
        width = (dictionary[kCVPixelBufferWidthKey as String] as? NSNumber)?.intValue
        height = (dictionary[kCVPixelBufferHeightKey as String] as? NSNumber)?.intValue
        bytesPerRowAlignment = (dictionary[kCVPixelBufferBytesPerRowAlignmentKey as String] as? NSNumber)?.intValue
        isMetalCompatible =
            (dictionary[kCVPixelBufferMetalCompatibilityKey as String] as? NSNumber)?.boolValue ?? false
    }

    public var dictionaryRepresentation: [String: Any] {
        var made: [String: Any] = [:]
        if pixelFormatTypes.count == 1 {
            made[kCVPixelBufferPixelFormatTypeKey as String] = NSNumber(value: pixelFormatTypes[0])
        } else if !pixelFormatTypes.isEmpty {
            made[kCVPixelBufferPixelFormatTypeKey as String] = pixelFormatTypes.map { NSNumber(value: $0) }
        }
        if let width = width { made[kCVPixelBufferWidthKey as String] = width }
        if let height = height { made[kCVPixelBufferHeightKey as String] = height }
        if let row = bytesPerRowAlignment { made[kCVPixelBufferBytesPerRowAlignmentKey as String] = row }
        if isMetalCompatible { made[kCVPixelBufferMetalCompatibilityKey as String] = true }
        return made
    }
}

/// What a pixel buffer to be made is like: size and format are settled.
public struct CVPixelBufferCreationAttributes: @unchecked Sendable {
    public var pixelFormatType: OSType
    public var width: Int
    public var height: Int
    public var bytesPerRowAlignment: Int?
    public var isMetalCompatible: Bool

    public init(
        pixelFormatType: OSType, width: Int, height: Int, bytesPerRowAlignment: Int? = nil,
        isMetalCompatible: Bool = false
    ) {
        self.pixelFormatType = pixelFormatType
        self.width = width
        self.height = height
        self.bytesPerRowAlignment = bytesPerRowAlignment
        self.isMetalCompatible = isMetalCompatible
    }

    public var attributes: CVPixelBufferAttributes {
        CVPixelBufferAttributes(
            pixelFormatTypes: [pixelFormatType], width: width, height: height,
            bytesPerRowAlignment: bytesPerRowAlignment, isMetalCompatible: isMetalCompatible
        )
    }

    fileprivate func made() throws -> CVPixelBuffer {
        var buffer: CVPixelBuffer?
        let status = CVPixelBufferCreate(
            kCFAllocatorDefault, width, height, pixelFormatType,
            attributes.dictionaryRepresentation as CFDictionary, &buffer
        )
        guard let result = buffer else { throw failure(status) }
        return result
    }
}

/// The bytes of one plane of a locked pixel buffer, or of the whole buffer when it has no planes.
public struct CVPixelBufferPlane {
    public let baseAddress: UnsafeMutableRawPointer
    public let width: Int
    public let height: Int
    public let bytesPerRow: Int
}

private func planes<Result>(
    of buffer: CVPixelBuffer, flags: CVPixelBufferLockFlags, _ body: ([CVPixelBufferPlane]) throws -> Result
) throws -> Result {
    let status = CVPixelBufferLockBaseAddress(buffer, flags)
    guard status == kCVReturnSuccess else { throw failure(status) }
    defer { CVPixelBufferUnlockBaseAddress(buffer, flags) }
    var found: [CVPixelBufferPlane] = []
    let count = CVPixelBufferGetPlaneCount(buffer)
    if count == 0 {
        if let start = CVPixelBufferGetBaseAddress(buffer) {
            found.append(CVPixelBufferPlane(
                baseAddress: start, width: CVPixelBufferGetWidth(buffer),
                height: CVPixelBufferGetHeight(buffer), bytesPerRow: CVPixelBufferGetBytesPerRow(buffer)
            ))
        }
    } else {
        for index in 0..<count {
            guard let start = CVPixelBufferGetBaseAddressOfPlane(buffer, index) else { continue }
            found.append(CVPixelBufferPlane(
                baseAddress: start, width: CVPixelBufferGetWidthOfPlane(buffer, index),
                height: CVPixelBufferGetHeightOfPlane(buffer, index),
                bytesPerRow: CVPixelBufferGetBytesPerRowOfPlane(buffer, index)
            ))
        }
    }
    return try body(found)
}

/// A pixel buffer nobody writes to any more, safe to share.
public struct CVReadOnlyPixelBuffer: @unchecked Sendable {
    private let buffer: CVPixelBuffer

    public init(unsafeBuffer: CVPixelBuffer) { buffer = unsafeBuffer }

    public var width: Int { CVPixelBufferGetWidth(buffer) }

    public var height: Int { CVPixelBufferGetHeight(buffer) }

    public var pixelFormatType: OSType { CVPixelBufferGetPixelFormatType(buffer) }

    public func withUnsafeBuffer<Result>(_ body: (CVPixelBuffer) throws -> Result) rethrows -> Result {
        try body(buffer)
    }

    public func withUnsafePlanes<Result>(_ body: ([CVPixelBufferPlane]) throws -> Result) throws -> Result {
        try planes(of: buffer, flags: .readOnly, body)
    }
}

/// A pixel buffer with one owner, who may write to it.
public struct CVMutablePixelBuffer: ~Copyable, @unchecked Sendable {
    private let buffer: CVPixelBuffer

    public init(unsafeBuffer: CVPixelBuffer) { buffer = unsafeBuffer }

    public init(_ creationAttributes: CVPixelBufferCreationAttributes) throws {
        buffer = try creationAttributes.made()
    }

    public var width: Int { CVPixelBufferGetWidth(buffer) }

    public var height: Int { CVPixelBufferGetHeight(buffer) }

    public var pixelFormatType: OSType { CVPixelBufferGetPixelFormatType(buffer) }

    public func withUnsafeBuffer<Result>(_ body: (CVPixelBuffer) throws -> Result) rethrows -> Result {
        try body(buffer)
    }

    public mutating func withUnsafeMutablePlanes<Result>(
        _ body: ([CVPixelBufferPlane]) throws -> Result
    ) throws -> Result {
        try planes(of: buffer, flags: [], body)
    }

    public consuming func makeReadOnly() -> CVReadOnlyPixelBuffer {
        CVReadOnlyPixelBuffer(unsafeBuffer: buffer)
    }

    /// Buffers of one kind, handed out again once their last owner lets go.
    public struct Pool: @unchecked Sendable {
        private let pool: CVPixelBufferPool
        public let pixelBufferAttributes: CVPixelBufferCreationAttributes

        public init(
            pixelBufferAttributes: CVPixelBufferCreationAttributes, minimumBufferCount: Int = 0
        ) throws {
            var made: CVPixelBufferPool?
            let poolSettings = [kCVPixelBufferPoolMinimumBufferCountKey as String: minimumBufferCount]
            let status = CVPixelBufferPoolCreate(
                kCFAllocatorDefault, poolSettings as CFDictionary,
                pixelBufferAttributes.attributes.dictionaryRepresentation as CFDictionary, &made
            )
            guard let result = made else { throw failure(status) }
            pool = result
            self.pixelBufferAttributes = pixelBufferAttributes
        }

        public func makeMutablePixelBuffer() throws -> CVMutablePixelBuffer {
            var buffer: CVPixelBuffer?
            let status = CVPixelBufferPoolCreatePixelBuffer(kCFAllocatorDefault, pool, &buffer)
            guard let result = buffer else { throw failure(status) }
            return CVMutablePixelBuffer(unsafeBuffer: result)
        }

        public func flush() { CVPixelBufferPoolFlush(pool, .excessBuffers) }
    }
}
