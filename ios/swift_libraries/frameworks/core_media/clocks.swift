// Media clocks and timebases, which say what time it is on a media timeline.
//
// Used by games that keep sound and pictures in step.
// Uses CoreMedia's clock and timebase calls.
//
// Main parts, in order: errors, the shared protocol, clocks, timebases.

import Foundation
@_exported import CoreMedia

extension CMClock {
    public struct Error: Sendable {
        public static let missingRequiredParameter = mediaError(-12745)
        public static let invalidParameter = mediaError(-12746)
        public static let allocationFailed = mediaError(-12747)
        public static let unsupportedOperation = mediaError(-12756)
        public static let preferredStartTimeNotAvailable = mediaError(-12758)
    }
}

extension CMTimebase {
    public struct Error: Sendable {
        public static let missingRequiredParameter = mediaError(-12748)
        public static let invalidParameter = mediaError(-12749)
        public static let allocationFailed = mediaError(-12750)
        public static let timerIntervalTooShort = mediaError(-12751)
        public static let readOnly = mediaError(-12757)
    }
}

public struct CMSync: Sendable {}

extension CMSync {
    public struct Error: Sendable {
        public static let missingRequiredParameter = mediaError(-12752)
        public static let invalidParameter = mediaError(-12753)
        public static let allocationFailed = mediaError(-12754)
        public static let rateMustBeNonZero = mediaError(-12755)
    }
}

public protocol CMSyncProtocol: Sendable {
    func rate<T: CMSyncProtocol>(relativeTo clockOrTimebase: T) -> Double
    func rateAndAnchorTime<T: CMSyncProtocol>(
        relativeTo clockOrTimebase: T
    ) throws -> (rate: Double, anchorTime: CMTime, referenceTime: CMTime)
    func convertTime<T: CMSyncProtocol>(_ time: CMTime, to clockOrTimebase: T) -> CMTime
    func mightDrift<T: CMSyncProtocol>(relativeTo clockOrTimebase: T) -> Bool
    var time: CMTime { get }
}

private func rateBetween(_ one: AnyObject, _ other: AnyObject) -> Double {
    CMSyncGetRelativeRate(one as! CMClockOrTimebase, relativeTo: other as! CMClockOrTimebase)
}

private func anchorBetween(
    _ one: AnyObject, _ other: AnyObject
) throws -> (rate: Double, anchorTime: CMTime, referenceTime: CMTime) {
    var rate = 0.0
    var anchor = CMTime.invalid
    var reference = CMTime.invalid
    try checkMediaStatus(CMSyncGetRelativeRateAndAnchorTime(
        one as! CMClockOrTimebase, relativeTo: other as! CMClockOrTimebase,
        relativeRateOut: &rate, anchorTimeOut: &anchor,
        relativeToAnchorTimeOut: &reference))
    return (rate, anchor, reference)
}

private func converted(_ time: CMTime, from: AnyObject, to: AnyObject) -> CMTime {
    CMSyncConvertTime(time, from: from as! CMClockOrTimebase, to: to as! CMClockOrTimebase)
}

extension CMClock: CMSyncProtocol {
    public func rate<T: CMSyncProtocol>(relativeTo relativeToClockOrTimebase: T) -> Double {
        rateBetween(self, relativeToClockOrTimebase as AnyObject)
    }

    public func rateAndAnchorTime<T: CMSyncProtocol>(
        relativeTo clockOrTimebase: T
    ) throws -> (rate: Double, anchorTime: CMTime, referenceTime: CMTime) {
        try anchorBetween(self, clockOrTimebase as AnyObject)
    }

    public func convertTime<T: CMSyncProtocol>(_ time: CMTime, to clockOrTimebase: T) -> CMTime {
        converted(time, from: self, to: clockOrTimebase as AnyObject)
    }

    public func mightDrift<T: CMSyncProtocol>(relativeTo clockOrTimebase: T) -> Bool {
        CMSyncMightDrift(self, clockOrTimebase as AnyObject as! CMClockOrTimebase)
    }
}

extension CMTimebase: CMSyncProtocol {
    public func rate<T: CMSyncProtocol>(relativeTo relativeToClockOrTimebase: T) -> Double {
        rateBetween(self, relativeToClockOrTimebase as AnyObject)
    }

    public func rateAndAnchorTime<T: CMSyncProtocol>(
        relativeTo clockOrTimebase: T
    ) throws -> (rate: Double, anchorTime: CMTime, referenceTime: CMTime) {
        try anchorBetween(self, clockOrTimebase as AnyObject)
    }

    public func convertTime<T: CMSyncProtocol>(_ time: CMTime, to clockOrTimebase: T) -> CMTime {
        converted(time, from: self, to: clockOrTimebase as AnyObject)
    }

    public func mightDrift<T: CMSyncProtocol>(relativeTo clockOrTimebase: T) -> Bool {
        CMSyncMightDrift(self, clockOrTimebase as AnyObject as! CMClockOrTimebase)
    }
}

extension CMClock {
    public static var typeID: CFTypeID { CMClockGetTypeID() }

    public static var hostTimeClock: CMClock { CMClockGetHostTimeClock() }

    public static func convertHostTimeToSystemUnits(_ hostTime: CMTime) -> UInt64 {
        CMClockConvertHostTimeToSystemUnits(hostTime)
    }

    public static func convertSystemUnitsToHostTime(_ systemUnits: UInt64) -> CMTime {
        CMClockMakeHostTimeFromSystemUnits(systemUnits)
    }

    public var time: CMTime { CMClockGetTime(self) }

    public func anchorTime() throws -> (anchorTime: CMTime, referenceTime: CMTime) {
        var anchor = CMTime.invalid
        var reference = CMTime.invalid
        try checkMediaStatus(CMClockGetAnchorTime(self, clockTimeOut: &anchor, referenceClockTimeOut: &reference))
        return (anchor, reference)
    }

    public func mightDrift(relativeTo otherClock: CMClock) -> Bool {
        CMClockMightDrift(self, otherClock: otherClock)
    }

    public func invalidate() { CMClockInvalidate(self) }

    public struct StartTimePattern: Sendable, Hashable {
        public var clockStartTime: CMTime
        public var hostClockStartTime: CMTime
        public var deltaBetweenPreferredStartTimes: CMTime

        public init(clockStartTime: CMTime, hostClockStartTime: CMTime, deltaBetweenPreferredStartTimes: CMTime) {
            self.clockStartTime = clockStartTime
            self.hostClockStartTime = hostClockStartTime
            self.deltaBetweenPreferredStartTimes = deltaBetweenPreferredStartTimes
        }
    }

    // No clock here asks for its media to start at particular times.
    public var implementsPreferredStartTimePattern: Bool { false }

    public func nextPreferredStartTimePattern() -> StartTimePattern? { nil }
}
