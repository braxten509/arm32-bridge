// Computes the missing Double vector math operations.
//
// Used by games that work with SIMD vectors.
// Uses Swift lanes and Darwin math.
//
// Main parts, in order: lane operations and vector overloads.

import Darwin
import _DarwinFoundation1

public func cos(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = _DarwinFoundation1.cos(value[lane])
    }
    return result
}

public func erf(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.erf(value[lane])
    }
    return result
}

public func exp(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = _DarwinFoundation1.exp(value[lane])
    }
    return result
}

public func fma(_ value: SIMD4<Double>, _ other: SIMD4<Double>, _ addend: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.fma(value[lane], other[lane], addend[lane])
    }
    return result
}

public func log(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = _DarwinFoundation1.log(value[lane])
    }
    return result
}

public func pow(_ value: SIMD4<Double>, _ other: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.pow(value[lane], other[lane])
    }
    return result
}

public func sin(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = _DarwinFoundation1.sin(value[lane])
    }
    return result
}

public func tan(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.tan(value[lane])
    }
    return result
}

public func acos(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.acos(value[lane])
    }
    return result
}

public func asin(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.asin(value[lane])
    }
    return result
}

public func atan(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.atan(value[lane])
    }
    return result
}

public func cbrt(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.cbrt(value[lane])
    }
    return result
}

public func cosh(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.cosh(value[lane])
    }
    return result
}

public func erfc(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.erfc(value[lane])
    }
    return result
}

public func exp2(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = _DarwinFoundation1.exp2(value[lane])
    }
    return result
}

public func fmod(_ value: SIMD4<Double>, _ other: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.fmod(value[lane], other[lane])
    }
    return result
}

public func log2(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = _DarwinFoundation1.log2(value[lane])
    }
    return result
}

public func sinh(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.sinh(value[lane])
    }
    return result
}

public func tanh(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.tanh(value[lane])
    }
    return result
}

public func acosh(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.acosh(value[lane])
    }
    return result
}

public func asinh(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.asinh(value[lane])
    }
    return result
}

public func atan2(_ value: SIMD4<Double>, _ other: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.atan2(value[lane], other[lane])
    }
    return result
}

public func atanh(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.atanh(value[lane])
    }
    return result
}

public func cospi(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.__cospi(value[lane])
    }
    return result
}

public func exp10(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.__exp10(value[lane])
    }
    return result
}

public func expm1(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.expm1(value[lane])
    }
    return result
}

public func hypot(_ value: SIMD4<Double>, _ other: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.hypot(value[lane], other[lane])
    }
    return result
}

public func isinf(_ value: SIMD4<Double>) -> SIMD4<Int> {
    var result = SIMD4<Int>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = value[lane].isInfinite ? 1 : 0
    }
    return result
}

public func isnan(_ value: SIMD4<Double>) -> SIMD4<Int> {
    var result = SIMD4<Int>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = value[lane].isNaN ? 1 : 0
    }
    return result
}

public func log10(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = _DarwinFoundation1.log10(value[lane])
    }
    return result
}

public func log1p(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.log1p(value[lane])
    }
    return result
}

public func round(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.round(value[lane])
    }
    return result
}

public func sinpi(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.__sinpi(value[lane])
    }
    return result
}

public func tanpi(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.__tanpi(value[lane])
    }
    return result
}

public func lgamma(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.lgamma(value[lane])
    }
    return result
}

public func sincos(_ value: SIMD4<Double>) -> (sin: SIMD4<Double>, cos: SIMD4<Double>) {
    (sin(value), cos(value))
}

public func tgamma(_ value: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.tgamma(value[lane])
    }
    return result
}

public func isfinite(_ value: SIMD4<Double>) -> SIMD4<Int> {
    var result = SIMD4<Int>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = value[lane].isFinite ? 1 : 0
    }
    return result
}

public func isnormal(_ value: SIMD4<Double>) -> SIMD4<Int> {
    var result = SIMD4<Int>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = value[lane].isNormal ? 1 : 0
    }
    return result
}

public func sincospi(_ value: SIMD4<Double>) -> (sin: SIMD4<Double>, cos: SIMD4<Double>) {
    (sinpi(value), cospi(value))
}

public func nextafter(_ value: SIMD4<Double>, _ other: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.nextafter(value[lane], other[lane])
    }
    return result
}

public func remainder(_ value: SIMD4<Double>, _ other: SIMD4<Double>) -> SIMD4<Double> {
    var result = SIMD4<Double>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.remainder(value[lane], other[lane])
    }
    return result
}
