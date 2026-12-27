// Quarter turns, free turns, mirrors and resizing of pictures
//
// Used by games that prepare or rotate textures and camera frames.
// Uses the pixel buffers and the C vImage geometry calls.
//
// Main parts, in order: the shared helpers, turning, mirroring, resizing.

// A several channel color is a tuple here and a pointer to its first channel in C.
func withChannels<Color, Number, Result>(
  _ color: Color, of type: Number.Type, _ body: (UnsafeMutablePointer<Number>) -> Result
) -> Result {
  var copy = color
  return withUnsafeMutableBytes(of: &copy) { body($0.baseAddress!.assumingMemoryBound(to: Number.self)) }
}

// Without a background color the edge pixels are repeated outward.
func fillFlags(_ hasColor: Bool, useFloat16Accumulator: Bool = false) -> vImage_Flags {
  let fill: vImage.Options = hasColor ? .backgroundColorFill : .imageExtend
  return fill.rawValue | accumulatorFlags(useFloat16Accumulator)
}

func accumulatorFlags(_ useFloat16Accumulator: Bool) -> vImage_Flags {
  return useFloat16Accumulator ? 4096 : 0
}

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  @usableFromInline internal typealias RotateFunc<BG> = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UnsafeMutableRawPointer?, Float, BG, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal typealias Rotate90Func<BG> = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UInt8, BG, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal func _rotate<T: StaticPixelFormat, BG>(
    _ rotation: vImage.Rotation, destination: vImage.PixelBuffer<T>, backgroundColor: BG?, nullBackgroundColor: BG,
    rotateFunc: RotateFunc<BG>, rotate90Func: Rotate90Func<BG>, useFloat16Accumulator: Bool = false
  ) {
    var source = planes[0]
    var target = destination.planes[0]
    let color = backgroundColor ?? nullBackgroundColor
    let flags = fillFlags(backgroundColor != nil, useFloat16Accumulator: useFloat16Accumulator)
    withExtendedLifetime((owners, destination.owners)) {
      if let turns = rotation.quarterTurns {
        _ = rotate90Func(&source, &target, turns, color, flags)
      } else {
        _ = rotateFunc(&source, &target, nil, rotation.radians, color, flags)
      }
    }
  }

  @usableFromInline internal func _reflect(
    reflectFunc: (UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, vImage_Flags) -> vImage_Error,
    destination: vImage.PixelBuffer<Format>
  ) {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    var target = destination.planes[0]
    _ = withExtendedLifetime((owners, destination.owners)) { reflectFunc(&source, &target, 0) }
  }

  func resize(into destination: vImage.PixelBuffer<Format>, flags: vImage_Flags, _ scale: (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UnsafeMutableRawPointer?, vImage_Flags
  ) -> vImage_Error) {
    var source = planes[0]
    var target = destination.planes[0]
    _ = withExtendedLifetime((owners, destination.owners)) { scale(&source, &target, nil, flags) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func rotate(
    _ rotation: vImage.Rotation, backgroundColor: Pixel_8? = Pixel_8(0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_8 = Pixel_8(0)
    _rotate(
      rotation, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      rotateFunc: { source, target, scratch, angle, color, flags in
        vImageRotate_Planar8(source, target, scratch, angle, color, flags)
      },
      rotate90Func: { source, target, turns, color, flags in
        vImageRotate90_Planar8(source, target, turns, color, flags)
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func rotate(
    _ rotation: vImage.Rotation, backgroundColor: Pixel_8888? = (0, 0, 0, 0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_8888 = (0, 0, 0, 0)
    _rotate(
      rotation, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      rotateFunc: { source, target, scratch, angle, color, flags in
        withChannels(color, of: UInt8.self) {
          vImageRotate_ARGB8888(source, target, scratch, angle, $0, flags)
        }
      },
      rotate90Func: { source, target, turns, color, flags in
        withChannels(color, of: UInt8.self) {
          vImageRotate90_ARGB8888(source, target, turns, $0, flags)
        }
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func rotate(
    _ rotation: vImage.Rotation, backgroundColor: Pixel_ARGB_16U? = (0, 0, 0, 0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_ARGB_16U = (0, 0, 0, 0)
    _rotate(
      rotation, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      rotateFunc: { source, target, scratch, angle, color, flags in
        withChannels(color, of: UInt16.self) {
          vImageRotate_ARGB16U(source, target, scratch, angle, $0, flags)
        }
      },
      rotate90Func: { source, target, turns, color, flags in
        withChannels(color, of: UInt16.self) {
          vImageRotate90_ARGB16U(source, target, turns, $0, flags)
        }
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func rotate(
    _ rotation: vImage.Rotation, backgroundColor: Pixel_FFFF? = (0, 0, 0, 0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_FFFF = (0, 0, 0, 0)
    _rotate(
      rotation, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      rotateFunc: { source, target, scratch, angle, color, flags in
        withChannels(color, of: Float.self) {
          vImageRotate_ARGBFFFF(source, target, scratch, angle, $0, flags)
        }
      },
      rotate90Func: { source, target, turns, color, flags in
        withChannels(color, of: Float.self) {
          vImageRotate90_ARGBFFFF(source, target, turns, $0, flags)
        }
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func rotate(
    _ rotation: vImage.Rotation, backgroundColor: Pixel_F? = Pixel_F(0),
    destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_F = Pixel_F(0)
    _rotate(
      rotation, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      rotateFunc: { source, target, scratch, angle, color, flags in
        vImageRotate_PlanarF(source, target, scratch, angle, color, flags)
      },
      rotate90Func: { source, target, turns, color, flags in
        vImageRotate90_PlanarF(source, target, turns, color, flags)
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16F {
  public func rotate(
    _ rotation: vImage.Rotation, backgroundColor: Pixel_16F? = Pixel_16F(0),
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_16F = Pixel_16F(0)
    _rotate(
      rotation, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      rotateFunc: { source, target, scratch, angle, color, flags in
        vImageRotate_Planar16F(source, target, scratch, angle, color, flags)
      },
      rotate90Func: { source, target, turns, color, flags in
        vImageRotate90_Planar16F(source, target, turns, color, flags)
      }, useFloat16Accumulator: useFloat16Accumulator)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx2 {
  public func rotate(
    _ rotation: vImage.Rotation, backgroundColor: Pixel_16F16F? = (0, 0),
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_16F16F = (0, 0)
    _rotate(
      rotation, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      rotateFunc: { source, target, scratch, angle, color, flags in
        withChannels(color, of: Pixel_16F.self) {
          vImageRotate_CbCr16F(source, target, scratch, angle, $0, flags)
        }
      },
      rotate90Func: { source, target, turns, color, flags in
        withChannels(color, of: Pixel_16F.self) {
          vImageRotate90_CbCr16F(source, target, turns, $0, flags)
        }
      }, useFloat16Accumulator: useFloat16Accumulator)
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx4 {
  public func rotate(
    _ rotation: vImage.Rotation, backgroundColor: Pixel_ARGB_16F? = (0, 0, 0, 0),
    useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>
  ) {
    let empty: Pixel_ARGB_16F = (0, 0, 0, 0)
    _rotate(
      rotation, destination: destination, backgroundColor: backgroundColor, nullBackgroundColor: empty,
      rotateFunc: { source, target, scratch, angle, color, flags in
        withChannels(color, of: Pixel_16F.self) {
          vImageRotate_ARGB16F(source, target, scratch, angle, $0, flags)
        }
      },
      rotate90Func: { source, target, turns, color, flags in
        withChannels(color, of: Pixel_16F.self) {
          vImageRotate90_ARGB16F(source, target, turns, $0, flags)
        }
      }, useFloat16Accumulator: useFloat16Accumulator)
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func reflect(over axis: vImage.ReflectionAxis, destination: vImage.PixelBuffer<Format>) {
    switch axis {
    case .vertical: _reflect(reflectFunc: { vImageHorizontalReflect_Planar8($0, $1, $2) }, destination: destination)
    case .horizontal: _reflect(reflectFunc: { vImageVerticalReflect_Planar8($0, $1, $2) }, destination: destination)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16F {
  public func reflect(over axis: vImage.ReflectionAxis, destination: vImage.PixelBuffer<Format>) {
    switch axis {
    case .vertical: _reflect(reflectFunc: { vImageHorizontalReflect_Planar16F($0, $1, $2) }, destination: destination)
    case .horizontal: _reflect(reflectFunc: { vImageVerticalReflect_Planar16F($0, $1, $2) }, destination: destination)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx2 {
  public func reflect(over axis: vImage.ReflectionAxis, destination: vImage.PixelBuffer<Format>) {
    switch axis {
    case .vertical: _reflect(reflectFunc: { vImageHorizontalReflect_CbCr16F($0, $1, $2) }, destination: destination)
    case .horizontal: _reflect(reflectFunc: { vImageVerticalReflect_CbCr16F($0, $1, $2) }, destination: destination)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx4 {
  public func reflect(over axis: vImage.ReflectionAxis, destination: vImage.PixelBuffer<Format>) {
    switch axis {
    case .vertical: _reflect(reflectFunc: { vImageHorizontalReflect_ARGB16F($0, $1, $2) }, destination: destination)
    case .horizontal: _reflect(reflectFunc: { vImageVerticalReflect_ARGB16F($0, $1, $2) }, destination: destination)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func reflect(over axis: vImage.ReflectionAxis, destination: vImage.PixelBuffer<Format>) {
    switch axis {
    case .vertical: _reflect(reflectFunc: { vImageHorizontalReflect_ARGB8888($0, $1, $2) }, destination: destination)
    case .horizontal: _reflect(reflectFunc: { vImageVerticalReflect_ARGB8888($0, $1, $2) }, destination: destination)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func reflect(over axis: vImage.ReflectionAxis, destination: vImage.PixelBuffer<Format>) {
    switch axis {
    case .vertical: _reflect(reflectFunc: { vImageHorizontalReflect_ARGB16U($0, $1, $2) }, destination: destination)
    case .horizontal: _reflect(reflectFunc: { vImageVerticalReflect_ARGB16U($0, $1, $2) }, destination: destination)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func reflect(over axis: vImage.ReflectionAxis, destination: vImage.PixelBuffer<Format>) {
    switch axis {
    case .vertical: _reflect(reflectFunc: { vImageHorizontalReflect_PlanarF($0, $1, $2) }, destination: destination)
    case .horizontal: _reflect(reflectFunc: { vImageVerticalReflect_PlanarF($0, $1, $2) }, destination: destination)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func reflect(over axis: vImage.ReflectionAxis, destination: vImage.PixelBuffer<Format>) {
    switch axis {
    case .vertical: _reflect(reflectFunc: { vImageHorizontalReflect_ARGBFFFF($0, $1, $2) }, destination: destination)
    case .horizontal: _reflect(reflectFunc: { vImageVerticalReflect_ARGBFFFF($0, $1, $2) }, destination: destination)
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func scale(destination: vImage.PixelBuffer<Format>) {
    resize(into: destination, flags: 0) { vImageScale_Planar8($0, $1, $2, $3) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16F {
  public func scale(useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>) {
    resize(
        into: destination, flags: accumulatorFlags(useFloat16Accumulator)
    ) { vImageScale_Planar16F($0, $1, $2, $3) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x2 {
  public func scale(destination: vImage.PixelBuffer<Format>) {
    resize(into: destination, flags: 0) { vImageScale_CbCr8($0, $1, $2, $3) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx2 {
  public func scale(useFloat16Accumulator: Bool = false, destination: vImage.PixelBuffer<Format>) {
    resize(into: destination, flags: accumulatorFlags(useFloat16Accumulator)) { vImageScale_CbCr16F($0, $1, $2, $3) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func scale(destination: vImage.PixelBuffer<Format>) {
    resize(into: destination, flags: 0) { vImageScale_ARGB8888($0, $1, $2, $3) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx4 {
  public func scale(useFloat16Accumulator: Bool, destination: vImage.PixelBuffer<Format>) {
    resize(into: destination, flags: accumulatorFlags(useFloat16Accumulator)) { vImageScale_ARGB16F($0, $1, $2, $3) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar16U {
  public func scale(destination: vImage.PixelBuffer<Format>) {
    resize(into: destination, flags: 0) { vImageScale_Planar16U($0, $1, $2, $3) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux2 {
  public func scale(destination: vImage.PixelBuffer<Format>) {
    resize(into: destination, flags: 0) { vImageScale_CbCr16U($0, $1, $2, $3) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func scale(destination: vImage.PixelBuffer<Format>) {
    resize(into: destination, flags: 0) { vImageScale_ARGB16U($0, $1, $2, $3) }
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func scale(destination: vImage.PixelBuffer<Format>) {
    resize(into: destination, flags: 0) { vImageScale_PlanarF($0, $1, $2, $3) }
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func scale(destination: vImage.PixelBuffer<Format>) {
    resize(into: destination, flags: 0) { vImageScale_ARGBFFFF($0, $1, $2, $3) }
  }
}
