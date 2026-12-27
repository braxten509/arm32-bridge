// How the values of a neural network array are arranged: layouts, sizes and strides
//
// Used by games that describe their arrays to BNNS.
// Uses the C BNNSDataLayout numbers.
//
// Main parts, in order: layouts, shapes, building a shape from a list, reading a shape.

extension BNNS {
  public enum DataLayout: CaseIterable {
    case vector
    case matrixColumnMajor
    case matrixRowMajor
    case matrixFirstMajor
    case matrixLastMajor
    case imageCHW
    case tensor3DFirstMajor
    case tensor3DLastMajor
    case tensor3DSNE
    case tensor3DNSE
    case convolutionWeightsOIHW
    case tensor4DFirstMajor
    case tensor4DLastMajor
    case tensor5DFirstMajor
    case tensor5DLastMajor
    case tensor6DFirstMajor
    case tensor6DLastMajor
    case tensor7DFirstMajor
    case tensor7DLastMajor
    case tensor8DFirstMajor
    case tensor8DLastMajor

    var number: Int {
      switch self {
      case .vector: return 0x10000
      case .matrixColumnMajor: return 0x20001
      case .matrixRowMajor: return 0x20000
      case .matrixFirstMajor: return 0x28000
      case .matrixLastMajor: return 0x28001
      case .imageCHW: return 0x30000
      case .tensor3DFirstMajor: return 0x38000
      case .tensor3DLastMajor: return 0x38001
      case .tensor3DSNE: return 0x30001
      case .tensor3DNSE: return 0x30002
      case .convolutionWeightsOIHW: return 0x40000
      case .tensor4DFirstMajor: return 0x48000
      case .tensor4DLastMajor: return 0x48001
      case .tensor5DFirstMajor: return 0x58000
      case .tensor5DLastMajor: return 0x58001
      case .tensor6DFirstMajor: return 0x68000
      case .tensor6DLastMajor: return 0x68001
      case .tensor7DFirstMajor: return 0x78000
      case .tensor7DLastMajor: return 0x78001
      case .tensor8DFirstMajor: return 0x88000
      case .tensor8DLastMajor: return 0x88001
      }
    }

    public var rank: Int { return number >> 16 }
  }

  public enum Shape: ExpressibleByArrayLiteral {
    case vector(Int, stride: Int = 0)
    case matrixColumnMajor(
      Int, Int, stride: (Int, Int) = (0, 0))
    case matrixRowMajor(
      Int, Int, stride: (Int, Int) = (0, 0))
    case matrixFirstMajor(
      Int, Int, stride: (Int, Int) = (0, 0))
    case matrixLastMajor(
      Int, Int, stride: (Int, Int) = (0, 0))
    case imageCHW(
      Int, Int, Int, stride: (Int, Int, Int) = (0, 0, 0))
    case tensor3DFirstMajor(
      Int, Int, Int, stride: (Int, Int, Int) = (0, 0, 0))
    case tensor3DLastMajor(
      Int, Int, Int, stride: (Int, Int, Int) = (0, 0, 0))
    case tensor3DSNE(
      Int, Int, Int, stride: (Int, Int, Int) = (0, 0, 0))
    case tensor3DNSE(
      Int, Int, Int, stride: (Int, Int, Int) = (0, 0, 0))
    case convolutionWeightsOIHW(
      Int, Int, Int, Int, stride: (Int, Int, Int, Int) = (0, 0, 0, 0))
    case tensor4DFirstMajor(
      Int, Int, Int, Int, stride: (Int, Int, Int, Int) = (0, 0, 0, 0))
    case tensor4DLastMajor(
      Int, Int, Int, Int, stride: (Int, Int, Int, Int) = (0, 0, 0, 0))
    case tensor5DFirstMajor(
      Int, Int, Int, Int, Int, stride: (Int, Int, Int, Int, Int) = (0, 0, 0, 0, 0))
    case tensor5DLastMajor(
      Int, Int, Int, Int, Int, stride: (Int, Int, Int, Int, Int) = (0, 0, 0, 0, 0))
    case tensor6DFirstMajor(
      Int, Int, Int, Int, Int, Int, stride: (Int, Int, Int, Int, Int, Int) = (0, 0, 0, 0, 0, 0))
    case tensor6DLastMajor(
      Int, Int, Int, Int, Int, Int, stride: (Int, Int, Int, Int, Int, Int) = (0, 0, 0, 0, 0, 0))
    case tensor7DFirstMajor(
      Int, Int, Int, Int, Int, Int, Int, stride: (Int, Int, Int, Int, Int, Int, Int) = (0, 0, 0, 0, 0, 0, 0))
    case tensor7DLastMajor(
      Int, Int, Int, Int, Int, Int, Int, stride: (Int, Int, Int, Int, Int, Int, Int) = (0, 0, 0, 0, 0, 0, 0))
    case tensor8DFirstMajor(
      Int, Int, Int, Int, Int, Int, Int, Int, stride: (
          Int, Int, Int, Int, Int, Int, Int, Int
      ) = (0, 0, 0, 0, 0, 0, 0, 0))
    case tensor8DLastMajor(
      Int, Int, Int, Int, Int, Int, Int, Int, stride: (
          Int, Int, Int, Int, Int, Int, Int, Int
      ) = (0, 0, 0, 0, 0, 0, 0, 0))

    public init(_ size: [Int], dataLayout: BNNS.DataLayout? = nil, stride: [Int]? = nil) {
      precondition(size.count >= 1 && size.count <= 8, "A shape has 1 to 8 dimensions.")
      let firstMajor: [BNNS.DataLayout] = [
        .vector, .matrixFirstMajor, .tensor3DFirstMajor, .tensor4DFirstMajor, .tensor5DFirstMajor,
        .tensor6DFirstMajor, .tensor7DFirstMajor, .tensor8DFirstMajor
      ]
      let layout = dataLayout ?? firstMajor[size.count - 1]
      precondition(layout.rank == size.count, "The layout and the sizes differ in rank.")
      var steps = stride ?? []
      steps += [Int](repeating: 0, count: 8 - steps.count)
      let sizes = size
      switch layout {
      case .vector: self = .vector(sizes[0], stride: steps[0])
      case .matrixColumnMajor: self = .matrixColumnMajor(
        sizes[0], sizes[1], stride: (steps[0], steps[1]))
      case .matrixRowMajor: self = .matrixRowMajor(
        sizes[0], sizes[1], stride: (steps[0], steps[1]))
      case .matrixFirstMajor: self = .matrixFirstMajor(
        sizes[0], sizes[1], stride: (steps[0], steps[1]))
      case .matrixLastMajor: self = .matrixLastMajor(
        sizes[0], sizes[1], stride: (steps[0], steps[1]))
      case .imageCHW: self = .imageCHW(
        sizes[0], sizes[1], sizes[2], stride: (steps[0], steps[1], steps[2]))
      case .tensor3DFirstMajor: self = .tensor3DFirstMajor(
        sizes[0], sizes[1], sizes[2], stride: (steps[0], steps[1], steps[2]))
      case .tensor3DLastMajor: self = .tensor3DLastMajor(
        sizes[0], sizes[1], sizes[2], stride: (steps[0], steps[1], steps[2]))
      case .tensor3DSNE: self = .tensor3DSNE(
        sizes[0], sizes[1], sizes[2], stride: (steps[0], steps[1], steps[2]))
      case .tensor3DNSE: self = .tensor3DNSE(
        sizes[0], sizes[1], sizes[2], stride: (steps[0], steps[1], steps[2]))
      case .convolutionWeightsOIHW: self = .convolutionWeightsOIHW(
        sizes[0], sizes[1], sizes[2], sizes[3], stride: (steps[0], steps[1], steps[2], steps[3]))
      case .tensor4DFirstMajor: self = .tensor4DFirstMajor(
        sizes[0], sizes[1], sizes[2], sizes[3], stride: (steps[0], steps[1], steps[2], steps[3]))
      case .tensor4DLastMajor: self = .tensor4DLastMajor(
        sizes[0], sizes[1], sizes[2], sizes[3], stride: (steps[0], steps[1], steps[2], steps[3]))
      case .tensor5DFirstMajor: self = .tensor5DFirstMajor(
        sizes[0], sizes[1], sizes[2], sizes[3], sizes[4], stride: (steps[0], steps[1], steps[2], steps[3], steps[4]))
      case .tensor5DLastMajor: self = .tensor5DLastMajor(
        sizes[0], sizes[1], sizes[2], sizes[3], sizes[4], stride: (steps[0], steps[1], steps[2], steps[3], steps[4]))
      case .tensor6DFirstMajor: self = .tensor6DFirstMajor(
        sizes[0], sizes[1], sizes[2], sizes[3], sizes[4], sizes[5], stride: (steps[0], steps[1], steps[2], steps[3],
            steps[4], steps[5]))
      case .tensor6DLastMajor: self = .tensor6DLastMajor(
        sizes[0], sizes[1], sizes[2], sizes[3], sizes[4], sizes[5], stride: (steps[0], steps[1], steps[2], steps[3],
            steps[4], steps[5]))
      case .tensor7DFirstMajor: self = .tensor7DFirstMajor(
        sizes[0], sizes[1], sizes[2], sizes[3], sizes[4], sizes[5], sizes[6], stride: (
            steps[0], steps[1], steps[2], steps[3], steps[4], steps[5], steps[6]
        ))
      case .tensor7DLastMajor: self = .tensor7DLastMajor(
        sizes[0], sizes[1], sizes[2], sizes[3], sizes[4], sizes[5], sizes[6], stride: (
            steps[0], steps[1], steps[2], steps[3], steps[4], steps[5], steps[6]
        ))
      case .tensor8DFirstMajor: self = .tensor8DFirstMajor(
        sizes[0], sizes[1], sizes[2], sizes[3], sizes[4], sizes[5], sizes[6], sizes[7], stride: (
            steps[0], steps[1], steps[2], steps[3], steps[4], steps[5], steps[6], steps[7]
        ))
      case .tensor8DLastMajor: self = .tensor8DLastMajor(
        sizes[0], sizes[1], sizes[2], sizes[3], sizes[4], sizes[5], sizes[6], sizes[7], stride: (
            steps[0], steps[1], steps[2], steps[3], steps[4], steps[5], steps[6], steps[7]
        ))
      }
    }

    public init(arrayLiteral: Int...) {
      self.init(arrayLiteral)
    }

    var parts: (layout: BNNS.DataLayout, size: [Int], stride: [Int]) {
      switch self {
      case .vector(let length, let step): return (.vector, [length], [step])
      case .matrixColumnMajor(let extent0, let extent1, let strides): return (
        .matrixColumnMajor, [extent0, extent1], [strides.0, strides.1])
      case .matrixRowMajor(let extent0, let extent1, let strides): return (
        .matrixRowMajor, [extent0, extent1], [strides.0, strides.1])
      case .matrixFirstMajor(let extent0, let extent1, let strides): return (
        .matrixFirstMajor, [extent0, extent1], [strides.0, strides.1])
      case .matrixLastMajor(let extent0, let extent1, let strides): return (
        .matrixLastMajor, [extent0, extent1], [strides.0, strides.1])
      case .imageCHW(let extent0, let extent1, let extent2, let strides): return (
        .imageCHW, [extent0, extent1, extent2], [strides.0, strides.1, strides.2])
      case .tensor3DFirstMajor(let extent0, let extent1, let extent2, let strides): return (
        .tensor3DFirstMajor, [extent0, extent1, extent2], [strides.0, strides.1, strides.2])
      case .tensor3DLastMajor(let extent0, let extent1, let extent2, let strides): return (
        .tensor3DLastMajor, [extent0, extent1, extent2], [strides.0, strides.1, strides.2])
      case .tensor3DSNE(let extent0, let extent1, let extent2, let strides): return (
        .tensor3DSNE, [extent0, extent1, extent2], [strides.0, strides.1, strides.2])
      case .tensor3DNSE(let extent0, let extent1, let extent2, let strides): return (
        .tensor3DNSE, [extent0, extent1, extent2], [strides.0, strides.1, strides.2])
      case .convolutionWeightsOIHW(let extent0, let extent1, let extent2, let extent3, let strides): return (
        .convolutionWeightsOIHW, [extent0, extent1, extent2, extent3], [strides.0, strides.1, strides.2, strides.3])
      case .tensor4DFirstMajor(let extent0, let extent1, let extent2, let extent3, let strides): return (
        .tensor4DFirstMajor, [extent0, extent1, extent2, extent3], [strides.0, strides.1, strides.2, strides.3])
      case .tensor4DLastMajor(let extent0, let extent1, let extent2, let extent3, let strides): return (
        .tensor4DLastMajor, [extent0, extent1, extent2, extent3], [strides.0, strides.1, strides.2, strides.3])
      case .tensor5DFirstMajor(let extent0, let extent1, let extent2, let extent3, let extent4, let strides): return (
        .tensor5DFirstMajor, [extent0, extent1, extent2, extent3, extent4], [strides.0, strides.1, strides.2,
            strides.3, strides.4])
      case .tensor5DLastMajor(let extent0, let extent1, let extent2, let extent3, let extent4, let strides): return (
        .tensor5DLastMajor, [extent0, extent1, extent2, extent3, extent4], [strides.0, strides.1, strides.2,
            strides.3, strides.4])
      case .tensor6DFirstMajor(let extent0, let extent1, let extent2, let extent3, let extent4, let extent5,
          let strides): return (
        .tensor6DFirstMajor, [extent0, extent1, extent2, extent3, extent4, extent5], [strides.0, strides.1,
            strides.2, strides.3, strides.4, strides.5])
      case .tensor6DLastMajor(let extent0, let extent1, let extent2, let extent3, let extent4, let extent5,
          let strides): return (
        .tensor6DLastMajor, [extent0, extent1, extent2, extent3, extent4, extent5], [strides.0, strides.1, strides.2,
            strides.3, strides.4, strides.5])
      case .tensor7DFirstMajor(let extent0, let extent1, let extent2, let extent3, let extent4, let extent5,
          let extent6, let strides): return (
        .tensor7DFirstMajor, [extent0, extent1, extent2, extent3, extent4, extent5, extent6], [strides.0, strides.1,
            strides.2, strides.3, strides.4, strides.5, strides.6])
      case .tensor7DLastMajor(let extent0, let extent1, let extent2, let extent3, let extent4, let extent5,
          let extent6, let strides): return (
        .tensor7DLastMajor, [extent0, extent1, extent2, extent3, extent4, extent5, extent6], [strides.0, strides.1,
            strides.2, strides.3, strides.4, strides.5, strides.6])
      case .tensor8DFirstMajor(let extent0, let extent1, let extent2, let extent3, let extent4, let extent5,
          let extent6, let extent7, let strides): return (
        .tensor8DFirstMajor, [extent0, extent1, extent2, extent3, extent4, extent5, extent6, extent7], [strides.0,
            strides.1, strides.2, strides.3, strides.4, strides.5, strides.6, strides.7])
      case .tensor8DLastMajor(let extent0, let extent1, let extent2, let extent3, let extent4, let extent5,
          let extent6, let extent7, let strides): return (
        .tensor8DLastMajor, [extent0, extent1, extent2, extent3, extent4, extent5, extent6, extent7], [strides.0,
            strides.1, strides.2, strides.3, strides.4, strides.5, strides.6, strides.7])
      }
    }

    public var rank: Int { return parts.size.count }

    public var size: (Int, Int, Int, Int, Int, Int, Int, Int) {
      return eight(parts.size)
    }

    public var stride: (Int, Int, Int, Int, Int, Int, Int, Int) {
      return eight(parts.stride)
    }

    // The distance in values from one sample of a batch to the next.
    public var batchStride: Int {
      let shape = parts
      return stepSpan(shape.size, resolvedSteps(shape.size, shape.stride, layout: shape.layout.number))
    }

    public var layout: BNNSDataLayout {
      return foreignValue(parts.layout.number, as: BNNSDataLayout.self)
    }
  }
}

func eight(_ values: [Int]) -> (Int, Int, Int, Int, Int, Int, Int, Int) {
  let all = values + [Int](repeating: 0, count: 8 - values.count)
  return (all[0], all[1], all[2], all[3], all[4], all[5], all[6], all[7])
}

func list(_ values: (Int, Int, Int, Int, Int, Int, Int, Int), count: Int) -> [Int] {
  return Array([values.0, values.1, values.2, values.3, values.4, values.5, values.6, values.7].prefix(count))
}

// Strides left at zero mean packed values: the first index fastest, or the last for last major layouts.
func resolvedSteps(_ size: [Int], _ stride: [Int], layout: Int) -> [Int] {
  if stride.contains(where: { $0 != 0 }) { return stride }
  var steps = [Int](repeating: 0, count: size.count)
  var step = 1
  let lastFastest = layout & 0x8001 == 0x8001
  for index in lastFastest ? Array(size.indices.reversed()) : Array(size.indices) {
    steps[index] = step
    step *= size[index]
  }
  return steps
}

func stepSpan(_ size: [Int], _ steps: [Int]) -> Int {
  return zip(size, steps).map { $0 * $1 }.max() ?? 0
}
