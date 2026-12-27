// Computes the missing Float16 vector math operations.
//
// Used by games that work with SIMD vectors.
// Uses Swift lanes and Darwin math.
//
// Main parts, in order: lane operations and vector overloads.

import Darwin

public func abs(_ value: SIMD32<Float16>) -> SIMD32<Float16> {
    var result = SIMD32<Float16>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Swift.abs(value[lane])
    }
    return result
}

public func max(_ value: SIMD32<Float16>, _ other: Float16) -> SIMD32<Float16> {
    var result = SIMD32<Float16>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Swift.max(value[lane], other)
    }
    return result
}

public func max(_ value: SIMD32<Float16>, _ other: SIMD32<Float16>) -> SIMD32<Float16> {
    var result = SIMD32<Float16>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Swift.max(value[lane], other[lane])
    }
    return result
}

public func min(_ value: SIMD32<Float16>, _ other: Float16) -> SIMD32<Float16> {
    var result = SIMD32<Float16>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Swift.min(value[lane], other)
    }
    return result
}

public func min(_ value: SIMD32<Float16>, _ other: SIMD32<Float16>) -> SIMD32<Float16> {
    var result = SIMD32<Float16>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Swift.min(value[lane], other[lane])
    }
    return result
}

public func ceil(_ value: SIMD32<Float16>) -> SIMD32<Float16> {
    var result = SIMD32<Float16>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Float16(Darwin.ceilf(Float(value[lane])))
    }
    return result
}

public func rint(_ value: SIMD32<Float16>) -> SIMD32<Float16> {
    var result = SIMD32<Float16>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Float16(Darwin.rintf(Float(value[lane])))
    }
    return result
}

public func sqrt(_ value: SIMD32<Float16>) -> SIMD32<Float16> {
    var result = SIMD32<Float16>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = value[lane].squareRoot()
    }
    return result
}

public func floor(_ value: SIMD32<Float16>) -> SIMD32<Float16> {
    var result = SIMD32<Float16>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Float16(Darwin.floorf(Float(value[lane])))
    }
    return result
}

public func trunc(_ value: SIMD32<Float16>) -> SIMD32<Float16> {
    var result = SIMD32<Float16>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Float16(Darwin.truncf(Float(value[lane])))
    }
    return result
}
