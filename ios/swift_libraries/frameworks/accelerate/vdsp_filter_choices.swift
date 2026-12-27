// Choices and the picture filter shared by the vDSP filter files.
//
// Used by the vDSP filter files beside this one.
// Uses plain Swift loops.
//
// Main parts, in order: choices, the picture filter.

@_exported import Accelerate

extension vDSP {
    public enum IntegrationRule {
        case runningSum
        case simpson
        case trapezoidal
    }

    public enum SortOrder: Int32 {
        case ascending = 1
        case descending = -1
    }
}

// Places whose kernel would reach outside the picture become zero.
func convolvePicture<Value: BinaryFloatingPoint>(
    _ source: UnsafeBufferPointer<Value>, _ rowCount: Int, _ columnCount: Int,
    _ factors: UnsafeBufferPointer<Value>, _ kernelRows: Int, _ kernelColumns: Int,
    _ output: UnsafeMutableBufferPointer<Value>
) {
    precondition(source.count >= rowCount * columnCount && output.count >= rowCount * columnCount)
    precondition(factors.count >= kernelRows * kernelColumns)
    let above = kernelRows / 2
    let left = kernelColumns / 2
    for row in 0..<rowCount {
        for column in 0..<columnCount {
            var total: Value = 0
            if row >= above && row + above < rowCount && column >= left && column + left < columnCount {
                for kernelRow in 0..<kernelRows {
                    for kernelColumn in 0..<kernelColumns {
                        let value = source[(row - above + kernelRow) * columnCount + column - left + kernelColumn]
                        let factor = factors[
                            (kernelRows - 1 - kernelRow) * kernelColumns + kernelColumns - 1 - kernelColumn]
                        total += value * factor
                    }
                }
            }
            output[row * columnCount + column] = total
        }
    }
}
