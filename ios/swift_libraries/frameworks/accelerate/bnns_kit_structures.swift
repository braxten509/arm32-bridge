// Swift conveniences on the plain C structures and names of the older BNNS interface.
//
// Used by games that fill BNNS parameter structures themselves.
// Uses the C BNNS structures and their numbering.
//
// Main parts, in order: filter settings, flags, picture and vector descriptors, weights, activations,
// layer parameters, pooling and activation names.

extension BNNSFilterParameters {
  public init(options: BNNSFlags, threadCount: Int, allocator: BNNSAlloc?, deallocator: BNNSFree?) {
    self.init()
    flags = numericCast(options.rawValue)
    n_threads = numericCast(threadCount)
    alloc_memory = allocator
    free_memory = deallocator
  }

  public var options: BNNSFlags {
    get { return BNNSFlags(rawValue: numericCast(flags)) }
    set { flags = numericCast(newValue.rawValue) }
  }

  public var threadCount: Int {
    get { return numericCast(n_threads) }
    set { n_threads = numericCast(newValue) }
  }

  public var allocator: BNNSAlloc? {
    get { return alloc_memory }
    set { alloc_memory = newValue }
  }

  public var deallocator: BNNSFree? {
    get { return free_memory }
    set { free_memory = newValue }
  }
}

extension BNNSFlags: OptionSet {}

extension BNNSFlags {
  public static var useClientPointer: BNNSFlags { return BNNSFlags(rawValue: 1) }
}

public var BNNSFlagsUseClientPtr: BNNSFlags { return .useClientPointer }

extension BNNSImageStackDescriptor {
  public init(width: Int, height: Int, channels: Int, row_stride: Int, image_stride: Int, data_type: BNNSDataType) {
    self.init()
    self.width = numericCast(width)
    self.height = numericCast(height)
    self.channels = numericCast(channels)
    self.row_stride = numericCast(row_stride)
    self.image_stride = numericCast(image_stride)
    self.data_type = data_type
  }
}

extension BNNSVectorDescriptor {
  public init(size: Int, data_type: BNNSDataType) {
    self.init()
    self.size = numericCast(size)
    self.data_type = data_type
  }
}

extension BNNSLayerData {
  public init(data: UnsafeRawPointer?, data_type: BNNSDataType, data_scale: Float = 1, data_bias: Float = 0) {
    self.init()
    self.data = data
    self.data_type = data_type
    self.data_scale = data_scale
    self.data_bias = data_bias
  }

  public static var zero: BNNSLayerData { return BNNSLayerData() }

  public static func indexed8(data: UnsafePointer<Int8>?, data_table: UnsafePointer<Float>) -> BNNSLayerData {
    var result = BNNSLayerData(data: data.map { UnsafeRawPointer($0) }, data_type: .indexed8)
    result.data_table = data_table
    return result
  }
}

extension BNNSActivation {
  public init(function: BNNSActivationFunction, alpha: Float = .nan, beta: Float = .nan) {
    self.init()
    self.function = function
    self.alpha = alpha
    self.beta = beta
  }

  public static var identity: BNNSActivation { return BNNSActivation(function: .identity) }

  public static func integerLinearSaturate(scale: Int32 = 1, offset: Int32 = 0, shift: Int32 = 0) -> BNNSActivation {
    var result = BNNSActivation(function: .integerLinearSaturate)
    result.iscale = scale
    result.ioffset = offset
    result.ishift = shift
    return result
  }

  public static func integerLinearSaturatePerChannel(
    scale: UnsafePointer<Int32>, offset: UnsafePointer<Int32>, shift: UnsafePointer<Int32>
  ) -> BNNSActivation {
    var result = BNNSActivation(function: .integerLinearSaturatePerChannel)
    result.iscale_per_channel = scale
    result.ioffset_per_channel = offset
    result.ishift_per_channel = shift
    return result
  }
}

extension BNNSConvolutionLayerParameters {
  public init(
    x_stride: Int, y_stride: Int, x_padding: Int, y_padding: Int, k_width: Int, k_height: Int, in_channels: Int,
    out_channels: Int, weights: BNNSLayerData
  ) {
    self.init()
    self.x_stride = numericCast(x_stride)
    self.y_stride = numericCast(y_stride)
    self.x_padding = numericCast(x_padding)
    self.y_padding = numericCast(y_padding)
    self.k_width = numericCast(k_width)
    self.k_height = numericCast(k_height)
    self.in_channels = numericCast(in_channels)
    self.out_channels = numericCast(out_channels)
    self.weights = weights
  }
}

extension BNNSPoolingLayerParameters {
  public init(
    x_stride: Int, y_stride: Int, x_padding: Int, y_padding: Int, k_width: Int, k_height: Int, in_channels: Int,
    out_channels: Int, pooling_function: BNNSPoolingFunction
  ) {
    self.init()
    self.x_stride = numericCast(x_stride)
    self.y_stride = numericCast(y_stride)
    self.x_padding = numericCast(x_padding)
    self.y_padding = numericCast(y_padding)
    self.k_width = numericCast(k_width)
    self.k_height = numericCast(k_height)
    self.in_channels = numericCast(in_channels)
    self.out_channels = numericCast(out_channels)
    self.pooling_function = pooling_function
  }
}

extension BNNSFullyConnectedLayerParameters {
  public init(in_size: Int, out_size: Int, weights: BNNSLayerData) {
    self.init()
    self.in_size = numericCast(in_size)
    self.out_size = numericCast(out_size)
    self.weights = weights
  }
}

extension BNNSPoolingFunction {
  public static var max: BNNSPoolingFunction { return foreignValue(0, as: BNNSPoolingFunction.self) }
  public static var average: BNNSPoolingFunction { return foreignValue(1, as: BNNSPoolingFunction.self) }
}

public var BNNSPoolingFunctionMax: BNNSPoolingFunction { return .max }
public var BNNSPoolingFunctionAverage: BNNSPoolingFunction { return .average }

private func activationNumber(_ number: Int) -> BNNSActivationFunction {
  return foreignValue(number, as: BNNSActivationFunction.self)
}

extension BNNSActivationFunction {
  public static var identity: BNNSActivationFunction { return activationNumber(0) }
  public static var rectifiedLinear: BNNSActivationFunction { return activationNumber(1) }
  public static var leakyRectifiedLinear: BNNSActivationFunction { return activationNumber(2) }
  public static var sigmoid: BNNSActivationFunction { return activationNumber(3) }
  public static var tanh: BNNSActivationFunction { return activationNumber(4) }
  public static var scaledTanh: BNNSActivationFunction { return activationNumber(5) }
  public static var abs: BNNSActivationFunction { return activationNumber(6) }
  public static var linear: BNNSActivationFunction { return activationNumber(7) }
  public static var clamp: BNNSActivationFunction { return activationNumber(8) }
  public static var integerLinearSaturate: BNNSActivationFunction { return activationNumber(9) }
  public static var integerLinearSaturatePerChannel: BNNSActivationFunction { return activationNumber(10) }
  public static var softmax: BNNSActivationFunction { return activationNumber(11) }
}

public var BNNSActivationFunctionIdentity: BNNSActivationFunction { return .identity }
public var BNNSActivationFunctionRectifiedLinear: BNNSActivationFunction { return .rectifiedLinear }
public var BNNSActivationFunctionLeakyRectifiedLinear: BNNSActivationFunction { return .leakyRectifiedLinear }
public var BNNSActivationFunctionSigmoid: BNNSActivationFunction { return .sigmoid }
public var BNNSActivationFunctionTanh: BNNSActivationFunction { return .tanh }
public var BNNSActivationFunctionScaledTanh: BNNSActivationFunction { return .scaledTanh }
public var BNNSActivationFunctionAbs: BNNSActivationFunction { return .abs }
