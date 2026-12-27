// The small types that say how a picture operation should behave: options, errors, edges and turns.
//
// Used by games that call the Swift form of vImage.
// Uses the flag and error numbers of the C vImage headers.
//
// Main parts, in order: options, the error, channel order, flood fill, turns and mirrors, edges, blending.

extension vImage {
  public struct Options: OptionSet {
    public let rawValue: vImage_Flags
    public init(rawValue: vImage_Flags) { self.rawValue = rawValue }
    public var flags: vImage_Flags { return rawValue }
    public static let noFlags: Options = []
    public static let leaveAlphaUnchanged = Options(rawValue: 1)
    public static let copyInPlace = Options(rawValue: 2)
    public static let backgroundColorFill = Options(rawValue: 4)
    public static let imageExtend = Options(rawValue: 8)
    public static let doNotTile = Options(rawValue: 16)
    public static let highQualityResampling = Options(rawValue: 32)
    public static let truncateKernel = Options(rawValue: 64)
    public static let getTempBufferSize = Options(rawValue: 128)
    public static let printDiagnosticsToConsole = Options(rawValue: 256)
    public static let noAllocate = Options(rawValue: 512)
    public static let hdrContent = Options(rawValue: 1024)
    public static let doNotClamp = Options(rawValue: 2048)
  }

  public enum Error: Int, Swift.Error {
    case noError = 0
    case roiLargerThanInputBuffer = -21766
    case invalidKernelSize = -21767
    case invalidEdgeStyle = -21768
    case invalidOffset_X = -21769
    case invalidOffset_Y = -21770
    case memoryAllocationError = -21771
    case nullPointerArgument = -21772
    case invalidParameter = -21773
    case bufferSizeMismatch = -21774
    case unknownFlagsBit = -21775
    case internalError = -21776
    case invalidRowBytes = -21777
    case invalidImageFormat = -21778
    case colorSyncIsAbsent = -21779
    case outOfPlaceOperationRequired = -21780
    case invalidImageObject = -21781
    case invalidCVImageFormat = -21782
    case unsupportedConversion = -21783
    case coreVideoIsAbsent = -21784

    public init(vImageError: vImage_Error) {
      self = Error(rawValue: Int(vImageError)) ?? .internalError
    }
  }

  public enum ChannelOrdering {
    case ARGB
    case RGBA
  }

  public enum FloodFillConnectivity: Int32 {
    case edges = 4
    case edgesAndCorners = 8
  }

  public enum ShearDirection {
    case vertical
    case horizontal
  }

  public enum ReflectionAxis {
    case vertical
    case horizontal
  }

  public enum Rotation {
    case clockwise0Degrees
    case clockwise90Degrees
    case clockwise180Degrees
    case clockwise270Degrees
    case counterClockwise0Degrees
    case counterClockwise90Degrees
    case counterClockwise180Degrees
    case counterClockwise270Degrees
    case angleInRadians(Float)
    case angleInDegrees(Float)

    // Quarter turns have exact calls of their own, counted counter clockwise.
    var quarterTurns: UInt8? {
      switch self {
      case .clockwise0Degrees, .counterClockwise0Degrees: return 0
      case .counterClockwise90Degrees, .clockwise270Degrees: return 1
      case .clockwise180Degrees, .counterClockwise180Degrees: return 2
      case .clockwise90Degrees, .counterClockwise270Degrees: return 3
      case .angleInRadians, .angleInDegrees: return nil
      }
    }

    var radians: Float {
      switch self {
      case .angleInRadians(let angle): return angle
      case .angleInDegrees(let angle): return angle * .pi / 180
      default: return Float(quarterTurns ?? 0) * .pi / 2
      }
    }
  }

  public enum EdgeMode<PixelType> {
    case copyInPlace
    case truncateKernel
    case fill(backgroundColor: PixelType)
    case extend

    @usableFromInline internal var vImageFlags: vImage_Flags {
      switch self {
      case .copyInPlace: return Options.copyInPlace.rawValue
      case .truncateKernel: return Options.truncateKernel.rawValue
      case .fill: return Options.backgroundColorFill.rawValue
      case .extend: return Options.imageExtend.rawValue
      }
    }

    @usableFromInline internal var backgroundColor: PixelType? {
      if case .fill(let color) = self { return color }
      return nil
    }
  }

  public enum BlendMode {
    case multiply
    case screen
    case darken
    case lighten
  }

  public enum CompositeMode<ComponentType> {
    case nonpremultiplied
    case premultiplied
    case nonpremultipliedToPremultiplied
    case premultipliedWithConstantAlpha(ComponentType)
  }
}
