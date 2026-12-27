// Turns sound strength into decibels
//
// Used by games that process audio or other lists of numbers.
// Uses Plain Swift loops, one value at a time.
//
// Main parts, in order: power, amplitude.

import Foundation
@_exported import Accelerate

extension vDSP {
    public static func powerToDecibels<U>(_ power: U, zeroReference: Float) -> [Float]
    where U: AccelerateBuffer, U.Element == Float
    {
        var result = [Float](repeating: 0, count: power.count)
        convert(power: power, toDecibels: &result, zeroReference: zeroReference)
        return result
    }

    public static func convert<U, V>(power: U, toDecibels decibels: inout V, zeroReference: Float)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float, V.Element == Float
    {
        writeValues(&decibels, from: power) { 10 * log10($0 / zeroReference) }
    }

    public static func amplitudeToDecibels<U>(_ amplitude: U, zeroReference: Float) -> [Float]
    where U: AccelerateBuffer, U.Element == Float
    {
        var result = [Float](repeating: 0, count: amplitude.count)
        convert(amplitude: amplitude, toDecibels: &result, zeroReference: zeroReference)
        return result
    }

    public static func convert<U, V>(amplitude: U, toDecibels decibels: inout V, zeroReference: Float)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Float, V.Element == Float
    {
        writeValues(&decibels, from: amplitude) { 20 * log10($0 / zeroReference) }
    }

    public static func powerToDecibels<U>(_ power: U, zeroReference: Double) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: power.count)
        convert(power: power, toDecibels: &result, zeroReference: zeroReference)
        return result
    }

    public static func convert<U, V>(power: U, toDecibels decibels: inout V, zeroReference: Double)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        writeValues(&decibels, from: power) { 10 * Swift._log10($0 / zeroReference) }
    }

    public static func amplitudeToDecibels<U>(_ amplitude: U, zeroReference: Double) -> [Double]
    where U: AccelerateBuffer, U.Element == Double
    {
        var result = [Double](repeating: 0, count: amplitude.count)
        convert(amplitude: amplitude, toDecibels: &result, zeroReference: zeroReference)
        return result
    }

    public static func convert<U, V>(amplitude: U, toDecibels decibels: inout V, zeroReference: Double)
    where U: AccelerateBuffer, V: AccelerateMutableBuffer, U.Element == Double, V.Element == Double
    {
        writeValues(&decibels, from: amplitude) { 20 * Swift._log10($0 / zeroReference) }
    }
}
