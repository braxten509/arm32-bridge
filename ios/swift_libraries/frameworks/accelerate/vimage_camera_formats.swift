// How the camera and video pixel layouts are described to vImage, and what each channel holds.
//
// Used by games that turn video frames into pictures they can work on.
// Uses the C vImage CVImageFormat calls and the CoreVideo names.
//
// Main parts, in order: buffer kinds, layout names, chroma siting, making a format, reading a format.

import CoreGraphics
import CoreVideo

// The C headers give these codes as numbers or enum values; this reads either one.
private func typeCodeNumber<T>(_ value: T) -> UInt32 {
  return withUnsafeBytes(of: value) { $0.load(as: UInt32.self) }
}

extension vImage {
  public enum BufferType: Int {
    case alpha
    case coreGraphics
    case cmykBlack
    case cmykCyan
    case cmykMagenta
    case cmykYellow
    case YCbCr
    case Cb
    case Cr
    case chroma
    case chunky
    case indexed
    case labA
    case labB
    case labL
    case luminance
    case monochrome
    case rgbRed
    case rgbGreen
    case rgbBlue
    case xyzX
    case xyzY
    case xyzZ

    public init?(bufferTypeCode: Int, model: CGColorSpaceModel?) {
      let named: [(BufferType, UInt32)] = [
        (.alpha, typeCodeNumber(kvImageBufferTypeCode_Alpha)),
        (.indexed, typeCodeNumber(kvImageBufferTypeCode_Indexed)),
        (.YCbCr, typeCodeNumber(kvImageBufferTypeCode_CVPixelBuffer_YCbCr)),
        (.luminance, typeCodeNumber(kvImageBufferTypeCode_Luminance)),
        (.chroma, typeCodeNumber(kvImageBufferTypeCode_Chroma)),
        (.Cr, typeCodeNumber(kvImageBufferTypeCode_Cr)),
        (.Cb, typeCodeNumber(kvImageBufferTypeCode_Cb)),
        (.coreGraphics, typeCodeNumber(kvImageBufferTypeCode_CGFormat)),
        (.chunky, typeCodeNumber(kvImageBufferTypeCode_Chunky))
      ]
      if let match = named.first(where: { $0.1 == UInt32(bufferTypeCode) }) {
        self = match.0
        return
      }
      // The other codes are channel numbers, whose meaning depends on the color model.
      let channels: [BufferType]
      switch model {
      case .monochrome?: channels = [.monochrome]
      case .rgb?: channels = [.rgbRed, .rgbGreen, .rgbBlue]
      case .cmyk?: channels = [.cmykCyan, .cmykMagenta, .cmykYellow, .cmykBlack]
      case .lab?: channels = [.labL, .labA, .labB]
      case .XYZ?: channels = [.xyzX, .xyzY, .xyzZ]
      default: return nil
      }
      guard bufferTypeCode >= 1, bufferTypeCode <= channels.count else { return nil }
      self = channels[bufferTypeCode - 1]
    }

    private var number: UInt32 {
      switch self {
      case .alpha: return typeCodeNumber(kvImageBufferTypeCode_Alpha)
      case .coreGraphics: return typeCodeNumber(kvImageBufferTypeCode_CGFormat)
      case .YCbCr: return typeCodeNumber(kvImageBufferTypeCode_CVPixelBuffer_YCbCr)
      case .Cb: return typeCodeNumber(kvImageBufferTypeCode_Cb)
      case .Cr: return typeCodeNumber(kvImageBufferTypeCode_Cr)
      case .chroma: return typeCodeNumber(kvImageBufferTypeCode_Chroma)
      case .chunky: return typeCodeNumber(kvImageBufferTypeCode_Chunky)
      case .indexed: return typeCodeNumber(kvImageBufferTypeCode_Indexed)
      case .luminance: return typeCodeNumber(kvImageBufferTypeCode_Luminance)
      case .monochrome, .rgbRed, .cmykCyan, .labL, .xyzX: return 1
      case .rgbGreen, .cmykMagenta, .labA, .xyzY: return 2
      case .rgbBlue, .cmykYellow, .labB, .xyzZ: return 3
      case .cmykBlack: return 4
      }
    }

    public var bufferTypeCode: vImageBufferTypeCode {
      return foreignValue(Int(number), as: vImageBufferTypeCode.self)
    }
  }
}

private func fourLetters(_ text: String) -> UInt32 {
  return text.utf8.reduce(0) { $0 << 8 | UInt32($1) }
}

extension vImageCVImageFormat {
  public enum Format {
    case format1Monochrome, format2Indexed, format4Indexed, format8Indexed
    case format1IndexedGray_WhiteIsZero, format2IndexedGray_WhiteIsZero
    case format4IndexedGray_WhiteIsZero, format8IndexedGray_WhiteIsZero
    case format16BE555, format16LE555, format16LE5551, format16BE565, format16LE565
    case format24RGB, format24BGR, format32ARGB, format32BGRA, format32ABGR, format32RGBA
    case format64ARGB, format48RGB, format32AlphaGray, format16Gray, format30RGB
    case format422YpCbCr8, format4444YpCbCrA8, format4444YpCbCrA8R, format4444AYpCbCr8, format4444AYpCbCr16
    case format444YpCbCr8, format422YpCbCr16, format422YpCbCr10, format444YpCbCr10
    case format420YpCbCr8Planar, format420YpCbCr8PlanarFullRange, format422YpCbCr_4A_8BiPlanar
    case format420YpCbCr8BiPlanarVideoRange, format420YpCbCr8BiPlanarFullRange
    case format422YpCbCr8_yuvs, format422YpCbCr8FullRange, formatOneComponent8, formatTwoComponent8
    case format30RGBLEPackedWideGamut, formatARGB2101010LEPacked
    case formatOneComponent16Half, formatOneComponent32Float, formatTwoComponent16Half, formatTwoComponent32Float
    case format64RGBAHalf, format128RGBAFloat
    case format14Bayer_GRBG, format14Bayer_RGGB, format14Bayer_BGGR, format14Bayer_GBRG
    case formatDisparityFloat16, formatDisparityFloat32, formatDepthFloat16, formatDepthFloat32
    case format420YpCbCr10BiPlanarVideoRange, format422YpCbCr10BiPlanarVideoRange
    case format444YpCbCr10BiPlanarVideoRange, format420YpCbCr10BiPlanarFullRange
    case format422YpCbCr10BiPlanarFullRange, format444YpCbCr10BiPlanarFullRange

    // The CoreVideo pixel format codes.
    var code: UInt32 {
      switch self {
      case .format1Monochrome: return 1
      case .format2Indexed: return 2
      case .format4Indexed: return 4
      case .format8Indexed: return 8
      case .format1IndexedGray_WhiteIsZero: return 33
      case .format2IndexedGray_WhiteIsZero: return 34
      case .format4IndexedGray_WhiteIsZero: return 36
      case .format8IndexedGray_WhiteIsZero: return 40
      case .format16BE555: return 16
      case .format24RGB: return 24
      case .format32ARGB: return 32
      default: return fourLetters(letters)
      }
    }

    private var letters: String {
      switch self {
      case .format16LE555: return "L555"
      case .format16LE5551: return "5551"
      case .format16BE565: return "B565"
      case .format16LE565: return "L565"
      case .format24BGR: return "24BG"
      case .format32BGRA: return "BGRA"
      case .format32ABGR: return "ABGR"
      case .format32RGBA: return "RGBA"
      case .format64ARGB: return "b64a"
      case .format48RGB: return "b48r"
      case .format32AlphaGray: return "b32a"
      case .format16Gray: return "b16g"
      case .format30RGB: return "R10k"
      case .format422YpCbCr8: return "2vuy"
      case .format4444YpCbCrA8: return "v408"
      case .format4444YpCbCrA8R: return "r408"
      case .format4444AYpCbCr8: return "y408"
      case .format4444AYpCbCr16: return "y416"
      case .format444YpCbCr8: return "v308"
      case .format422YpCbCr16: return "v216"
      case .format422YpCbCr10: return "v210"
      case .format444YpCbCr10: return "v410"
      case .format420YpCbCr8Planar: return "y420"
      case .format420YpCbCr8PlanarFullRange: return "f420"
      case .format422YpCbCr_4A_8BiPlanar: return "a2vy"
      case .format420YpCbCr8BiPlanarVideoRange: return "420v"
      case .format420YpCbCr8BiPlanarFullRange: return "420f"
      case .format422YpCbCr8_yuvs: return "yuvs"
      case .format422YpCbCr8FullRange: return "yuvf"
      case .formatOneComponent8: return "L008"
      case .formatTwoComponent8: return "2C08"
      case .format30RGBLEPackedWideGamut: return "w30r"
      case .formatARGB2101010LEPacked: return "l10r"
      case .formatOneComponent16Half: return "L00h"
      case .formatOneComponent32Float: return "L00f"
      case .formatTwoComponent16Half: return "2C0h"
      case .formatTwoComponent32Float: return "2C0f"
      case .format64RGBAHalf: return "RGhA"
      case .format128RGBAFloat: return "RGfA"
      case .format14Bayer_GRBG: return "grb4"
      case .format14Bayer_RGGB: return "rgg4"
      case .format14Bayer_BGGR: return "bgg4"
      case .format14Bayer_GBRG: return "gbr4"
      case .formatDisparityFloat16: return "hdis"
      case .formatDisparityFloat32: return "fdis"
      case .formatDepthFloat16: return "hdep"
      case .formatDepthFloat32: return "fdep"
      case .format420YpCbCr10BiPlanarVideoRange: return "x420"
      case .format422YpCbCr10BiPlanarVideoRange: return "x422"
      case .format444YpCbCr10BiPlanarVideoRange: return "x444"
      case .format420YpCbCr10BiPlanarFullRange: return "xf20"
      case .format422YpCbCr10BiPlanarFullRange: return "xf22"
      case .format444YpCbCr10BiPlanarFullRange: return "xf44"
      default: return ""
      }
    }
  }

  public enum ChromaSiting {
    case left, center, topLeft, top, bottomLeft, bottom, dv420

    var name: CFString {
      switch self {
      case .left: return kCVImageBufferChromaLocation_Left
      case .center: return kCVImageBufferChromaLocation_Center
      case .topLeft: return kCVImageBufferChromaLocation_TopLeft
      case .top: return kCVImageBufferChromaLocation_Top
      case .bottomLeft: return kCVImageBufferChromaLocation_BottomLeft
      case .bottom: return kCVImageBufferChromaLocation_Bottom
      case .dv420: return kCVImageBufferChromaLocation_DV420
      }
    }
  }

  public static func make(
    format: vImageCVImageFormat.Format, colorSpace: CGColorSpace, alphaIsOpaqueHint: Bool
  ) -> vImageCVImageFormat? {
    return takeOwned(vImageCVImageFormat_Create(format.code, nil, nil, colorSpace, alphaIsOpaqueHint ? 1 : 0))
  }

  public static func make(
    format: vImageCVImageFormat.Format, matrix: vImage_ARGBToYpCbCrMatrix,
    chromaSiting: vImageCVImageFormat.ChromaSiting, colorSpace: CGColorSpace, alphaIsOpaqueHint: Bool
  ) -> vImageCVImageFormat? {
    var numbers = matrix
    return takeOwned(
      vImageCVImageFormat_Create(format.code, &numbers, chromaSiting.name, colorSpace, alphaIsOpaqueHint ? 1 : 0))
  }

  public static func make(buffer: CVPixelBuffer) -> vImageCVImageFormat? {
    return takeOwned(vImageCVImageFormat_CreateWithCVPixelBuffer(buffer))
  }

  private var constFormat: vImageConstCVImageFormat {
    return unsafeBitCast(self, to: vImageConstCVImageFormat.self)
  }

  public var alphaIsOpaqueHint: Bool {
    get { return vImageCVImageFormat_GetAlphaHint(constFormat) != 0 }
    set { _ = vImageCVImageFormat_SetAlphaHint(self, newValue ? 1 : 0) }
  }

  public var channelCount: UInt32 { return vImageCVImageFormat_GetChannelCount(constFormat) }

  public var channels: [vImage.BufferType] {
    guard let names = vImageCVImageFormat_GetChannelNames(constFormat) else { return [] }
    let numbers = UnsafeRawPointer(names)
    let model = colorSpace?.model
    var result: [vImage.BufferType] = []
    for index in 0 ..< Int(channelCount) {
      let number = numbers.load(fromByteOffset: index * 4, as: UInt32.self)
      if number == 0 { break }
      if let kind = vImage.BufferType(bufferTypeCode: Int(number), model: model) { result.append(kind) }
    }
    return result
  }

  public func channelDescription(bufferType: vImage.BufferType) -> vImageChannelDescription? {
    return vImageCVImageFormat_GetChannelDescription(constFormat, bufferType.bufferTypeCode)?.pointee
  }

  public var chromaSiting: vImageCVImageFormat.ChromaSiting? {
    get {
      guard let name = takeBorrowed(vImageCVImageFormat_GetChromaSiting(constFormat)) else { return nil }
      let all: [ChromaSiting] = [.left, .center, .topLeft, .top, .bottomLeft, .bottom, .dv420]
      return all.first { CFEqual($0.name, name) }
    }
    set {
      if let siting = newValue { _ = vImageCVImageFormat_SetChromaSiting(self, siting.name) }
    }
  }

  public var colorSpace: CGColorSpace? {
    get { return takeBorrowed(vImageCVImageFormat_GetColorSpace(constFormat)) }
    set {
      if let space = newValue { _ = vImageCVImageFormat_SetColorSpace(self, space) }
    }
  }

  public var formatCode: UInt32 { return vImageCVImageFormat_GetFormatCode(constFormat) }
}
