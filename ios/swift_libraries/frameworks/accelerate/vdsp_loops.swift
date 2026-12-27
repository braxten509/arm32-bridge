// The shared loops behind the vDSP vector operations.
//
// Used by the vDSP files beside this one.
// Uses the buffers' own pointers; the shortest buffer sets the length.
//
// Main parts, in order: the threshold rule, writing from one to four inputs, numbering, reducing, interpolating.

@_exported import Accelerate

extension vDSP {
    public enum ThresholdRule<T: BinaryFloatingPoint> {
        case clampToThreshold
        case zeroFill
        case signedConstant(_: T)
    }
}

func writeValues<Source: AccelerateBuffer, Output: AccelerateMutableBuffer>(
    _ result: inout Output, from source: Source, _ make: (Source.Element) -> Output.Element
) {
    source.withUnsafeBufferPointer { values in
        result.withUnsafeMutableBufferPointer { output in
            for index in 0..<min(output.count, values.count) { output[index] = make(values[index]) }
        }
    }
}

func writeValues<First: AccelerateBuffer, Second: AccelerateBuffer, Output: AccelerateMutableBuffer>(
    _ result: inout Output, from first: First, _ second: Second,
    _ make: (First.Element, Second.Element) -> Output.Element
) {
    first.withUnsafeBufferPointer { one in
        second.withUnsafeBufferPointer { two in
            result.withUnsafeMutableBufferPointer { output in
                for index in 0..<min(output.count, one.count, two.count) {
                    output[index] = make(one[index], two[index])
                }
            }
        }
    }
}

func writeValues<A: AccelerateBuffer, B: AccelerateBuffer, C: AccelerateBuffer, Output: AccelerateMutableBuffer>(
    _ result: inout Output, from a: A, _ b: B, _ c: C, _ make: (A.Element, B.Element, C.Element) -> Output.Element
) {
    a.withUnsafeBufferPointer { one in
        b.withUnsafeBufferPointer { two in
            c.withUnsafeBufferPointer { three in
                result.withUnsafeMutableBufferPointer { output in
                    for index in 0..<min(output.count, one.count, two.count, three.count) {
                        output[index] = make(one[index], two[index], three[index])
                    }
                }
            }
        }
    }
}

func writeValues<A: AccelerateBuffer, B: AccelerateBuffer, C: AccelerateBuffer, D: AccelerateBuffer,
    Output: AccelerateMutableBuffer>(
    _ result: inout Output, from a: A, _ b: B, _ c: C, _ d: D,
    _ make: (A.Element, B.Element, C.Element, D.Element) -> Output.Element
) {
    a.withUnsafeBufferPointer { one in
        b.withUnsafeBufferPointer { two in
            c.withUnsafeBufferPointer { three in
                d.withUnsafeBufferPointer { four in
                    result.withUnsafeMutableBufferPointer { output in
                        for index in 0..<min(output.count, one.count, two.count, three.count, four.count) {
                            output[index] = make(one[index], two[index], three[index], four[index])
                        }
                    }
                }
            }
        }
    }
}

func number<Output: AccelerateMutableBuffer>(_ result: inout Output, _ make: (Int, Int) -> Output.Element) {
    result.withUnsafeMutableBufferPointer { output in
        for index in output.indices { output[index] = make(index, output.count) }
    }
}

func reduceValues<Source: AccelerateBuffer>(
    _ source: Source, _ first: Source.Element, _ join: (Source.Element, Source.Element) -> Source.Element
) -> Source.Element {
    source.withUnsafeBufferPointer { values in values.reduce(first, join) }
}

func position<Source: AccelerateBuffer>(
    in source: Source, _ isBetter: (Source.Element, Source.Element) -> Bool
) -> (UInt, Source.Element) where Source.Element: BinaryFloatingPoint {
    source.withUnsafeBufferPointer { values in
        var best = 0
        for index in values.indices where isBetter(values[index], values[best]) { best = index }
        return (UInt(best), values.isEmpty ? .nan : values[best])
    }
}

// Reads a table between its entries; places outside it give the nearest end.
func interpolated<Value: BinaryFloatingPoint>(_ table: UnsafeBufferPointer<Value>, at place: Value) -> Value {
    guard let first = table.first, let last = table.last else { return 0 }
    if !(place > 0) { return first }
    if place >= Value(table.count - 1) { return last }
    let below = Int(place)
    let part = place - Value(below)
    return table[below] + part * (table[below + 1] - table[below])
}

// Puts each value at its index and draws straight lines between neighbours.
func spread<Value: BinaryFloatingPoint, Output: AccelerateMutableBuffer>(
    _ values: [Value], at indices: [Value], into result: inout Output
) where Output.Element == Value {
    let count = min(values.count, indices.count)
    guard count > 0 else { return }
    var next = 0
    number(&result) { index, _ in
        let place = Value(index)
        while next < count && indices[next] <= place { next += 1 }
        if next == 0 { return values[0] }
        if next == count { return values[count - 1] }
        let part = (place - indices[next - 1]) / (indices[next] - indices[next - 1])
        return values[next - 1] + part * (values[next] - values[next - 1])
    }
}
