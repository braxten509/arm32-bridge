// Swift conveniences on the plain C structures of vImage: buffers, image formats and warps.
//
// Used by games that fill these structures themselves before calling vImage.
// Uses the C vImage and CoreGraphics calls.
//
// Main parts, in order: handing back objects, buffers, image formats, affine warps, perspective warps.

import CoreGraphics
import Darwin

// C headers hand objects back counted or uncounted; these two take either shape.
func takeOwned<T: AnyObject>(_ value: Unmanaged<T>?) -> T? { return value?.takeRetainedValue() }
func takeOwned<T: AnyObject>(_ value: T?) -> T? { return value }
func takeBorrowed<T: AnyObject>(_ value: Unmanaged<T>?) -> T? { return value?.takeUnretainedValue() }
func takeBorrowed<T: AnyObject>(_ value: T?) -> T? { return value }

func checkImageError(_ status: vImage_Error) throws {
  if status < 0 { throw vImage.Error(vImageError: status) }
}

extension vImage_Buffer {
  public init(size: CGSize, bitsPerPixel: UInt32) throws {
    try self.init(width: Int(size.width), height: Int(size.height), bitsPerPixel: bitsPerPixel)
  }

  public var size: CGSize { return CGSize(width: Int(width), height: Int(height)) }

  public static func preferredAlignmentAndRowBytes(
    width: Int, height: Int, bitsPerPixel: UInt32
  ) throws -> (alignment: Int, rowBytes: Int) {
    var buffer = vImage_Buffer()
    let alignment = vImageBuffer_Init(
      &buffer, vImagePixelCount(height), vImagePixelCount(width), bitsPerPixel, vImage.Options.noAllocate.rawValue)
    try checkImageError(alignment)
    return (Int(alignment), buffer.rowBytes)
  }

  public init(width: Int, height: Int, bitsPerPixel: UInt32) throws {
    self.init()
    try checkImageError(
      vImageBuffer_Init(&self, vImagePixelCount(height), vImagePixelCount(width), bitsPerPixel, 0))
  }

  public func free() {
    Darwin.free(data)
  }

  public init(cgImage: CGImage, flags options: vImage.Options = .noFlags) throws {
    guard let format = vImage_CGImageFormat(cgImage: cgImage) else { throw vImage.Error.invalidImageFormat }
    try self.init(cgImage: cgImage, format: format, flags: options)
  }

  public init(cgImage: CGImage, format: vImage_CGImageFormat, flags options: vImage.Options = .noFlags) throws {
    self.init()
    var wanted = format
    try checkImageError(vImageBuffer_InitWithCGImage(&self, &wanted, nil, cgImage, options.rawValue))
  }

  public func createCGImage(
    format: vImage_CGImageFormat, flags options: vImage.Options = .noFlags
  ) throws -> CGImage {
    var buffer = self
    var wanted = format
    var status: vImage_Error = 0
    let image = takeOwned(
      vImageCreateCGImageFromBuffer(&buffer, &wanted, nil, nil, options.rawValue, &status))
    try checkImageError(status)
    guard let made = image else { throw vImage.Error.internalError }
    return made
  }

  public func copy(
    destinationBuffer: inout vImage_Buffer, pixelSize: Int, flags options: vImage.Options = .noFlags
  ) throws {
    var source = self
    try checkImageError(vImageCopyBuffer(&source, &destinationBuffer, pixelSize, options.rawValue))
  }
}

extension vImage_CGImageFormat {
  public init?(cgImage: CGImage) {
    guard let colorSpace = cgImage.colorSpace else { return nil }
    self.init(
      bitsPerComponent: cgImage.bitsPerComponent, bitsPerPixel: cgImage.bitsPerPixel, colorSpace: colorSpace,
      bitmapInfo: cgImage.bitmapInfo, renderingIntent: cgImage.renderingIntent)
  }

  public init?(
    bitsPerComponent: Int, bitsPerPixel: Int, colorSpace: CGColorSpace, bitmapInfo: CGBitmapInfo,
    renderingIntent: CGColorRenderingIntent = .defaultIntent
  ) {
    guard bitsPerComponent > 0, bitsPerPixel >= bitsPerComponent else { return nil }
    self.init()
    self.bitsPerComponent = UInt32(bitsPerComponent)
    self.bitsPerPixel = UInt32(bitsPerPixel)
    // The structure has no owner of its own, so the color space is kept for good.
    self.colorSpace = Unmanaged.passRetained(colorSpace)
    self.bitmapInfo = bitmapInfo
    self.renderingIntent = renderingIntent
  }

  public var componentCount: Int {
    var format = self
    return Int(vImageCGImageFormat_GetComponentCount(&format))
  }
}

extension vImage_AffineTransform_Double {
  public init(a: CGFloat, b: CGFloat, c: CGFloat, d: CGFloat, tx: CGFloat, ty: CGFloat) {
    self.init()
    self.a = Double(a)
    self.b = Double(b)
    self.c = Double(c)
    self.d = Double(d)
    self.tx = Double(tx)
    self.ty = Double(ty)
  }
}

extension vImage_AffineTransform {
  public init(a: CGFloat, b: CGFloat, c: CGFloat, d: CGFloat, tx: CGFloat, ty: CGFloat) {
    self.init()
    self.a = Float(a)
    self.b = Float(b)
    self.c = Float(c)
    self.d = Float(d)
    self.tx = Float(tx)
    self.ty = Float(ty)
  }
}

extension vImage_PerpsectiveTransform: Equatable {
  public static func == (lhs: vImage_PerpsectiveTransform, rhs: vImage_PerpsectiveTransform) -> Bool {
    return withUnsafeBytes(of: lhs) { left in
      withUnsafeBytes(of: rhs) { right in left.elementsEqual(right) }
    }
  }

  public enum Interpolation {
    case nearest
    case linear

    @usableFromInline internal var vImageWarpInterpolation: vImage_WarpInterpolation {
      return foreignValue(self == .nearest ? 0 : 1, as: vImage_WarpInterpolation.self)
    }
  }

  public typealias QuadrilateralPoints = (CGPoint, CGPoint, CGPoint, CGPoint)

  public init?(source: QuadrilateralPoints, destination: QuadrilateralPoints) {
    func pairs(_ points: QuadrilateralPoints) -> [(Float, Float)] {
      return [points.0, points.1, points.2, points.3].map { (Float($0.x), Float($0.y)) }
    }
    self.init()
    guard vImageGetPerspectiveWarp(pairs(source), pairs(destination), &self, 0) == 0 else { return nil }
  }
}

extension vImage_ARGBToYpCbCrMatrix {
  public static let itu_R_601_4: vImage_ARGBToYpCbCrMatrix = kvImage_ARGBToYpCbCrMatrix_ITU_R_601_4.pointee
  public static let itu_R_709_2: vImage_ARGBToYpCbCrMatrix = kvImage_ARGBToYpCbCrMatrix_ITU_R_709_2.pointee
}
