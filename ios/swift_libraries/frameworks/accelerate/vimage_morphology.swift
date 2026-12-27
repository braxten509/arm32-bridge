// Growing and shrinking bright areas: dilate, erode, maximize and minimize
//
// Used by games that clean up masks or thicken outlines.
// Uses the pixel buffers and the C vImage morphology calls.
//
// Main parts, in order: the operations, the shared helper, byte pictures, float pictures.

extension vImage {
  public typealias StructuringElement = vImage.ConvolutionKernel2D

  public enum MorphologyOperation<ComponentType> {
    case maximize(kernelSize: Size)
    case minimize(kernelSize: Size)
    case dilate(structuringElement: ConvolutionKernel2D<ComponentType>)
    case erode(structuringElement: ConvolutionKernel2D<ComponentType>)

    public var structuringElement: ConvolutionKernel2D<ComponentType>? {
      switch self {
      case .dilate(let element), .erode(let element): return element
      case .maximize, .minimize: return nil
      }
    }

    public var width: vImagePixelCount {
      switch self {
      case .maximize(let size), .minimize(let size): return vImagePixelCount(size.width)
      case .dilate(let element), .erode(let element): return element.width
      }
    }

    public var height: vImagePixelCount {
      switch self {
      case .maximize(let size), .minimize(let size): return vImagePixelCount(size.height)
      case .dilate(let element), .erode(let element): return element.height
      }
    }
  }
}

extension vImage.PixelBuffer where Format: StaticPixelFormat {
  @usableFromInline internal typealias MorphologyErodeDilateFunc<T> = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, vImagePixelCount, vImagePixelCount,
    UnsafePointer<T>, vImagePixelCount, vImagePixelCount, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal typealias MorphologyMinMaxFunc = (
    UnsafePointer<vImage_Buffer>, UnsafePointer<vImage_Buffer>, UnsafeMutableRawPointer?, vImagePixelCount,
    vImagePixelCount, vImagePixelCount, vImagePixelCount, vImage_Flags
  ) -> vImage_Error

  @usableFromInline internal func _applyMorphology<T: StaticPixelFormat, U>(
    operation: vImage.MorphologyOperation<U>, destination: vImage.PixelBuffer<T>,
    erodeFunc: MorphologyErodeDilateFunc<U>, dilateFunc: MorphologyErodeDilateFunc<U>,
    minFunc: MorphologyMinMaxFunc, maxFunc: MorphologyMinMaxFunc
  ) where U == T.ComponentType {
    precondition(size == destination.size, "Source and destination buffer must be the same size.")
    var source = planes[0]
    var target = destination.planes[0]
    precondition(pixelData(source) != pixelData(target), "Source and destination must be different memory.")
    let rows = operation.height
    let columns = operation.width
    withExtendedLifetime((owners, destination.owners)) {
      switch operation {
      case .maximize: _ = maxFunc(&source, &target, nil, 0, 0, rows, columns, 0)
      case .minimize: _ = minFunc(&source, &target, nil, 0, 0, rows, columns, 0)
      case .dilate(let element): _ = dilateFunc(&source, &target, 0, 0, element.values, rows, columns, 0)
      case .erode(let element): _ = erodeFunc(&source, &target, 0, 0, element.values, rows, columns, 0)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func applyMorphology(
    operation: vImage.MorphologyOperation<Pixel_8>, destination: vImage.PixelBuffer<Format>
  ) {
    _applyMorphology(
      operation: operation, destination: destination,
      erodeFunc: { source, target, x, y, element, rows, columns, flags in
        vImageErode_Planar8(source, target, x, y, element, rows, columns, flags)
      },
      dilateFunc: { source, target, x, y, element, rows, columns, flags in
        vImageDilate_Planar8(source, target, x, y, element, rows, columns, flags)
      },
      minFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMin_Planar8(source, target, scratch, x, y, rows, columns, flags)
      },
      maxFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMax_Planar8(source, target, scratch, x, y, rows, columns, flags)
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func applyMorphology(
    operation: vImage.MorphologyOperation<Pixel_8>, destination: vImage.PixelBuffer<Format>
  ) {
    _applyMorphology(
      operation: operation, destination: destination,
      erodeFunc: { source, target, x, y, element, rows, columns, flags in
        vImageErode_ARGB8888(source, target, x, y, element, rows, columns, flags)
      },
      dilateFunc: { source, target, x, y, element, rows, columns, flags in
        vImageDilate_ARGB8888(source, target, x, y, element, rows, columns, flags)
      },
      minFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMin_ARGB8888(source, target, scratch, x, y, rows, columns, flags)
      },
      maxFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMax_ARGB8888(source, target, scratch, x, y, rows, columns, flags)
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func applyMorphology(
    operation: vImage.MorphologyOperation<Pixel_F>, destination: vImage.PixelBuffer<Format>
  ) {
    _applyMorphology(
      operation: operation, destination: destination,
      erodeFunc: { source, target, x, y, element, rows, columns, flags in
        vImageErode_PlanarF(source, target, x, y, element, rows, columns, flags)
      },
      dilateFunc: { source, target, x, y, element, rows, columns, flags in
        vImageDilate_PlanarF(source, target, x, y, element, rows, columns, flags)
      },
      minFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMin_PlanarF(source, target, scratch, x, y, rows, columns, flags)
      },
      maxFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMax_PlanarF(source, target, scratch, x, y, rows, columns, flags)
      })
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func applyMorphology(
    operation: vImage.MorphologyOperation<Pixel_F>, destination: vImage.PixelBuffer<Format>
  ) {
    _applyMorphology(
      operation: operation, destination: destination,
      erodeFunc: { source, target, x, y, element, rows, columns, flags in
        vImageErode_ARGBFFFF(source, target, x, y, element, rows, columns, flags)
      },
      dilateFunc: { source, target, x, y, element, rows, columns, flags in
        vImageDilate_ARGBFFFF(source, target, x, y, element, rows, columns, flags)
      },
      minFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMin_ARGBFFFF(source, target, scratch, x, y, rows, columns, flags)
      },
      maxFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMax_ARGBFFFF(source, target, scratch, x, y, rows, columns, flags)
      })
  }
}

extension vImage.PixelBuffer
    where Format: MultiplePlanePixelFormat, Format.ComponentType == UInt8,
        Format.PlanarPixelFormat.ComponentType == UInt8
{
  public func applyMorphology(
    operation: vImage.MorphologyOperation<Format.ComponentType>, destination: vImage.PixelBuffer<Format>
  ) {
    for index in 0 ..< Format.planeCount {
      self[index]._applyMorphology(
        operation: operation, destination: destination[index],
        erodeFunc: { source, target, x, y, element, rows, columns, flags in
        vImageErode_Planar8(source, target, x, y, element, rows, columns, flags)
      },
        dilateFunc: { source, target, x, y, element, rows, columns, flags in
        vImageDilate_Planar8(source, target, x, y, element, rows, columns, flags)
      },
        minFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMin_Planar8(source, target, scratch, x, y, rows, columns, flags)
      },
        maxFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMax_Planar8(source, target, scratch, x, y, rows, columns, flags)
      })
    }
  }
}

extension vImage.PixelBuffer
    where Format: MultiplePlanePixelFormat, Format.ComponentType == Float,
        Format.PlanarPixelFormat.ComponentType == Float
{
  public func applyMorphology(
    operation: vImage.MorphologyOperation<Format.ComponentType>, destination: vImage.PixelBuffer<Format>
  ) {
    for index in 0 ..< Format.planeCount {
      self[index]._applyMorphology(
        operation: operation, destination: destination[index],
        erodeFunc: { source, target, x, y, element, rows, columns, flags in
        vImageErode_PlanarF(source, target, x, y, element, rows, columns, flags)
      },
        dilateFunc: { source, target, x, y, element, rows, columns, flags in
        vImageDilate_PlanarF(source, target, x, y, element, rows, columns, flags)
      },
        minFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMin_PlanarF(source, target, scratch, x, y, rows, columns, flags)
      },
        maxFunc: { source, target, scratch, x, y, rows, columns, flags in
        vImageMax_PlanarF(source, target, scratch, x, y, rows, columns, flags)
      })
    }
  }
}
