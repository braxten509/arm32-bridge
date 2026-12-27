// Reads slope measurements as optional Swift numbers.
//
// Used by apps that receive workout odometer data.
// Uses the odometer's Objective-C slope properties.
//
// Main parts, in order: the slope and the maximum absolute slope.

@_exported import CoreMotion

@available(iOS 17, *)
extension CMOdometerData {
    public var slope: Double? { __slope?.doubleValue }
    public var maxAbsSlope: Double? { __maxAbsSlope?.doubleValue }
}
