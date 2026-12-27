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
    private let run: () -> Void
    init(_ run: @escaping () -> Void) { self.run = run }
    deinit { run() }
}

private var contextEndingKey: UInt8 = 0

/// Makes an eight bits per channel context after asking the game about its layout.
private func makeAdaptiveContext(
    width: Int, height: Int,
    onResolve: ((CGContentInfo, inout CGBitmapParameters) -> Bool)?,
    onAllocate: ((CGContentInfo, CGBitmapParameters) -> CGRenderingBufferProvider?)?,
    onRelease: ((CGRenderingBufferProvider?, CGContentInfo, CGBitmapParameters) -> Void)?,
    onError: ((NSError, CGContentInfo, CGBitmapParameters) -> Void)?
) -> CGContext? {
    guard width > 0, height > 0, let standardSpace = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
    let content = CGContentInfo()
    let storage = UnsafeMutablePointer<__CGBitmapParameters>.allocate(capacity: 1)
    let values = __CGBitmapParameters(
        width: width, height: height, bytesPerPixel: 4, alignedBytesPerRow: width * 4,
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

    if let onResolve, !onResolve(content, &parameters) {
        discard()
        return nil
    }
    let space = parameters.colorSpace
    // The game's own memory is used only if it hands one over; CoreGraphics makes it otherwise.
    let provider = onAllocate?(content, parameters)
    let alpha: CGImageAlphaInfo = space.model == .monochrome ? .none : .premultipliedLast
    let made = CGContext(
        data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: space,
        bitmapInfo: alpha.rawValue)
    guard let made else {
        let error = NSError(
            domain: "CoreGraphicsErrorDomain", code: 1,
            userInfo: [NSLocalizedDescriptionKey: "The bitmap context could not be made."])
        onError?(error, content, parameters)
        discard()
        return nil
    }
    let ending = ContextEnding {
        onRelease?(provider, content, parameters)
        discard()
    }
    objc_setAssociatedObject(made, &contextEndingKey, ending, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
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
