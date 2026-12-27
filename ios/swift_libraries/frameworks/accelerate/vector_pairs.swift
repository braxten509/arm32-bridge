// Applies a math operation to each pair of values from two vectors.
//
// Used by callers that apply a math operation to a whole vector.
// Uses Accelerate's C routines for single and double precision.
//
// Main parts, in order: the allocating and in-place forms of each operation.

@_exported import Accelerate

extension vForce {
    @inlinable public static func copysign<First, Second>(magnitudes: First, signs: Second) -> [Float]
    where First: AccelerateBuffer, Second: AccelerateMutableBuffer,
        First.Element == Float, Second.Element == Float
    {
        var result = Array(repeating: Float.zero, count: magnitudes.count)
        copysign(magnitudes: magnitudes, signs: signs, result: &result)
        return result
    }

    @inlinable public static func copysign<First, Second, Output>(
        magnitudes: First, signs: Second, result: inout Output
    ) where First: AccelerateBuffer, Second: AccelerateBuffer, Output: AccelerateMutableBuffer,
        First.Element == Float, Second.Element == Float, Output.Element == Float
    {
        precondition(magnitudes.count == signs.count && magnitudes.count == result.count)
        var count = Int32(magnitudes.count)
        guard count > 0 else { return }
        magnitudes.withUnsafeBufferPointer { left in
            signs.withUnsafeBufferPointer { right in
                result.withUnsafeMutableBufferPointer { output in
                    vvcopysignf(output.baseAddress!, left.baseAddress!, right.baseAddress!, &count)
                }
            }
        }
    }

    @inlinable public static func copysign<First, Second>(magnitudes: First, signs: Second) -> [Double]
    where First: AccelerateBuffer, Second: AccelerateMutableBuffer,
        First.Element == Double, Second.Element == Double
    {
        var result = Array(repeating: Double.zero, count: magnitudes.count)
        copysign(magnitudes: magnitudes, signs: signs, result: &result)
        return result
    }

    @inlinable public static func copysign<First, Second, Output>(
        magnitudes: First, signs: Second, result: inout Output
    ) where First: AccelerateBuffer, Second: AccelerateBuffer, Output: AccelerateMutableBuffer,
        First.Element == Double, Second.Element == Double, Output.Element == Double
    {
        precondition(magnitudes.count == signs.count && magnitudes.count == result.count)
        var count = Int32(magnitudes.count)
        guard count > 0 else { return }
        magnitudes.withUnsafeBufferPointer { left in
            signs.withUnsafeBufferPointer { right in
                result.withUnsafeMutableBufferPointer { output in
                    vvcopysign(output.baseAddress!, left.baseAddress!, right.baseAddress!, &count)
                }
            }
        }
    }

    @inlinable public static func truncatingRemainder<First, Second>(dividends: First, divisors: Second) -> [Float]
    where First: AccelerateBuffer, Second: AccelerateMutableBuffer,
        First.Element == Float, Second.Element == Float
    {
        var result = Array(repeating: Float.zero, count: dividends.count)
        truncatingRemainder(dividends: dividends, divisors: divisors, result: &result)
        return result
    }

    @inlinable public static func truncatingRemainder<First, Second, Output>(
        dividends: First, divisors: Second, result: inout Output
    ) where First: AccelerateBuffer, Second: AccelerateBuffer, Output: AccelerateMutableBuffer,
        First.Element == Float, Second.Element == Float, Output.Element == Float
    {
        precondition(dividends.count == divisors.count && dividends.count == result.count)
        var count = Int32(dividends.count)
        guard count > 0 else { return }
        dividends.withUnsafeBufferPointer { left in
            divisors.withUnsafeBufferPointer { right in
                result.withUnsafeMutableBufferPointer { output in
                    vvfmodf(output.baseAddress!, left.baseAddress!, right.baseAddress!, &count)
                }
            }
        }
    }

    @inlinable public static func truncatingRemainder<First, Second>(dividends: First, divisors: Second) -> [Double]
    where First: AccelerateBuffer, Second: AccelerateMutableBuffer,
        First.Element == Double, Second.Element == Double
    {
        var result = Array(repeating: Double.zero, count: dividends.count)
        truncatingRemainder(dividends: dividends, divisors: divisors, result: &result)
        return result
    }

    @inlinable public static func truncatingRemainder<First, Second, Output>(
        dividends: First, divisors: Second, result: inout Output
    ) where First: AccelerateBuffer, Second: AccelerateBuffer, Output: AccelerateMutableBuffer,
        First.Element == Double, Second.Element == Double, Output.Element == Double
    {
        precondition(dividends.count == divisors.count && dividends.count == result.count)
        var count = Int32(dividends.count)
        guard count > 0 else { return }
        dividends.withUnsafeBufferPointer { left in
            divisors.withUnsafeBufferPointer { right in
                result.withUnsafeMutableBufferPointer { output in
                    vvfmod(output.baseAddress!, left.baseAddress!, right.baseAddress!, &count)
                }
            }
        }
    }

    @inlinable public static func remainder<First, Second>(dividends: First, divisors: Second) -> [Float]
    where First: AccelerateBuffer, Second: AccelerateMutableBuffer,
        First.Element == Float, Second.Element == Float
    {
        var result = Array(repeating: Float.zero, count: dividends.count)
        remainder(dividends: dividends, divisors: divisors, result: &result)
        return result
    }

    @inlinable public static func remainder<First, Second, Output>(
        dividends: First, divisors: Second, result: inout Output
    ) where First: AccelerateBuffer, Second: AccelerateBuffer, Output: AccelerateMutableBuffer,
        First.Element == Float, Second.Element == Float, Output.Element == Float
    {
        precondition(dividends.count == divisors.count && dividends.count == result.count)
        var count = Int32(dividends.count)
        guard count > 0 else { return }
        dividends.withUnsafeBufferPointer { left in
            divisors.withUnsafeBufferPointer { right in
                result.withUnsafeMutableBufferPointer { output in
                    vvremainderf(output.baseAddress!, left.baseAddress!, right.baseAddress!, &count)
                }
            }
        }
    }

    @inlinable public static func remainder<First, Second>(dividends: First, divisors: Second) -> [Double]
    where First: AccelerateBuffer, Second: AccelerateMutableBuffer,
        First.Element == Double, Second.Element == Double
    {
        var result = Array(repeating: Double.zero, count: dividends.count)
        remainder(dividends: dividends, divisors: divisors, result: &result)
        return result
    }

    @inlinable public static func remainder<First, Second, Output>(
        dividends: First, divisors: Second, result: inout Output
    ) where First: AccelerateBuffer, Second: AccelerateBuffer, Output: AccelerateMutableBuffer,
        First.Element == Double, Second.Element == Double, Output.Element == Double
    {
        precondition(dividends.count == divisors.count && dividends.count == result.count)
        var count = Int32(dividends.count)
        guard count > 0 else { return }
        dividends.withUnsafeBufferPointer { left in
            divisors.withUnsafeBufferPointer { right in
                result.withUnsafeMutableBufferPointer { output in
                    vvremainder(output.baseAddress!, left.baseAddress!, right.baseAddress!, &count)
                }
            }
        }
    }

    @inlinable public static func pow<First, Second>(bases: First, exponents: Second) -> [Float]
    where First: AccelerateBuffer, Second: AccelerateMutableBuffer,
        First.Element == Float, Second.Element == Float
    {
        var result = Array(repeating: Float.zero, count: bases.count)
        pow(bases: bases, exponents: exponents, result: &result)
        return result
    }

    @inlinable public static func pow<First, Second, Output>(
        bases: First, exponents: Second, result: inout Output
    ) where First: AccelerateBuffer, Second: AccelerateBuffer, Output: AccelerateMutableBuffer,
        First.Element == Float, Second.Element == Float, Output.Element == Float
    {
        precondition(bases.count == exponents.count && bases.count == result.count)
        var count = Int32(bases.count)
        guard count > 0 else { return }
        bases.withUnsafeBufferPointer { left in
            exponents.withUnsafeBufferPointer { right in
                result.withUnsafeMutableBufferPointer { output in
                    vvpowf(output.baseAddress!, right.baseAddress!, left.baseAddress!, &count)
                }
            }
        }
    }

    @inlinable public static func pow<First, Second>(bases: First, exponents: Second) -> [Double]
    where First: AccelerateBuffer, Second: AccelerateMutableBuffer,
        First.Element == Double, Second.Element == Double
    {
        var result = Array(repeating: Double.zero, count: bases.count)
        pow(bases: bases, exponents: exponents, result: &result)
        return result
    }

    @inlinable public static func pow<First, Second, Output>(
        bases: First, exponents: Second, result: inout Output
    ) where First: AccelerateBuffer, Second: AccelerateBuffer, Output: AccelerateMutableBuffer,
        First.Element == Double, Second.Element == Double, Output.Element == Double
    {
        precondition(bases.count == exponents.count && bases.count == result.count)
        var count = Int32(bases.count)
        guard count > 0 else { return }
        bases.withUnsafeBufferPointer { left in
            exponents.withUnsafeBufferPointer { right in
                result.withUnsafeMutableBufferPointer { output in
                    vvpow(output.baseAddress!, right.baseAddress!, left.baseAddress!, &count)
                }
            }
        }
    }

    @inlinable public static func atan2<First, Second>(x: First, y: Second) -> [Float]
    where First: AccelerateBuffer, Second: AccelerateMutableBuffer,
        First.Element == Float, Second.Element == Float
    {
        var result = Array(repeating: Float.zero, count: x.count)
        atan2(x: x, y: y, result: &result)
        return result
    }

    @inlinable public static func atan2<First, Second, Output>(
        x: First, y: Second, result: inout Output
    ) where First: AccelerateBuffer, Second: AccelerateBuffer, Output: AccelerateMutableBuffer,
        First.Element == Float, Second.Element == Float, Output.Element == Float
    {
        precondition(x.count == y.count && x.count == result.count)
        var count = Int32(x.count)
        guard count > 0 else { return }
        x.withUnsafeBufferPointer { left in
            y.withUnsafeBufferPointer { right in
                result.withUnsafeMutableBufferPointer { output in
                    vvatan2f(output.baseAddress!, right.baseAddress!, left.baseAddress!, &count)
                }
            }
        }
    }

    @inlinable public static func atan2<First, Second>(x: First, y: Second) -> [Double]
    where First: AccelerateBuffer, Second: AccelerateMutableBuffer,
        First.Element == Double, Second.Element == Double
    {
        var result = Array(repeating: Double.zero, count: x.count)
        atan2(x: x, y: y, result: &result)
        return result
    }

    @inlinable public static func atan2<First, Second, Output>(
        x: First, y: Second, result: inout Output
    ) where First: AccelerateBuffer, Second: AccelerateBuffer, Output: AccelerateMutableBuffer,
        First.Element == Double, Second.Element == Double, Output.Element == Double
    {
        precondition(x.count == y.count && x.count == result.count)
        var count = Int32(x.count)
        guard count > 0 else { return }
        x.withUnsafeBufferPointer { left in
            y.withUnsafeBufferPointer { right in
                result.withUnsafeMutableBufferPointer { output in
                    vvatan2(output.baseAddress!, right.baseAddress!, left.baseAddress!, &count)
                }
            }
        }
    }
}
