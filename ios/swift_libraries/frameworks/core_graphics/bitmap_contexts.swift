// Makes drawing contexts that choose their own pixel layout, and buffer providers backed by Swift objects.
//
// Used by games that draw into bitmaps they describe at the last moment.
// Uses CoreGraphics' bitmap context and rendering buffer provider.
//
// Main parts, in order: property access to the parameters, buffer providers, the adaptive options and
// initializers, and the context they make.

@_exported import CoreGraphics
import Foundation
import ObjectiveC

@dynamicMemberLookup public struct CGBitmapParameters {
    @usableFromInline
    internal var params: UnsafeMutablePointer<__CGBitmapParameters>

    internal init(_ params: UnsafeMutablePointer<__CGBitmapParameters>) { self.params = params }

    @_alwaysEmitIntoClient public subscript<T>(dynamicMember keyPath: KeyPath<__CGBitmapParameters, T>) -> T {
        params.pointee[keyPath: keyPath]
    }

    @_alwaysEmitIntoClient public subscript<T>(
        dynamicMember keyPath: WritableKeyPath<__CGBitmapParameters, T>
    ) -> T {
        get { params.pointee[keyPath: keyPath] }
        _modify { yield &params.pointee[keyPath: keyPath] }
    }

    @_alwaysEmitIntoClient public var colorSpace: CGColorSpace {
        get { params.pointee.colorSpace.takeUnretainedValue() }
        set {
            let retainedNewValue = Unmanaged.passRetained(newValue)
            params.pointee.colorSpace.release()
            params.pointee.colorSpace = retainedNewValue
        }
    }
}

public protocol _CGRenderingBufferProviderInit {
    init?<T>(info: T, size: Int) where T: CGRenderingBufferProvider.Info
}

extension CGRenderingBufferProvider {
    public protocol Info: AnyObject {
        func lock() -> UnsafeMutableRawPointer?
        func unlock(_: UnsafeMutableRawPointer)
    }
}

@_silgen_name("CGRenderingBufferProviderCreate")
private func libraryProviderCreate(
    _ info: UnsafeMutableRawPointer, _ size: Int,
    _ lock: @convention(c) (UnsafeMutableRawPointer?) -> UnsafeMutableRawPointer?,
    _ unlock: @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?) -> Void,
    _ release: @convention(c) (UnsafeMutableRawPointer?) -> Void
) -> Unmanaged<CGRenderingBufferProvider>?

@_silgen_name("CGRenderingBufferLockBytePtr")
private func libraryBufferLock(_ provider: CGRenderingBufferProvider) -> UnsafeMutableRawPointer?

@_silgen_name("CGRenderingBufferUnlockBytePtr")
private func libraryBufferUnlock(_ provider: CGRenderingBufferProvider)

@_silgen_name("CGRenderingBufferProviderGetSize")
private func libraryProviderSize(_ provider: CGRenderingBufferProvider) -> Int

private typealias BitmapReleaseFunction = @convention(c) (
    UnsafeMutableRawPointer?, UnsafeMutableRawPointer?
) -> Void

@_silgen_name("CGBitmapContextCreateWithData")
private func libraryBitmapContextCreateWithData(
    _ data: UnsafeMutableRawPointer?, _ width: Int, _ height: Int,
    _ bitsPerComponent: Int, _ bytesPerRow: Int, _ space: CGColorSpace?,
    _ bitmapInfo: UInt32, _ releaseCallback: BitmapReleaseFunction?,
    _ releaseInfo: UnsafeMutableRawPointer?
) -> Unmanaged<CGContext>?

/// Holds a game's buffer object for the C side.
private final class ProviderBox {
    let info: any CGRenderingBufferProvider.Info
    init(_ info: any CGRenderingBufferProvider.Info) { self.info = info }
}

private protocol ProviderReplacing {}

extension ProviderReplacing {
    init(replacement: Self) { self = replacement }
}

extension CGRenderingBufferProvider: ProviderReplacing {}

extension _CGRenderingBufferProviderInit where Self: CGRenderingBufferProvider {
    public init?<T>(info: T, size: Int) where T: CGRenderingBufferProvider.Info {
        let box = Unmanaged.passRetained(ProviderBox(info)).toOpaque()
        let made = libraryProviderCreate(
            box, size,
            { pointer in
                guard let pointer else { return nil }
                return Unmanaged<ProviderBox>.fromOpaque(pointer).takeUnretainedValue().info.lock()
            },
            { pointer, locked in
                guard let pointer, let locked else { return }
                Unmanaged<ProviderBox>.fromOpaque(pointer).takeUnretainedValue().info.unlock(locked)
            },
            { pointer in
                guard let pointer else { return }
                Unmanaged<ProviderBox>.fromOpaque(pointer).release()
            })
        guard let made else {
            Unmanaged<ProviderBox>.fromOpaque(box).release()
            return nil
        }
        self.init(replacement: made.takeRetainedValue() as! Self)
    }
}

extension CGRenderingBufferProvider: _CGRenderingBufferProviderInit {}

public protocol _CGContextInit {
    init?(
        width: Int, height: Int, auxiliaryInfo: CGContext.AuxiliaryInfo,
        onResolve: ((CGContentInfo, inout CGBitmapParameters) -> Bool)?,
        onAllocate: ((CGContentInfo, CGBitmapParameters) -> CGRenderingBufferProvider?)?,
        onRelease: ((CGRenderingBufferProvider?, CGContentInfo, CGBitmapParameters) -> Void)?,
        onError: ((NSError, CGContentInfo, CGBitmapParameters) -> Void)?
    )
    init?(
        width: Int, height: Int, auxiliaryInfo: CGContext.AuxiliaryInfo,
        onResolve: ((CGContentInfo, inout CGBitmapParameters) -> Bool)?
    )
}

private protocol ContextReplacing {}

extension ContextReplacing {
    init(replacement: Self) { self = replacement }
}

extension CGContext: ContextReplacing {}

/// Keeps a game's release block until its context goes away.
private final class ContextEnding {
    private var run: (() -> Void)?
    init(_ run: @escaping () -> Void) { self.run = run }
    func finish() {
        let action = run
        run = nil
        action?()
    }
    func cancel() { run = nil }
    deinit { finish() }
}

private var contextEndingKey: UInt8 = 0

/// The concrete bitmap layout computed from resolved adaptive parameters.
private struct ResolvedBitmapLayout {
    let width: Int
    let height: Int
    let bitsPerComponent: Int
    let bytesPerRow: Int
    let bitmapInfo: UInt32
    let usesColorSpace: Bool
}

private func resolveBitmapLayout(_ parameters: CGBitmapParameters) -> ResolvedBitmapLayout? {
    let resolvedWidth = parameters.width
    let resolvedHeight = parameters.height
    guard resolvedWidth > 0, resolvedHeight > 0 else { return nil }
    let bitsPerComponent: Int
    let componentInfo: CGImageComponentInfo
    switch parameters.component {
    case .integer8Bit: (bitsPerComponent, componentInfo) = (8, .integer)
    case .integer10Bit: (bitsPerComponent, componentInfo) = (10, .integer)
    case .integer16Bit: (bitsPerComponent, componentInfo) = (16, .integer)
    case .integer32Bit: (bitsPerComponent, componentInfo) = (32, .integer)
    case .float16Bit: (bitsPerComponent, componentInfo) = (16, .float)
    case .float32Bit: (bitsPerComponent, componentInfo) = (32, .float)
    default: return nil
    }
    let premultiplied = parameters.hasPremultipliedAlpha
    let alpha: CGImageAlphaInfo
    let reversedChannels: Bool
    let channelCount: Int
    switch parameters.layout {
    case .alphaOnly: (alpha, reversedChannels, channelCount) = (.alphaOnly, false, 1)
    case .gray: (alpha, reversedChannels, channelCount) = (.none, false, 1)
    case .grayAlpha: (alpha, reversedChannels, channelCount) = (premultiplied ? .premultipliedLast : .last, false, 2)
    case .rgba: (alpha, reversedChannels, channelCount) = (premultiplied ? .premultipliedLast : .last, false, 4)
    case .argb: (alpha, reversedChannels, channelCount) = (premultiplied ? .premultipliedFirst : .first, false, 4)
    case .rgbx: (alpha, reversedChannels, channelCount) = (.noneSkipLast, false, 4)
    case .xrgb: (alpha, reversedChannels, channelCount) = (.noneSkipFirst, false, 4)
    case .bgra: (alpha, reversedChannels, channelCount) = (premultiplied ? .premultipliedFirst : .first, true, 4)
    case .bgrx: (alpha, reversedChannels, channelCount) = (.noneSkipFirst, true, 4)
    case .abgr: (alpha, reversedChannels, channelCount) = (premultiplied ? .premultipliedLast : .last, true, 4)
    case .xbgr: (alpha, reversedChannels, channelCount) = (.noneSkipLast, true, 4)
    case .cmyk: (alpha, reversedChannels, channelCount) = (.none, false, 4)
    default: return nil
    }
    let littleEndian = parameters.byteOrder == CFByteOrder(CFByteOrderLittleEndian.rawValue)
    let bigEndian = parameters.byteOrder == CFByteOrder(CFByteOrderBigEndian.rawValue)
    let byteOrder: CGImageByteOrderInfo
    if reversedChannels {
        byteOrder = .order32Little
    } else if bitsPerComponent == 16 {
        byteOrder = littleEndian ? .order16Little : (bigEndian ? .order16Big : .orderDefault)
    } else if bitsPerComponent == 32 || bitsPerComponent == 10 {
        byteOrder = littleEndian ? .order32Little : (bigEndian ? .order32Big : .orderDefault)
    } else {
        byteOrder = .orderDefault
    }
    let packedPixelBytes: Int
    switch parameters.format {
    case .RGB555, .RGB565: packedPixelBytes = 2
    case .RGB101010, .RGBCIF10: packedPixelBytes = 4
    default: packedPixelBytes = (bitsPerComponent * channelCount + 7) / 8
    }
    let effectivePixelBytes = max(parameters.bytesPerPixel, packedPixelBytes)
    let minimumRow = resolvedWidth.multipliedReportingOverflow(by: effectivePixelBytes)
    if minimumRow.overflow { return nil }
    let bytesPerRow = parameters.alignedBytesPerRow > 0 ? parameters.alignedBytesPerRow : minimumRow.partialValue
    if bytesPerRow < minimumRow.partialValue { return nil }
    let bitmapInfo = CGBitmapInfo(
        alpha: alpha, component: componentInfo, byteOrder: byteOrder, pixelFormat: parameters.format
    ).rawValue
    return ResolvedBitmapLayout(
        width: resolvedWidth, height: resolvedHeight, bitsPerComponent: bitsPerComponent,
        bytesPerRow: bytesPerRow, bitmapInfo: bitmapInfo, usesColorSpace: parameters.layout != .alphaOnly)
}

/// Makes an adaptive bitmap context using resolved parameters and any caller-provided buffer.
private func makeAdaptiveContext(
    width: Int, height: Int,
    onResolve: ((CGContentInfo, inout CGBitmapParameters) -> Bool)?,
    onAllocate: ((CGContentInfo, CGBitmapParameters) -> CGRenderingBufferProvider?)?,
    onRelease: ((CGRenderingBufferProvider?, CGContentInfo, CGBitmapParameters) -> Void)?,
    onError: ((NSError, CGContentInfo, CGBitmapParameters) -> Void)?
) -> CGContext? {
    guard width > 0, height > 0, let standardSpace = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
    let defaultRow = width.multipliedReportingOverflow(by: 4)
    guard !defaultRow.overflow else { return nil }
    let content = CGContentInfo()
    let storage = UnsafeMutablePointer<__CGBitmapParameters>.allocate(capacity: 1)
    let values = __CGBitmapParameters(
        width: width, height: height, bytesPerPixel: 4, alignedBytesPerRow: defaultRow.partialValue,
        component: .integer8Bit, layout: .rgba, format: .packed,
        colorSpace: Unmanaged.passRetained(standardSpace), hasPremultipliedAlpha: true,
        byteOrder: CFByteOrderGetCurrent(), edrTargetHeadroom: 1.0)
    storage.initialize(to: values)
    var parameters = CGBitmapParameters(storage)

    func discard() {
        storage.pointee.colorSpace.release()
        storage.deinitialize(count: 1)
        storage.deallocate()
    }

    func reportError(_ message: String) {
        let error = NSError(
            domain: "CoreGraphicsErrorDomain", code: 1,
            userInfo: [NSLocalizedDescriptionKey: message])
        onError?(error, content, parameters)
    }

    if let onResolve, !onResolve(content, &parameters) {
        discard()
        return nil
    }
    guard let resolved = resolveBitmapLayout(parameters) else {
        reportError("The resolved bitmap parameters are not supported.")
        discard()
        return nil
    }
    let space: CGColorSpace? = resolved.usesColorSpace ? parameters.colorSpace : nil
    let provider = onAllocate?(content, parameters)
    var lockedBytes: UnsafeMutableRawPointer?
    if let provider {
        guard let basePointer = libraryBufferLock(provider) else {
            reportError("The rendering buffer provider could not be locked.")
            onRelease?(provider, content, parameters)
            discard()
            return nil
        }
        let neededBytes = resolved.bytesPerRow.multipliedReportingOverflow(by: resolved.height)
        let availableBytes = libraryProviderSize(provider)
        if resolved.bytesPerRow == 0 || neededBytes.overflow
            || (availableBytes > 0 && availableBytes < neededBytes.partialValue)
        {
            libraryBufferUnlock(provider)
            reportError("The rendering buffer provider is too small for the bitmap.")
            onRelease?(provider, content, parameters)
            discard()
            return nil
        }
        lockedBytes = basePointer
    }
    let ending = ContextEnding {
        if let provider {
            libraryBufferUnlock(provider)
        }
        onRelease?(provider, content, parameters)
        discard()
    }
    let made: CGContext?
    if let lockedBytes {
        let opaqueEnding = Unmanaged.passRetained(ending).toOpaque()
        let created = libraryBitmapContextCreateWithData(
            lockedBytes, resolved.width, resolved.height, resolved.bitsPerComponent, resolved.bytesPerRow,
            space, resolved.bitmapInfo,
            { releaseInfo, _ in
                guard let releaseInfo else { return }
                Unmanaged<ContextEnding>.fromOpaque(releaseInfo).takeRetainedValue().finish()
            },
            opaqueEnding)
        if let created {
            made = created.takeRetainedValue()
        } else {
            ending.cancel()
            Unmanaged<ContextEnding>.fromOpaque(opaqueEnding).release()
            made = nil
        }
    } else {
        let created = libraryBitmapContextCreateWithData(
            nil, resolved.width, resolved.height, resolved.bitsPerComponent, resolved.bytesPerRow,
            space, resolved.bitmapInfo, nil, nil)?.takeRetainedValue()
        if let created {
            objc_setAssociatedObject(created, &contextEndingKey, ending, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        } else {
            ending.cancel()
        }
        made = created
    }
    guard let made else {
        if let provider {
            libraryBufferUnlock(provider)
        }
        reportError("The bitmap context could not be made.")
        onRelease?(provider, content, parameters)
        discard()
        return nil
    }
    return made
}

extension _CGContextInit where Self: CGContext {
    public init?(
        width: Int, height: Int, auxiliaryInfo: CGContext.AuxiliaryInfo = CGContext.AuxiliaryInfo(),
        onResolve: ((CGContentInfo, inout CGBitmapParameters) -> Bool)? = nil,
        onAllocate: ((CGContentInfo, CGBitmapParameters) -> CGRenderingBufferProvider?)? = nil,
        onRelease: ((CGRenderingBufferProvider?, CGContentInfo, CGBitmapParameters) -> Void)? = nil,
        onError: ((NSError, CGContentInfo, CGBitmapParameters) -> Void)? = nil
    ) {
        let made = makeAdaptiveContext(
            width: width, height: height, onResolve: onResolve, onAllocate: onAllocate, onRelease: onRelease,
            onError: onError)
        guard let made else { return nil }
        self.init(replacement: made as! Self)
    }

    public init?(
        width: Int, height: Int, auxiliaryInfo: CGContext.AuxiliaryInfo,
        onResolve: ((CGContentInfo, inout CGBitmapParameters) -> Bool)? = nil
    ) {
        let made = makeAdaptiveContext(
            width: width, height: height, onResolve: onResolve, onAllocate: nil, onRelease: nil, onError: nil)
        guard let made else { return nil }
        self.init(replacement: made as! Self)
    }
}

extension CGContext: _CGContextInit {
    public struct AuxiliaryInfo: Equatable, Hashable, Sendable {
        public var maximumBitDepth: CGComponent

        public init() { maximumBitDepth = .float16Bit }

        @_alwaysEmitIntoClient public init(maximumBitDepth: CGComponent = .float16Bit) {
            self.init()
            self.maximumBitDepth = maximumBitDepth
        }
    }
}
