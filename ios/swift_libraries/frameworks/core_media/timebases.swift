// Making and steering timebases, clocks whose speed and position can be set.
//
// Used by games that keep sound and pictures in step.
// Uses CoreMedia's timebase calls.
//
// Main parts, in order: makers, sources, time and rate, timers, notices.

import Foundation
@_exported import CoreMedia

public protocol _CMTimebaseInitTrampoline: _CMInitTrampoline where T == CMTimebase {}

extension CMTimebase: _CMTimebaseInitTrampoline {
    public typealias T = CMTimebase
}

extension _CMTimebaseInitTrampoline {
    public init(sourceClock: CMClock) throws {
        var result: CMTimebase?
        try checkMediaStatus(CMTimebaseCreateWithSourceClock(
            allocator: kCFAllocatorDefault, sourceClock: sourceClock, timebaseOut: &result))
        self.init(referencing: result!)
    }

    public init(masterClock: CMClock) throws {
        try self.init(sourceClock: masterClock)
    }

    public init(sourceTimebase: CMTimebase) throws {
        var result: CMTimebase?
        try checkMediaStatus(CMTimebaseCreateWithSourceTimebase(
            allocator: kCFAllocatorDefault, sourceTimebase: sourceTimebase, timebaseOut: &result))
        self.init(referencing: result!)
    }

    public init(masterTimebase: CMTimebase) throws {
        try self.init(sourceTimebase: masterTimebase)
    }
}

extension CMTimebase {
    public static var typeID: CFTypeID { CMTimebaseGetTypeID() }

    public var sourceTimebase: CMTimebase? { CMTimebaseCopySourceTimebase(self) }

    public var masterTimebase: CMTimebase? { sourceTimebase }

    public var sourceClock: CMClock? { CMTimebaseCopySourceClock(self) }

    public var masterClock: CMClock? { sourceClock }

    public var source: any CMSyncProtocol {
        get { sourceTimebase ?? sourceClock! }
        set {
            // CoreFoundation objects cast to any of these types, so the kind is told apart by type number.
            let object = newValue as AnyObject
            if CFGetTypeID(object) == CMTimebaseGetTypeID() {
                CMTimebaseSetSourceTimebase(self, object as! CMTimebase)
            } else {
                CMTimebaseSetSourceClock(self, object as! CMClock)
            }
        }
    }

    public var master: any CMSyncProtocol {
        get { source }
        set { source = newValue }
    }

    public var ultimateSourceClock: CMClock { CMTimebaseCopyUltimateSourceClock(self) }

    public var ultimateMasterClock: CMClock { ultimateSourceClock }

    public var time: CMTime { CMTimebaseGetTime(self) }

    public func time(
        withTimescale timescale: CMTimeScale, rounding: CMTimeRoundingMethod = .`default`
    ) -> CMTime {
        CMTimebaseGetTimeWithTimeScale(self, timescale: timescale, method: rounding)
    }

    public func setTime(_ time: CMTime) throws {
        try checkMediaStatus(CMTimebaseSetTime(self, time: time))
    }

    public func setAnchorTime(_ anchorTime: CMTime, referenceTime: CMTime) throws {
        try checkMediaStatus(CMTimebaseSetAnchorTime(
            self, timebaseTime: anchorTime, immediateSourceTime: referenceTime))
    }

    public var rate: Double { CMTimebaseGetRate(self) }

    public var timeAndRate: (time: CMTime, rate: Double) {
        var time = CMTime.invalid
        var rate = 0.0
        CMTimebaseGetTimeAndRate(self, timeOut: &time, rateOut: &rate)
        return (time, rate)
    }

    public func setRate(_ rate: Double) throws {
        try checkMediaStatus(CMTimebaseSetRate(self, rate: rate))
    }

    public func setRateAndAnchorTime(rate: Double, anchorTime: CMTime, referenceTime: CMTime) throws {
        try checkMediaStatus(CMTimebaseSetRateAndAnchorTime(
            self, rate: rate, anchorTime: anchorTime, immediateSourceTime: referenceTime))
    }

    public var effectiveRate: Double { CMTimebaseGetEffectiveRate(self) }

    public static let veryLongTimeInterval: CFTimeInterval = 8 * 3600 * 365 * 100
    public static let farFuture: CFAbsoluteTime = veryLongTimeInterval

    public func addTimer(_ timer: Timer, on runloop: RunLoop) throws {
        try checkMediaStatus(CMTimebaseAddTimer(
            self, timer: timer as CFRunLoopTimer, runloop: runloop.getCFRunLoop()))
    }

    public func removeTimer(_ timer: Timer) throws {
        try checkMediaStatus(CMTimebaseRemoveTimer(self, timer: timer as CFRunLoopTimer))
    }

    public func setTimerNextFireTime(_ timer: Timer, fireTime: CMTime) throws {
        try checkMediaStatus(CMTimebaseSetTimerNextFireTime(
            self, timer: timer as CFRunLoopTimer, fireTime: fireTime, flags: 0))
    }

    public func setTimerToFireImmediately(_ timer: Timer) throws {
        try checkMediaStatus(CMTimebaseSetTimerToFireImmediately(self, timer: timer as CFRunLoopTimer))
    }

    public func addTimer<T: DispatchSourceTimer>(_ timer: T) throws {
        try checkMediaStatus(CMTimebaseAddTimerDispatchSource(self, timerSource: timer as! DispatchSource))
    }

    public func removeTimer<T: DispatchSourceTimer>(_ timer: T) throws {
        try checkMediaStatus(CMTimebaseRemoveTimerDispatchSource(self, timerSource: timer as! DispatchSource))
    }

    public func setTimerNextFireTime<T: DispatchSourceTimer>(_ timer: T, fireTime: CMTime) throws {
        try checkMediaStatus(CMTimebaseSetTimerDispatchSourceNextFireTime(
            self, timerSource: timer as! DispatchSource, fireTime: fireTime, flags: 0))
    }

    public func setTimerToFireImmediately<T: DispatchSourceTimer>(_ timer: T) throws {
        try checkMediaStatus(CMTimebaseSetTimerDispatchSourceToFireImmediately(
            self, timerSource: timer as! DispatchSource))
    }

    public func notificationBarrier() throws {
        try checkMediaStatus(CMTimebaseNotificationBarrier(self))
    }

    public static let effectiveRateChanged =
        NSNotification.Name(kCMTimebaseNotification_EffectiveRateChanged as String)
    public static let timeJumped = NSNotification.Name(kCMTimebaseNotification_TimeJumped as String)

    public struct NotificationKey: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
        public typealias _ObjectiveCType = CFString
        public var rawValue: CFString

        public init(rawValue: CFString) { self.rawValue = rawValue }

        public static let eventTime = NotificationKey(rawValue: kCMTimebaseNotificationKey_EventTime)
    }
}
