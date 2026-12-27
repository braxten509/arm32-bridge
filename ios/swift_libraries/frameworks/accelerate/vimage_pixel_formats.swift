// The kinds of pixel a picture buffer can hold, named so that the compiler can tell them apart.
//
// Used by the pixel buffers and every picture operation.
// Uses the C vImage conversions for single half precision pixels.
//
// Main parts, in order: the protocols, planar formats, interleaved formats, single pixel conversion.

public protocol PixelFormat {
  associatedtype ComponentType: Equatable
}

public protocol SinglePlanePixelFormat: PixelFormat {}

public protocol MultiplePlanePixelFormat: PixelFormat {
  associatedtype PlanarPixelFormat: StaticPixelFormat
  static var planeCount: Int { get }
  static var bitCountPerPlanarPixel: Int { get }
}

public protocol StaticPixelFormat: SinglePlanePixelFormat {
  static var bitCountPerPixel: Int { get }
  static var channelCount: Int { get }
}

public protocol InitializableFromCGImage: SinglePlanePixelFormat {
  static var bitCountPerComponent: Int { get }
}

extension vImage {
  public struct Planar8x2: PixelFormat, MultiplePlanePixelFormat {
    public typealias ComponentType = Pixel_8
    public typealias PlanarPixelFormat = vImage.Planar8
    public static var bitCountPerPlanarPixel: Int { return 8 }
    public static var planeCount: Int { return 2 }
  }

  public struct Planar8x3: PixelFormat, MultiplePlanePixelFormat {
    public typealias ComponentType = Pixel_8
    public typealias PlanarPixelFormat = vImage.Planar8
    public static var bitCountPerPlanarPixel: Int { return 8 }
    public static var planeCount: Int { return 3 }
  }

  public struct Planar8x4: PixelFormat, MultiplePlanePixelFormat {
    public typealias ComponentType = Pixel_8
    public typealias PlanarPixelFormat = vImage.Planar8
    public static var bitCountPerPlanarPixel: Int { return 8 }
    public static var planeCount: Int { return 4 }
  }

  public struct PlanarFx2: PixelFormat, MultiplePlanePixelFormat {
    public typealias ComponentType = Pixel_F
    public typealias PlanarPixelFormat = vImage.PlanarF
    public static var bitCountPerPlanarPixel: Int { return 32 }
    public static var planeCount: Int { return 2 }
  }

  public struct PlanarFx3: PixelFormat, MultiplePlanePixelFormat {
    public typealias ComponentType = Pixel_F
    public typealias PlanarPixelFormat = vImage.PlanarF
    public static var bitCountPerPlanarPixel: Int { return 32 }
    public static var planeCount: Int { return 3 }
  }

  public struct PlanarFx4: PixelFormat, MultiplePlanePixelFormat {
    public typealias ComponentType = Pixel_F
    public typealias PlanarPixelFormat = vImage.PlanarF
    public static var bitCountPerPlanarPixel: Int { return 32 }
    public static var planeCount: Int { return 4 }
  }

  public struct DynamicPixelFormat: SinglePlanePixelFormat {
    public typealias ComponentType = Never
  }

  public struct Planar8: InitializableFromCGImage, StaticPixelFormat {
    public typealias ComponentType = Pixel_8
    public static var channelCount: Int { return 1 }
    public static var bitCountPerComponent: Int { return 8 }
    public static var bitCountPerPixel: Int { return 8 }
  }

  public struct Interleaved8x2: StaticPixelFormat {
    public typealias ComponentType = Pixel_8
    public static var channelCount: Int { return 2 }
    public static var bitCountPerPixel: Int { return 16 }
  }

  public struct Interleaved8x3: InitializableFromCGImage, StaticPixelFormat {
    public typealias ComponentType = Pixel_8
    public static var channelCount: Int { return 3 }
    public static var bitCountPerComponent: Int { return 8 }
    public static var bitCountPerPixel: Int { return 24 }
  }

  public struct Interleaved8x4: InitializableFromCGImage, StaticPixelFormat {
    public typealias ComponentType = Pixel_8
    public static var channelCount: Int { return 4 }
    public static var bitCountPerComponent: Int { return 8 }
    public static var bitCountPerPixel: Int { return 32 }
  }

  public struct Planar16F: InitializableFromCGImage, StaticPixelFormat {
    public typealias ComponentType = Pixel_16F
    public static var channelCount: Int { return 1 }
    public static var bitCountPerComponent: Int { return 16 }
    public static var bitCountPerPixel: Int { return 16 }
  }

  public struct Interleaved16Fx2: StaticPixelFormat {
    public typealias ComponentType = Pixel_16F
    public static var channelCount: Int { return 2 }
    public static var bitCountPerPixel: Int { return 32 }
  }

  public struct Interleaved16Fx4: InitializableFromCGImage, StaticPixelFormat {
    public typealias ComponentType = Pixel_16F
    public static var channelCount: Int { return 4 }
    public static var bitCountPerComponent: Int { return 16 }
    public static var bitCountPerPixel: Int { return 64 }
  }

  public struct PlanarF: InitializableFromCGImage, StaticPixelFormat {
    public typealias ComponentType = Pixel_F
    public static var channelCount: Int { return 1 }
    public static var bitCountPerComponent: Int { return 32 }
    public static var bitCountPerPixel: Int { return 32 }
  }

  public struct InterleavedFx2: StaticPixelFormat {
    public typealias ComponentType = Pixel_F
    public static var channelCount: Int { return 2 }
    public static var bitCountPerPixel: Int { return 64 }
  }

  public struct InterleavedFx3: InitializableFromCGImage, StaticPixelFormat {
    public typealias ComponentType = Pixel_F
    public static var channelCount: Int { return 3 }
    public static var bitCountPerComponent: Int { return 32 }
    public static var bitCountPerPixel: Int { return 96 }
  }

  public struct InterleavedFx4: InitializableFromCGImage, StaticPixelFormat {
    public typealias ComponentType = Pixel_F
    public static var channelCount: Int { return 4 }
    public static var bitCountPerComponent: Int { return 32 }
    public static var bitCountPerPixel: Int { return 128 }
  }

  public struct Planar16U: StaticPixelFormat {
    public typealias ComponentType = Pixel_16U
    public static var channelCount: Int { return 1 }
    public static var bitCountPerPixel: Int { return 16 }
  }

  public struct Interleaved16Ux2: InitializableFromCGImage, StaticPixelFormat {
    public typealias ComponentType = Pixel_16U
    public static var channelCount: Int { return 2 }
    public static var bitCountPerComponent: Int { return 16 }
    public static var bitCountPerPixel: Int { return 32 }
  }

  public struct Interleaved16Ux4: InitializableFromCGImage, StaticPixelFormat {
    public typealias ComponentType = Pixel_16U
    public static var channelCount: Int { return 4 }
    public static var bitCountPerComponent: Int { return 16 }
    public static var bitCountPerPixel: Int { return 64 }
  }
}

// One pixel is converted by treating it as a row as wide as its channel count.
@usableFromInline internal func convert<Source, Destination>(
  src: Source, dest: inout Destination,
  convertFunc: (UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, vImage_Flags) -> Int,
  channelCount: Int
) {
  var source = src
  let width = vImagePixelCount(channelCount)
  withUnsafeMutableBytes(of: &source) { sourceBytes in
    withUnsafeMutableBytes(of: &dest) { destinationBytes in
      var sourceBuffer = vImage_Buffer(
        data: sourceBytes.baseAddress!, height: 1, width: width, rowBytes: sourceBytes.count)
      var destinationBuffer = vImage_Buffer(
        data: destinationBytes.baseAddress!, height: 1, width: width, rowBytes: destinationBytes.count)
      _ = convertFunc(&sourceBuffer, &destinationBuffer, 0)
    }
  }
}

extension vImage.Planar16F {
  public static func makePixel(_ source: Pixel_F) -> Pixel_16F {
    var result = Pixel_16F(0)
    convert(src: source, dest: &result, convertFunc: vImageConvert_PlanarFtoPlanar16F, channelCount: 1)
    return result
  }
}

extension vImage.Interleaved16Fx2 {
  public static func makePixel(_ source: Pixel_FF) -> Pixel_16F16F {
    var result = Pixel_16F16F(0, 0)
    convert(src: source, dest: &result, convertFunc: vImageConvert_PlanarFtoPlanar16F, channelCount: 2)
    return result
  }
}

extension vImage.Interleaved16Fx4 {
  public static func makePixel(_ source: Pixel_FFFF) -> Pixel_ARGB_16F {
    var result = Pixel_ARGB_16F(0, 0, 0, 0)
    convert(src: source, dest: &result, convertFunc: vImageConvert_PlanarFtoPlanar16F, channelCount: 4)
    return result
  }
}

extension vImage.PlanarF {
  public static func makePixel(_ source: Pixel_16F) -> Pixel_F {
    var result = Pixel_F(0)
    convert(src: source, dest: &result, convertFunc: vImageConvert_Planar16FtoPlanarF, channelCount: 1)
    return result
  }
}

extension vImage.InterleavedFx2 {
  public static func makePixel(_ source: Pixel_16F16F) -> Pixel_FF {
    var result = Pixel_FF(0, 0)
    convert(src: source, dest: &result, convertFunc: vImageConvert_Planar16FtoPlanarF, channelCount: 2)
    return result
  }
}

extension vImage.InterleavedFx4 {
  public static func makePixel(_ source: Pixel_ARGB_16F) -> Pixel_FFFF {
    var result = Pixel_FFFF(0, 0, 0, 0)
    convert(src: source, dest: &result, convertFunc: vImageConvert_Planar16FtoPlanarF, channelCount: 4)
    return result
  }
}
