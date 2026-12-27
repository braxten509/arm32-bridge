// Shearing, affine warps and perspective warps of pictures
//
// Used by games that draw slanted or tilted copies of a picture.
// Uses the pixel buffers and the C vImage warp calls.
//
// Main parts, in order: the shared helpers, shearing, affine warps, perspective warps.

import CoreGraphics

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  @usableFromInline internal typealias ShearFunc<BG> = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, vImagePixelCount, vImagePixelCount, Float, Float,
    ResamplingFilter, BG, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal typealias ShearFuncD<BG> = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, vImagePixelCount, vImagePixelCount, Double, Double,
    ResamplingFilter, BG, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal func _shear<T: StaticPixelFormat, BG>(
    direction: vImage.ShearDirection, translate: Float, slope: Float, resamplingFilter: ResamplingFilter,
    destination: vImage.PixelBuffer<T>, backgroundColor: BG?, nullBackgroundColor: BG,
    verticalShearFunc: ShearFunc<BG>, horizontalShearFunc: ShearFunc<BG>, useFloat16Accumulator: Bool = false
  ) {
    var source = planes[0]
    var target = destination.planes[0]
    let color = backgroundColor ?? nullBackgroundColor
    let flags = fillFlags(backgroundColor != nil, useFloat16Accumulator: useFloat16Accumulator)
    let shear = direction == .vertical ? verticalShearFunc : horizontalShearFunc
    withExtendedLifetime((owners, destination.owners)) {
      _ = shear(&source, &target, 0, 0, translate, slope, resamplingFilter, color, flags)
    }
  }

  @usableFromInline internal func _shearD<T: StaticPixelFormat, BG>(
    direction: vImage.ShearDirection, translate: Double, slope: Double, resamplingFilter: ResamplingFilter,
    destination: vImage.PixelBuffer<T>, backgroundColor: BG?, nullBackgroundColor: BG,
    verticalShearFunc: ShearFuncD<BG>, horizontalShearFunc: ShearFuncD<BG>, useFloat16Accumulator: Bool = false
  ) {
    var source = planes[0]
    var target = destination.planes[0]
    let color = backgroundColor ?? nullBackgroundColor
    let flags = fillFlags(backgroundColor != nil, useFloat16Accumulator: useFloat16Accumulator)
    let shear = direction == .vertical ? verticalShearFunc : horizontalShearFunc
    withExtendedLifetime((owners, destination.owners)) {
      _ = shear(&source, &target, 0, 0, translate, slope, resamplingFilter, color, flags)
    }
  }

  @usableFromInline internal typealias AffineWarpFunc<BG> = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UnsafeMutableRawPointer?,
    UnsafePointer<vImage_CGAffineTransform>, BG, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal typealias AffineWarpFuncD<BG> = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UnsafeMutableRawPointer?,
    UnsafePointer<vImage_AffineTransform_Double>, BG, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal func _affineWarp<BG>(
    _ transform: CGAffineTransform, destination: vImage.PixelBuffer<Format>, backgroundColor: BG?,
    nullBackgroundColor: BG, affineWarpFunc: AffineWarpFunc<BG>
  ) {
    var source = planes[0]
    var target = destination.planes[0]
    var matrix = vImage_CGAffineTransform(
      a: transform.a, b: transform.b, c: transform.c, d: transform.d, tx: transform.tx, ty: transform.ty)
    let color = backgroundColor ?? nullBackgroundColor
    withExtendedLifetime((owners, destination.owners)) {
      _ = affineWarpFunc(&source, &target, nil, &matrix, color, fillFlags(backgroundColor != nil))
    }
  }

  @usableFromInline internal func _affineWarpD<BG>(
    _ transform: CGAffineTransform, destination: vImage.PixelBuffer<Format>, backgroundColor: BG?,
    nullBackgroundColor: BG, affineWarpFunc: AffineWarpFuncD<BG>, useFloat16Accumulator: Bool = false
  ) {
    var source = planes[0]
    var target = destination.planes[0]
    var matrix = vImage_AffineTransform_Double(
      a: transform.a, b: transform.b, c: transform.c, d: transform.d, tx: transform.tx, ty: transform.ty)
    let color = backgroundColor ?? nullBackgroundColor
    let flags = fillFlags(backgroundColor != nil, useFloat16Accumulator: useFloat16Accumulator)
    withExtendedLifetime((owners, destination.owners)) {
      _ = affineWarpFunc(&source, &target, nil, &matrix, color, flags)
    }
  }

  func warp<Color>(
    _ transform: vImage_PerpsectiveTransform, interpolation: vImage_PerpsectiveTransform.Interpolation,
    color: Color, destination: vImage.PixelBuffer<Format>,
    _ call: (
      UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_PerpsectiveTransform>,
      vImage_WarpInterpolation, Color, vImage_Flags
    ) -> vImage_Error
  ) {
    var source = planes[0]
    var target = destination.planes[0]
    var matrix = transform
    withExtendedLifetime((owners, destination.owners)) {
      _ = call(&source, &target, &matrix, interpolation.vImageWarpInterpolation, color, fillFlags(true))
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x2 {
  public func shear(
    direction: vImage.ShearDirection, translate: Float, slope: Float, resamplingFilter: ResamplingFilter,
    backgroundColor: Pixel_88? = (0, 0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_88 = (0, 0)
    _shear(
      direction: direction, translate: translate, slope: slope, resamplingFilter: resamplingFilter,
      destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      verticalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: UInt8.self) {
          vImageVerticalShear_CbCr8(source, target, x, y, move, slant, filter, $0, flags)
        }
      },
      horizontalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: UInt8.self) {
          vImageHorizontalShear_CbCr8(source, target, x, y, move, slant, filter, $0, flags)
        }
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16U {
  public func shear(
    direction: vImage.ShearDirection, translate: Float, slope: Float, resamplingFilter: ResamplingFilter,
    backgroundColor: Pixel_16U? = Pixel_16U(0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_16U = Pixel_16U(0)
    _shear(
      direction: direction, translate: translate, slope: slope, resamplingFilter: resamplingFilter,
      destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      verticalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        vImageVerticalShear_Planar16U(source, target, x, y, move, slant, filter, color, flags)
      },
      horizontalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        vImageHorizontalShear_Planar16U(source, target, x, y, move, slant, filter, color, flags)
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux2 {
  public func shear<T>(
    direction: vImage.ShearDirection, translate: T, slope: T, resamplingFilter: ResamplingFilter,
    backgroundColor: Pixel_16U16U? = (0, 0),
    destination: vImage.PixelBuffer<Format>
  ) where T: BinaryFloatingPoint {
    let empty: Pixel_16U16U = (0, 0)
    _shearD(
      direction: direction, translate: Double(translate), slope: Double(slope), resamplingFilter: resamplingFilter,
      destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      verticalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: UInt16.self) {
          vImageVerticalShearD_CbCr16U(source, target, x, y, move, slant, filter, $0, flags)
        }
      },
      horizontalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: UInt16.self) {
          vImageHorizontalShearD_CbCr16U(source, target, x, y, move, slant, filter, $0, flags)
        }
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func shear<T>(
    direction: vImage.ShearDirection, translate: T, slope: T, resamplingFilter: ResamplingFilter,
    backgroundColor: Pixel_8? = Pixel_8(0),
    destination: vImage.PixelBuffer<Format>
  ) where T: BinaryFloatingPoint {
    let empty: Pixel_8 = Pixel_8(0)
    _shearD(
      direction: direction, translate: Double(translate), slope: Double(slope), resamplingFilter: resamplingFilter,
      destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      verticalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        vImageVerticalShearD_Planar8(source, target, x, y, move, slant, filter, color, flags)
      },
      horizontalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        vImageHorizontalShearD_Planar8(source, target, x, y, move, slant, filter, color, flags)
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16F {
  public func shear<T>(
    direction: vImage.ShearDirection, translate: T, slope: T, resamplingFilter: ResamplingFilter,
    backgroundColor: Pixel_16F? = Pixel_16F(0),
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) where T: BinaryFloatingPoint {
    let empty: Pixel_16F = Pixel_16F(0)
    _shearD(
      direction: direction, translate: Double(translate), slope: Double(slope), resamplingFilter: resamplingFilter,
      destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      verticalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        vImageVerticalShearD_Planar16F(source, target, x, y, move, slant, filter, color, flags)
      },
      horizontalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        vImageHorizontalShearD_Planar16F(source, target, x, y, move, slant, filter, color, flags)
      }, useFloat16Accumulator: useFloat16Accumulator)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx2 {
  public func shear<T>(
    direction: vImage.ShearDirection, translate: T, slope: T, resamplingFilter: ResamplingFilter,
    backgroundColor: Pixel_16F16F? = (0, 0),
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) where T: BinaryFloatingPoint {
    let empty: Pixel_16F16F = (0, 0)
    _shearD(
      direction: direction, translate: Double(translate), slope: Double(slope), resamplingFilter: resamplingFilter,
      destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      verticalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: Pixel_16F.self) {
          vImageVerticalShearD_CbCr16F(source, target, x, y, move, slant, filter, $0, flags)
        }
      },
      horizontalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: Pixel_16F.self) {
          vImageHorizontalShearD_CbCr16F(source, target, x, y, move, slant, filter, $0, flags)
        }
      }, useFloat16Accumulator: useFloat16Accumulator)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func shear<T>(
    direction: vImage.ShearDirection, translate: T, slope: T, resamplingFilter: ResamplingFilter,
    backgroundColor: Pixel_8888? = (0, 0, 0, 0),
    destination: vImage.PixelBuffer<Format>
  ) where T: BinaryFloatingPoint {
    let empty: Pixel_8888 = (0, 0, 0, 0)
    _shearD(
      direction: direction, translate: Double(translate), slope: Double(slope), resamplingFilter: resamplingFilter,
      destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      verticalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: UInt8.self) {
          vImageVerticalShearD_ARGB8888(source, target, x, y, move, slant, filter, $0, flags)
        }
      },
      horizontalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: UInt8.self) {
          vImageHorizontalShearD_ARGB8888(source, target, x, y, move, slant, filter, $0, flags)
        }
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx4 {
  public func shear<T>(
    direction: vImage.ShearDirection, translate: T, slope: T, resamplingFilter: ResamplingFilter,
    backgroundColor: Pixel_ARGB_16F? = (0, 0, 0, 0),
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) where T: BinaryFloatingPoint {
    let empty: Pixel_ARGB_16F = (0, 0, 0, 0)
    _shearD(
      direction: direction, translate: Double(translate), slope: Double(slope), resamplingFilter: resamplingFilter,
      destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      verticalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: Pixel_16F.self) {
          vImageVerticalShearD_ARGB16F(source, target, x, y, move, slant, filter, $0, flags)
        }
      },
      horizontalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: Pixel_16F.self) {
          vImageHorizontalShearD_ARGB16F(source, target, x, y, move, slant, filter, $0, flags)
        }
      }, useFloat16Accumulator: useFloat16Accumulator)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func shear<T>(
    direction: vImage.ShearDirection, translate: T, slope: T, resamplingFilter: ResamplingFilter,
    backgroundColor: Pixel_ARGB_16U? = (0, 0, 0, 0),
    destination: vImage.PixelBuffer<Format>
  ) where T: BinaryFloatingPoint {
    let empty: Pixel_ARGB_16U = (0, 0, 0, 0)
    _shearD(
      direction: direction, translate: Double(translate), slope: Double(slope), resamplingFilter: resamplingFilter,
      destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      verticalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: UInt16.self) {
          vImageVerticalShearD_ARGB16U(source, target, x, y, move, slant, filter, $0, flags)
        }
      },
      horizontalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: UInt16.self) {
          vImageHorizontalShearD_ARGB16U(source, target, x, y, move, slant, filter, $0, flags)
        }
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func shear<T>(
    direction: vImage.ShearDirection, translate: T, slope: T, resamplingFilter: ResamplingFilter,
    backgroundColor: Pixel_F? = Pixel_F(0),
    destination: vImage.PixelBuffer<Format>
  ) where T: BinaryFloatingPoint {
    let empty: Pixel_F = Pixel_F(0)
    _shearD(
      direction: direction, translate: Double(translate), slope: Double(slope), resamplingFilter: resamplingFilter,
      destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      verticalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        vImageVerticalShearD_PlanarF(source, target, x, y, move, slant, filter, color, flags)
      },
      horizontalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        vImageHorizontalShearD_PlanarF(source, target, x, y, move, slant, filter, color, flags)
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func shear<T>(
    direction: vImage.ShearDirection, translate: T, slope: T, resamplingFilter: ResamplingFilter,
    backgroundColor: Pixel_FFFF? = (0, 0, 0, 0),
    destination: vImage.PixelBuffer<Format>
  ) where T: BinaryFloatingPoint {
    let empty: Pixel_FFFF = (0, 0, 0, 0)
    _shearD(
      direction: direction, translate: Double(translate), slope: Double(slope), resamplingFilter: resamplingFilter,
      destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      verticalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: Float.self) {
          vImageVerticalShearD_ARGBFFFF(source, target, x, y, move, slant, filter, $0, flags)
        }
      },
      horizontalShearFunc: { source, target, x, y, move, slant, filter, color, flags in
        withChannels(color, of: Float.self) {
          vImageHorizontalShearD_ARGBFFFF(source, target, x, y, move, slant, filter, $0, flags)
        }
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func transform(
    _ transform: CGAffineTransform, backgroundColor: Pixel_8? = Pixel_8(0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_8 = Pixel_8(0)
    _affineWarp(
      transform, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      affineWarpFunc: { source, target, scratch, matrix, color, flags in
        vImageAffineWarpCG_Planar8(source, target, scratch, matrix, color, flags)
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16F {
  public func transform(
    _ transform: CGAffineTransform, backgroundColor: Pixel_16F? = Pixel_16F(0),
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_16F = Pixel_16F(0)
    _affineWarpD(
      transform, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      affineWarpFunc: { source, target, scratch, matrix, color, flags in
        vImageAffineWarpD_Planar16F(source, target, scratch, matrix, color, flags)
      }, useFloat16Accumulator: useFloat16Accumulator)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx2 {
  public func transform(
    _ transform: CGAffineTransform, backgroundColor: Pixel_16F16F? = (0, 0),
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_16F16F = (0, 0)
    _affineWarpD(
      transform, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      affineWarpFunc: { source, target, scratch, matrix, color, flags in
        withChannels(color, of: Pixel_16F.self) {
          vImageAffineWarpD_CbCr16F(source, target, scratch, matrix, $0, flags)
        }
      }, useFloat16Accumulator: useFloat16Accumulator)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx4 {
  public func transform(
    _ transform: CGAffineTransform, backgroundColor: Pixel_ARGB_16F? = (0, 0, 0, 0),
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_ARGB_16F = (0, 0, 0, 0)
    _affineWarpD(
      transform, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      affineWarpFunc: { source, target, scratch, matrix, color, flags in
        withChannels(color, of: Pixel_16F.self) {
          vImageAffineWarpD_ARGB16F(source, target, scratch, matrix, $0, flags)
        }
      }, useFloat16Accumulator: useFloat16Accumulator)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func transform(
    _ transform: CGAffineTransform, backgroundColor: Pixel_8888? = (0, 0, 0, 0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_8888 = (0, 0, 0, 0)
    _affineWarp(
      transform, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      affineWarpFunc: { source, target, scratch, matrix, color, flags in
        withChannels(color, of: UInt8.self) {
          vImageAffineWarpCG_ARGB8888(source, target, scratch, matrix, $0, flags)
        }
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func transform(
    _ transform: CGAffineTransform, backgroundColor: Pixel_ARGB_16U? = (0, 0, 0, 0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_ARGB_16U = (0, 0, 0, 0)
    _affineWarp(
      transform, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      affineWarpFunc: { source, target, scratch, matrix, color, flags in
        withChannels(color, of: UInt16.self) {
          vImageAffineWarpCG_ARGB16U(source, target, scratch, matrix, $0, flags)
        }
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func transform(
    _ transform: CGAffineTransform, backgroundColor: Pixel_F? = Pixel_F(0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_F = Pixel_F(0)
    _affineWarp(
      transform, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      affineWarpFunc: { source, target, scratch, matrix, color, flags in
        vImageAffineWarpCG_PlanarF(source, target, scratch, matrix, color, flags)
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func transform(
    _ transform: CGAffineTransform, backgroundColor: Pixel_FFFF? = (0, 0, 0, 0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_FFFF = (0, 0, 0, 0)
    _affineWarp(
      transform, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      affineWarpFunc: { source, target, scratch, matrix, color, flags in
        withChannels(color, of: Float.self) {
          vImageAffineWarpCG_ARGBFFFF(source, target, scratch, matrix, $0, flags)
        }
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func transform(
    _ transform: vImage_PerpsectiveTransform, interpolation: vImage_PerpsectiveTransform.Interpolation,
    backgroundColor: Pixel_8, destination: vImage.PixelBuffer<Format>
  ) {
    warp(
        transform, interpolation: interpolation, color: backgroundColor, destination: destination
    ) { source, target, matrix, mode, color, flags in
        vImagePerspectiveWarp_Planar8(source, target, nil, matrix, mode, color, flags)
      }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16F {
  public func transform(
    _ transform: vImage_PerpsectiveTransform, interpolation: vImage_PerpsectiveTransform.Interpolation,
    backgroundColor: Pixel_16F, destination: vImage.PixelBuffer<Format>
  ) {
    warp(
        transform, interpolation: interpolation, color: backgroundColor, destination: destination
    ) { source, target, matrix, mode, color, flags in
        vImagePerspectiveWarp_Planar16F(source, target, nil, matrix, mode, color, flags)
      }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16U {
  public func transform(
    _ transform: vImage_PerpsectiveTransform, interpolation: vImage_PerpsectiveTransform.Interpolation,
    backgroundColor: Pixel_16U, destination: vImage.PixelBuffer<Format>
  ) {
    warp(
        transform, interpolation: interpolation, color: backgroundColor, destination: destination
    ) { source, target, matrix, mode, color, flags in
        vImagePerspectiveWarp_Planar16U(source, target, nil, matrix, mode, color, flags)
      }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func transform(
    _ transform: vImage_PerpsectiveTransform, interpolation: vImage_PerpsectiveTransform.Interpolation,
    backgroundColor: Pixel_8888, destination: vImage.PixelBuffer<Format>
  ) {
    warp(
        transform, interpolation: interpolation, color: backgroundColor, destination: destination
    ) { source, target, matrix, mode, color, flags in
        withChannels(color, of: UInt8.self) {
          vImagePerspectiveWarp_ARGB8888(source, target, nil, matrix, mode, $0, flags)
        }
      }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx4 {
  public func transform(
    _ transform: vImage_PerpsectiveTransform, interpolation: vImage_PerpsectiveTransform.Interpolation,
    backgroundColor: Pixel_ARGB_16F, destination: vImage.PixelBuffer<Format>
  ) {
    warp(
        transform, interpolation: interpolation, color: backgroundColor, destination: destination
    ) { source, target, matrix, mode, color, flags in
        withChannels(color, of: Pixel_16F.self) {
          vImagePerspectiveWarp_ARGB16F(source, target, nil, matrix, mode, $0, flags)
        }
      }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func transform(
    _ transform: vImage_PerpsectiveTransform, interpolation: vImage_PerpsectiveTransform.Interpolation,
    backgroundColor: Pixel_ARGB_16U, destination: vImage.PixelBuffer<Format>
  ) {
    warp(
        transform, interpolation: interpolation, color: backgroundColor, destination: destination
    ) { source, target, matrix, mode, color, flags in
        withChannels(color, of: UInt16.self) {
          vImagePerspectiveWarp_ARGB16U(source, target, nil, matrix, mode, $0, flags)
        }
      }
  }
}
