// Applies trigonometry operations to vectors.
//
// Used by callers that apply a math operation to a whole vector.
// Uses Accelerate's C routines for single and double precision.
//
// Main parts, in order: the allocating and in-place forms of each operation.

@_exported import Accelerate

extension vForce {
    @inlinable public static func sin<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        sin(vector, result: &result)
        return result
    }

    @inlinable public static func sin<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvsinf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func sin<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        sin(vector, result: &result)
        return result
    }

    @inlinable public static func sin<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvsin(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func sinPi<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        sinPi(vector, result: &result)
        return result
    }

    @inlinable public static func sinPi<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvsinpif(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func sinPi<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        sinPi(vector, result: &result)
        return result
    }

    @inlinable public static func sinPi<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvsinpi(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func cos<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        cos(vector, result: &result)
        return result
    }

    @inlinable public static func cos<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvcosf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func cos<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        cos(vector, result: &result)
        return result
    }

    @inlinable public static func cos<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvcos(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func cosPi<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        cosPi(vector, result: &result)
        return result
    }

    @inlinable public static func cosPi<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvcospif(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func cosPi<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        cosPi(vector, result: &result)
        return result
    }

    @inlinable public static func cosPi<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvcospi(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func tan<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        tan(vector, result: &result)
        return result
    }

    @inlinable public static func tan<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvtanf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func tan<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        tan(vector, result: &result)
        return result
    }

    @inlinable public static func tan<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvtan(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func tanPi<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        tanPi(vector, result: &result)
        return result
    }

    @inlinable public static func tanPi<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvtanpif(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func tanPi<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        tanPi(vector, result: &result)
        return result
    }

    @inlinable public static func tanPi<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvtanpi(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func asin<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        asin(vector, result: &result)
        return result
    }

    @inlinable public static func asin<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvasinf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func asin<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        asin(vector, result: &result)
        return result
    }

    @inlinable public static func asin<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvasin(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func acos<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        acos(vector, result: &result)
        return result
    }

    @inlinable public static func acos<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvacosf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func acos<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        acos(vector, result: &result)
        return result
    }

    @inlinable public static func acos<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvacos(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func atan<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        atan(vector, result: &result)
        return result
    }

    @inlinable public static func atan<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvatanf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func atan<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        atan(vector, result: &result)
        return result
    }

    @inlinable public static func atan<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvatan(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }
}
