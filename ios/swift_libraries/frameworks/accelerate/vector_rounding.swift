// Applies rounding operations to vectors.
//
// Used by callers that apply a math operation to a whole vector.
// Uses Accelerate's C routines for single and double precision.
//
// Main parts, in order: the allocating and in-place forms of each operation.

@_exported import Accelerate

extension vForce {
    @inlinable public static func ceil<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        ceil(vector, result: &result)
        return result
    }

    @inlinable public static func ceil<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvceilf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func ceil<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        ceil(vector, result: &result)
        return result
    }

    @inlinable public static func ceil<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvceil(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func floor<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        floor(vector, result: &result)
        return result
    }

    @inlinable public static func floor<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvfloorf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func floor<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        floor(vector, result: &result)
        return result
    }

    @inlinable public static func floor<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvfloor(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func trunc<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        trunc(vector, result: &result)
        return result
    }

    @inlinable public static func trunc<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvintf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func trunc<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        trunc(vector, result: &result)
        return result
    }

    @inlinable public static func trunc<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvint(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func nearestInteger<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        nearestInteger(vector, result: &result)
        return result
    }

    @inlinable public static func nearestInteger<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvnintf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func nearestInteger<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        nearestInteger(vector, result: &result)
        return result
    }

    @inlinable public static func nearestInteger<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvnint(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func sqrt<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        sqrt(vector, result: &result)
        return result
    }

    @inlinable public static func sqrt<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvsqrtf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func sqrt<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        sqrt(vector, result: &result)
        return result
    }

    @inlinable public static func sqrt<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvsqrt(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func rsqrt<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        rsqrt(vector, result: &result)
        return result
    }

    @inlinable public static func rsqrt<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvrsqrtf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func rsqrt<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        rsqrt(vector, result: &result)
        return result
    }

    @inlinable public static func rsqrt<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvrsqrt(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func reciprocal<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        reciprocal(vector, result: &result)
        return result
    }

    @inlinable public static func reciprocal<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvrecf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func reciprocal<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        reciprocal(vector, result: &result)
        return result
    }

    @inlinable public static func reciprocal<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvrec(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }
}
