// Computes the missing Float vector math operations.
//
// Used by games that work with SIMD vectors.
// Uses Swift lanes and Darwin math.
//
// Main parts, in order: lane operations and vector overloads.

import Darwin

public func cos(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.cosf(value[lane])
    }
    return result
}

public func erf(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.erff(value[lane])
    }
    return result
}

public func exp(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.expf(value[lane])
    }
    return result
}

public func fma(_ value: SIMD16<Float>, _ other: SIMD16<Float>, _ addend: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.fmaf(value[lane], other[lane], addend[lane])
    }
    return result
}

public func log(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.logf(value[lane])
    }
    return result
}

public func pow(_ value: SIMD16<Float>, _ other: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.powf(value[lane], other[lane])
    }
    return result
}

public func sin(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.sinf(value[lane])
    }
    return result
}

public func tan(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.tanf(value[lane])
    }
    return result
}

public func acos(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.acosf(value[lane])
    }
    return result
}

public func asin(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.asinf(value[lane])
    }
    return result
}

public func atan(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.atanf(value[lane])
    }
    return result
}

public func cbrt(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.cbrtf(value[lane])
    }
    return result
}

public func cosh(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.coshf(value[lane])
    }
    return result
}

public func erfc(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.erfcf(value[lane])
    }
    return result
}

public func exp2(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.exp2f(value[lane])
    }
    return result
}

public func fmod(_ value: SIMD16<Float>, _ other: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.fmodf(value[lane], other[lane])
    }
    return result
}

public func log2(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.log2f(value[lane])
    }
    return result
}

public func sinh(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.sinhf(value[lane])
    }
    return result
}

public func tanh(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.tanhf(value[lane])
    }
    return result
}

public func acosh(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.acoshf(value[lane])
    }
    return result
}

public func asinh(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.asinhf(value[lane])
    }
    return result
}

public func atan2(_ value: SIMD16<Float>, _ other: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.atan2f(value[lane], other[lane])
    }
    return result
}

public func atanh(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.atanhf(value[lane])
    }
    return result
}

public func cospi(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.__cospif(value[lane])
    }
    return result
}

public func exp10(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.__exp10f(value[lane])
    }
    return result
}

public func expm1(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.expm1f(value[lane])
    }
    return result
}

public func hypot(_ value: SIMD16<Float>, _ other: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.hypotf(value[lane], other[lane])
    }
    return result
}

public func isinf(_ value: SIMD16<Float>) -> SIMD16<Int32> {
    var result = SIMD16<Int32>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = value[lane].isInfinite ? 1 : 0
    }
    return result
}

public func isnan(_ value: SIMD16<Float>) -> SIMD16<Int32> {
    var result = SIMD16<Int32>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = value[lane].isNaN ? 1 : 0
    }
    return result
}

public func log10(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.log10f(value[lane])
    }
    return result
}

public func log1p(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.log1pf(value[lane])
    }
    return result
}

public func round(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.roundf(value[lane])
    }
    return result
}

public func sinpi(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.__sinpif(value[lane])
    }
    return result
}

public func tanpi(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.__tanpif(value[lane])
    }
    return result
}

public func lgamma(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.lgammaf(value[lane])
    }
    return result
}

public func sincos(_ value: SIMD16<Float>) -> (sin: SIMD16<Float>, cos: SIMD16<Float>) {
    (sin(value), cos(value))
}

public func tgamma(_ value: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.tgammaf(value[lane])
    }
    return result
}

public func isfinite(_ value: SIMD16<Float>) -> SIMD16<Int32> {
    var result = SIMD16<Int32>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = value[lane].isFinite ? 1 : 0
    }
    return result
}

public func isnormal(_ value: SIMD16<Float>) -> SIMD16<Int32> {
    var result = SIMD16<Int32>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = value[lane].isNormal ? 1 : 0
    }
    return result
}

public func sincospi(_ value: SIMD16<Float>) -> (sin: SIMD16<Float>, cos: SIMD16<Float>) {
    (sinpi(value), cospi(value))
}

public func nextafter(_ value: SIMD16<Float>, _ other: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.nextafterf(value[lane], other[lane])
    }
    return result
}

public func remainder(_ value: SIMD16<Float>, _ other: SIMD16<Float>) -> SIMD16<Float> {
    var result = SIMD16<Float>(repeating: 0)
    for lane in 0..<value.scalarCount {
        result[lane] = Darwin.remainderf(value[lane], other[lane])
    }
    return result
}
