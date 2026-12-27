// Applies hyperbolic operations to vectors.
//
// Used by callers that apply a math operation to a whole vector.
// Uses Accelerate's C routines for single and double precision.
//
// Main parts, in order: the allocating and in-place forms of each operation.

@_exported import Accelerate

extension vForce {
    @inlinable public static func sinh<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        sinh(vector, result: &result)
        return result
    }

    @inlinable public static func sinh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvsinhf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func sinh<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        sinh(vector, result: &result)
        return result
    }

    @inlinable public static func sinh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvsinh(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func cosh<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        cosh(vector, result: &result)
        return result
    }

    @inlinable public static func cosh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvcoshf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func cosh<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        cosh(vector, result: &result)
        return result
    }

    @inlinable public static func cosh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvcosh(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func tanh<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        tanh(vector, result: &result)
        return result
    }

    @inlinable public static func tanh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvtanhf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func tanh<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        tanh(vector, result: &result)
        return result
    }

    @inlinable public static func tanh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvtanh(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func asinh<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        asinh(vector, result: &result)
        return result
    }

    @inlinable public static func asinh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvasinhf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func asinh<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        asinh(vector, result: &result)
        return result
    }

    @inlinable public static func asinh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvasinh(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func acosh<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        acosh(vector, result: &result)
        return result
    }

    @inlinable public static func acosh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvacoshf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func acosh<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        acosh(vector, result: &result)
        return result
    }

    @inlinable public static func acosh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvacosh(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func atanh<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        atanh(vector, result: &result)
        return result
    }

    @inlinable public static func atanh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvatanhf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func atanh<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        atanh(vector, result: &result)
        return result
    }

    @inlinable public static func atanh<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvatanh(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }
}
