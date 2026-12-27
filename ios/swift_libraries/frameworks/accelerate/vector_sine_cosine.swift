// Evaluates sine and cosine of the same inputs in one call.
//
// Used by callers that apply a math operation to a whole vector.
// Uses Accelerate's C routines for single and double precision.
//
// Main parts, in order: the allocating and in-place forms of each operation.

@_exported import Accelerate

extension vForce {
    @inlinable public static func sincos<Input, Sines, Cosines>(
        _ vector: Input, sinResult: inout Sines, cosResult: inout Cosines
    ) where Input: AccelerateBuffer, Sines: AccelerateMutableBuffer, Cosines: AccelerateMutableBuffer,
        Input.Element == Float, Sines.Element == Float, Cosines.Element == Float
    {
        precondition(vector.count == sinResult.count && vector.count == cosResult.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            sinResult.withUnsafeMutableBufferPointer { sines in
                cosResult.withUnsafeMutableBufferPointer { cosines in
                    vvsincosf(sines.baseAddress!, cosines.baseAddress!, input.baseAddress!, &count)
                }
            }
        }
    }

    @inlinable public static func sincos<Input, Sines, Cosines>(
        _ vector: Input, sinResult: inout Sines, cosResult: inout Cosines
    ) where Input: AccelerateBuffer, Sines: AccelerateMutableBuffer, Cosines: AccelerateMutableBuffer,
        Input.Element == Double, Sines.Element == Double, Cosines.Element == Double
    {
        precondition(vector.count == sinResult.count && vector.count == cosResult.count)
        var count = Int32(vector.count)
        guard count > 0 else { return }
        vector.withUnsafeBufferPointer { input in
            sinResult.withUnsafeMutableBufferPointer { sines in
                cosResult.withUnsafeMutableBufferPointer { cosines in
                    vvsincos(sines.baseAddress!, cosines.baseAddress!, input.baseAddress!, &count)
                }
            }
        }
    }
}
