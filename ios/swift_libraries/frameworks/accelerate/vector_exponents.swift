// Applies exponents operations to vectors.
//
// Used by callers that apply a math operation to a whole vector.
// Uses Accelerate's C routines for single and double precision.
//
// Main parts, in order: the allocating and in-place forms of each operation.

@_exported import Accelerate

extension vForce {
    @inlinable public static func exp<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        exp(vector, result: &result)
        return result
    }

    @inlinable public static func exp<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvexpf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func exp<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        exp(vector, result: &result)
        return result
    }

    @inlinable public static func exp<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvexp(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func expm1<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        expm1(vector, result: &result)
        return result
    }

    @inlinable public static func expm1<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvexpm1f(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func expm1<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        expm1(vector, result: &result)
        return result
    }

    @inlinable public static func expm1<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvexpm1(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func exp2<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        exp2(vector, result: &result)
        return result
    }

    @inlinable public static func exp2<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvexp2f(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func exp2<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        exp2(vector, result: &result)
        return result
    }

    @inlinable public static func exp2<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvexp2(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func log<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        log(vector, result: &result)
        return result
    }

    @inlinable public static func log<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvlogf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func log<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        log(vector, result: &result)
        return result
    }

    @inlinable public static func log<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvlog(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func log1p<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        log1p(vector, result: &result)
        return result
    }

    @inlinable public static func log1p<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvlog1pf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func log1p<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        log1p(vector, result: &result)
        return result
    }

    @inlinable public static func log1p<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvlog1p(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func log2<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        log2(vector, result: &result)
        return result
    }

    @inlinable public static func log2<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvlog2f(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func log2<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        log2(vector, result: &result)
        return result
    }

    @inlinable public static func log2<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvlog2(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func log10<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        log10(vector, result: &result)
        return result
    }

    @inlinable public static func log10<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvlog10f(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func log10<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        log10(vector, result: &result)
        return result
    }

    @inlinable public static func log10<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvlog10(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func logb<Input>(_ vector: Input) -> [Float]
    where Input: AccelerateBuffer, Input.Element == Float {
        var result = Array(repeating: Float.zero, count: vector.count)
        logb(vector, result: &result)
        return result
    }

    @inlinable public static func logb<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Float, Output.Element == Float
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvlogbf(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }

    @inlinable public static func logb<Input>(_ vector: Input) -> [Double]
    where Input: AccelerateBuffer, Input.Element == Double {
        var result = Array(repeating: Double.zero, count: vector.count)
        logb(vector, result: &result)
        return result
    }

    @inlinable public static func logb<Input, Output>(_ vector: Input, result: inout Output)
    where Input: AccelerateBuffer, Output: AccelerateMutableBuffer,
        Input.Element == Double, Output.Element == Double
    {
        precondition(vector.count == result.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            result.withUnsafeMutableBufferPointer { output in
                vvlogb(output.baseAddress!, input.baseAddress!, &count)
            }
        }
    }
}
