// Alpha handling: premultiplying and laying one picture over another
//
// Used by games that compose sprites or prepare textures for blending.
// Uses the pixel buffers and the C vImage alpha calls.
//
// Main parts, in order: premultiplying, blend modes, compositing.


extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func premultiply(channelOrdering: vImage.ChannelOrdering) {
    inPlace {
      switch channelOrdering {
      case .ARGB: _ = vImagePremultiplyData_ARGB8888($0, $0, 0)
      case .RGBA: _ = vImagePremultiplyData_RGBA8888($0, $0, 0)
      }
    }
  }

  public func unpremultiply(channelOrdering: vImage.ChannelOrdering) {
    inPlace {
      switch channelOrdering {
      case .ARGB: _ = vImageUnpremultiplyData_ARGB8888($0, $0, 0)
      case .RGBA: _ = vImageUnpremultiplyData_RGBA8888($0, $0, 0)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Ux4 {
  public func premultiply(channelOrdering: vImage.ChannelOrdering) {
    inPlace {
      switch channelOrdering {
      case .ARGB: _ = vImagePremultiplyData_ARGB16U($0, $0, 0)
      case .RGBA: _ = vImagePremultiplyData_RGBA16U($0, $0, 0)
      }
    }
  }

  public func unpremultiply(channelOrdering: vImage.ChannelOrdering) {
    inPlace {
      switch channelOrdering {
      case .ARGB: _ = vImageUnpremultiplyData_ARGB16U($0, $0, 0)
      case .RGBA: _ = vImageUnpremultiplyData_RGBA16U($0, $0, 0)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func premultiply(channelOrdering: vImage.ChannelOrdering) {
    inPlace {
      switch channelOrdering {
      case .ARGB: _ = vImagePremultiplyData_ARGBFFFF($0, $0, 0)
      case .RGBA: _ = vImagePremultiplyData_RGBAFFFF($0, $0, 0)
      }
    }
  }

  public func unpremultiply(channelOrdering: vImage.ChannelOrdering) {
    inPlace {
      switch channelOrdering {
      case .ARGB: _ = vImageUnpremultiplyData_ARGBFFFF($0, $0, 0)
      case .RGBA: _ = vImageUnpremultiplyData_RGBAFFFF($0, $0, 0)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved16Fx4 {
  public func premultiply() {
    inPlace { _ = vImagePremultiplyData_RGBA16F($0, $0, 0) }
  }

  public func unpremultiply() {
    inPlace { _ = vImageUnpremultiplyData_RGBA16F($0, $0, 0) }
  }
}

extension vImage.PixelBuffer where Format == vImage.Planar8 {
  public func premultiply(alpha: vImage.PixelBuffer<Format>) {
    precondition(size == alpha.size, "Both buffers must be the same size.")
    var opacity = alpha.planes[0]
    withExtendedLifetime(alpha.owners) {
      inPlace { _ = vImagePremultiplyData_Planar8($0, &opacity, $0, 0) }
    }
  }

  public func unpremultiply(alpha: vImage.PixelBuffer<Format>) {
    precondition(size == alpha.size, "Both buffers must be the same size.")
    var opacity = alpha.planes[0]
    withExtendedLifetime(alpha.owners) {
      inPlace { _ = vImageUnpremultiplyData_Planar8($0, &opacity, $0, 0) }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.PlanarF {
  public func premultiply(alpha: vImage.PixelBuffer<Format>) {
    precondition(size == alpha.size, "Both buffers must be the same size.")
    var opacity = alpha.planes[0]
    withExtendedLifetime(alpha.owners) {
      inPlace { _ = vImagePremultiplyData_PlanarF($0, &opacity, $0, 0) }
    }
  }

  public func unpremultiply(alpha: vImage.PixelBuffer<Format>) {
    precondition(size == alpha.size, "Both buffers must be the same size.")
    var opacity = alpha.planes[0]
    withExtendedLifetime(alpha.owners) {
      inPlace { _ = vImageUnpremultiplyData_PlanarF($0, &opacity, $0, 0) }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func premultipliedAlphaBlend(
    _ blendMode: vImage.BlendMode, topLayer: vImage.PixelBuffer<Format>, destination: vImage.PixelBuffer<Format>
  ) {
    combine(topLayer, into: destination) { top, bottom, target in
      switch blendMode {
      case .multiply: _ = vImagePremultipliedAlphaBlendMultiply_RGBA8888(top, bottom, target, 0)
      case .screen: _ = vImagePremultipliedAlphaBlendScreen_RGBA8888(top, bottom, target, 0)
      case .darken: _ = vImagePremultipliedAlphaBlendDarken_RGBA8888(top, bottom, target, 0)
      case .lighten: _ = vImagePremultipliedAlphaBlendLighten_RGBA8888(top, bottom, target, 0)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.Interleaved8x4 {
  public func alphaComposite(
    _ compositeMode: vImage.CompositeMode<Pixel_8>, topLayer: vImage.PixelBuffer<Format>,
    destination: vImage.PixelBuffer<Format>
  ) {
    combine(topLayer, into: destination) { top, bottom, target in
      switch compositeMode {
      case .nonpremultiplied:
        _ = vImageAlphaBlend_ARGB8888(top, bottom, target, 0)
      case .premultiplied:
        _ = vImagePremultipliedAlphaBlend_ARGB8888(top, bottom, target, 0)
      case .nonpremultipliedToPremultiplied:
        _ = vImageAlphaBlend_NonpremultipliedToPremultiplied_ARGB8888(top, bottom, target, 0)
      case .premultipliedWithConstantAlpha(let alpha):
        _ = vImagePremultipliedConstAlphaBlend_ARGB8888(top, alpha, bottom, target, 0)
      }
    }
  }
}

extension vImage.PixelBuffer where Format == vImage.InterleavedFx4 {
  public func alphaComposite(
    _ compositeMode: vImage.CompositeMode<Pixel_F>, topLayer: vImage.PixelBuffer<Format>,
    destination: vImage.PixelBuffer<Format>
  ) {
    combine(topLayer, into: destination) { top, bottom, target in
      switch compositeMode {
      case .nonpremultiplied:
        _ = vImageAlphaBlend_ARGBFFFF(top, bottom, target, 0)
      case .premultiplied:
        _ = vImagePremultipliedAlphaBlend_ARGBFFFF(top, bottom, target, 0)
      case .nonpremultipliedToPremultiplied:
        _ = vImageAlphaBlend_NonpremultipliedToPremultiplied_ARGBFFFF(top, bottom, target, 0)
      case .premultipliedWithConstantAlpha(let alpha):
        _ = vImagePremultipliedConstAlphaBlend_ARGBFFFF(top, alpha, bottom, target, 0)
      }
    }
  }
}
