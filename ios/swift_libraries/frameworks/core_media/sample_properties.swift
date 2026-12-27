// What is known about each sample of a sample buffer, as plain Swift values.
//
// Used by the ready sample buffer types.
// Uses the sample attachment keys and timing values of CoreMedia.
//
// Main parts, in order: per sample attachments, HEVC layer facts, properties, sizes, timings, the list.

import Foundation
@_exported import CoreMedia

extension CMSampleBuffer {
    public struct SampleAttachments: @unchecked Sendable, Equatable {
        private var values: [String: any Sendable]

        public init(_ dictionaryRepresentation: [String: any Sendable] = [:]) {
            values = dictionaryRepresentation
        }

        public var dictionaryRepresentation: [String: any Sendable] { values }

        public subscript(rawAttachment key: String) -> (any Sendable)? {
            get { values[key] }
            set { values[key] = newValue }
        }

        private func flag(_ key: CFString) -> Bool? { (values[key as String] as? NSNumber)?.boolValue }

        private mutating func set(_ key: CFString, _ value: Bool?) {
            values[key as String] = value.map { NSNumber(value: $0) }
        }

        private func number(_ key: CFString) -> Int? { (values[key as String] as? NSNumber)?.intValue }

        private mutating func set(_ key: CFString, _ value: Int?) {
            values[key as String] = value.map { NSNumber(value: $0) }
        }

        public var isNotSync: Bool {
            get { flag(kCMSampleAttachmentKey_NotSync) ?? false }
            set { set(kCMSampleAttachmentKey_NotSync, newValue) }
        }

        public var isPartialSync: Bool {
            get { flag(kCMSampleAttachmentKey_PartialSync) ?? false }
            set { set(kCMSampleAttachmentKey_PartialSync, newValue) }
        }

        public var hasRedundantCoding: Bool? {
            get { flag(kCMSampleAttachmentKey_HasRedundantCoding) }
            set { set(kCMSampleAttachmentKey_HasRedundantCoding, newValue) }
        }

        public var isDependedOnByOthers: Bool? {
            get { flag(kCMSampleAttachmentKey_IsDependedOnByOthers) }
            set { set(kCMSampleAttachmentKey_IsDependedOnByOthers, newValue) }
        }

        public var dependsOnOthers: Bool? {
            get { flag(kCMSampleAttachmentKey_DependsOnOthers) }
            set { set(kCMSampleAttachmentKey_DependsOnOthers, newValue) }
        }

        public var earlierDisplayTimesAllowed: Bool? {
            get { flag(kCMSampleAttachmentKey_EarlierDisplayTimesAllowed) }
            set { set(kCMSampleAttachmentKey_EarlierDisplayTimesAllowed, newValue) }
        }

        public var displayImmediately: Bool {
            get { flag(kCMSampleAttachmentKey_DisplayImmediately) ?? false }
            set { set(kCMSampleAttachmentKey_DisplayImmediately, newValue) }
        }

        public var doNotDisplay: Bool {
            get { flag(kCMSampleAttachmentKey_DoNotDisplay) ?? false }
            set { set(kCMSampleAttachmentKey_DoNotDisplay, newValue) }
        }

        public var hevcTemporalInfo: HEVCTemporalInfo? {
            get {
                let stored = values[kCMSampleAttachmentKey_HEVCTemporalLevelInfo as String]
                return (stored as? NSDictionary).map(HEVCTemporalInfo.init)
            }
            set { values[kCMSampleAttachmentKey_HEVCTemporalLevelInfo as String] = newValue?.dictionary }
        }

        public var hevcTemporalSubLayerAccess: Bool {
            get { flag(kCMSampleAttachmentKey_HEVCTemporalSubLayerAccess) ?? false }
            set { set(kCMSampleAttachmentKey_HEVCTemporalSubLayerAccess, newValue) }
        }

        public var hevcStepwiseTemporalSubLayerAccess: Bool {
            get { flag(kCMSampleAttachmentKey_HEVCStepwiseTemporalSubLayerAccess) ?? false }
            set { set(kCMSampleAttachmentKey_HEVCStepwiseTemporalSubLayerAccess, newValue) }
        }

        public var hevcSyncSampleNALUnitType: Int? {
            get { number(kCMSampleAttachmentKey_HEVCSyncSampleNALUnitType) }
            set { set(kCMSampleAttachmentKey_HEVCSyncSampleNALUnitType, newValue) }
        }

        public var audioIndependentSampleDecoderRefreshCount: Int? {
            get { number(kCMSampleAttachmentKey_AudioIndependentSampleDecoderRefreshCount) }
            set { set(kCMSampleAttachmentKey_AudioIndependentSampleDecoderRefreshCount, newValue) }
        }

        public var cryptorSubsampleAuxiliaryData: Data? {
            get { values["CryptorSubsampleAuxiliaryData"] as? Data }
            set { values["CryptorSubsampleAuxiliaryData"] = newValue }
        }

        public var hdr10PlusPerFrameData: Data? {
            get { values["HDR10PlusPerFrameData"] as? Data }
            set { values["HDR10PlusPerFrameData"] = newValue }
        }

        public static func == (a: SampleAttachments, b: SampleAttachments) -> Bool {
            (a.values as NSDictionary).isEqual(b.values as NSDictionary)
        }
    }

    public struct HEVCTemporalInfo: Equatable, Sendable {
        public var temporalLayerID: Int
        public var profileSpace: Int
        public var tierFlag: Int
        public var profileIndex: Int
        public var profileCompatibilityFlags: Data?
        public var constraintIndicatorFlags: Data?
        public var levelIndex: Int

        public init(
            temporalLayerID: Int, profileSpace: Int, tierFlag: Int, profileIndex: Int,
            profileCompatibilityFlags: Data?, constraintIndicatorFlags: Data?, levelIndex: Int
        ) {
            self.temporalLayerID = temporalLayerID
            self.profileSpace = profileSpace
            self.tierFlag = tierFlag
            self.profileIndex = profileIndex
            self.profileCompatibilityFlags = profileCompatibilityFlags
            self.constraintIndicatorFlags = constraintIndicatorFlags
            self.levelIndex = levelIndex
        }

        init(_ stored: NSDictionary) {
            func number(_ key: CFString) -> Int { (stored[key] as? NSNumber)?.intValue ?? 0 }
            temporalLayerID = number(kCMHEVCTemporalLevelInfoKey_TemporalLevel)
            profileSpace = number(kCMHEVCTemporalLevelInfoKey_ProfileSpace)
            tierFlag = number(kCMHEVCTemporalLevelInfoKey_TierFlag)
            profileIndex = number(kCMHEVCTemporalLevelInfoKey_ProfileIndex)
            profileCompatibilityFlags = stored[kCMHEVCTemporalLevelInfoKey_ProfileCompatibilityFlags] as? Data
            constraintIndicatorFlags = stored[kCMHEVCTemporalLevelInfoKey_ConstraintIndicatorFlags] as? Data
            levelIndex = number(kCMHEVCTemporalLevelInfoKey_LevelIndex)
        }

        var dictionary: [String: any Sendable] {
            var made: [String: any Sendable] = [
                kCMHEVCTemporalLevelInfoKey_TemporalLevel as String: temporalLayerID,
                kCMHEVCTemporalLevelInfoKey_ProfileSpace as String: profileSpace,
                kCMHEVCTemporalLevelInfoKey_TierFlag as String: tierFlag,
                kCMHEVCTemporalLevelInfoKey_ProfileIndex as String: profileIndex,
                kCMHEVCTemporalLevelInfoKey_LevelIndex as String: levelIndex,
            ]
            made[kCMHEVCTemporalLevelInfoKey_ProfileCompatibilityFlags as String] = profileCompatibilityFlags
            made[kCMHEVCTemporalLevelInfoKey_ConstraintIndicatorFlags as String] = constraintIndicatorFlags
            return made
        }
    }
}

extension CMSampleBuffer {
    public struct SampleProperties: Sendable, Equatable {
        public var size: Int?
        public var timing: CMSampleTimingInfo
        public var attachments: SampleAttachments

        public init(size: Int? = nil, timing: CMSampleTimingInfo, attachments: SampleAttachments = .init()) {
            self.size = size
            self.timing = timing
            self.attachments = attachments
        }
    }

    public enum SizePerSample: Sendable {
        case distinct([Int])
        case uniform(Int)
    }

    public enum TimingPerSample: Sendable {
        case distinct([CMSampleTimingInfo])
        case sequential(startingAt: CMSampleTimingInfo)

        @inlinable public static func sequential(
            presentationTimeOfFirstSample: CMTime, uniformDuration: CMTime,
            decodeTimeOfFirstSample: CMTime = .invalid
        ) -> TimingPerSample {
            let first = CMSampleTimingInfo(
                duration: uniformDuration, presentationTimeStamp: presentationTimeOfFirstSample,
                decodeTimeStamp: decodeTimeOfFirstSample
            )
            return .sequential(startingAt: first)
        }
    }

    public struct SamplePropertiesCollection: Sendable, RandomAccessCollection, MutableCollection {
        public typealias Index = Int
        public typealias Indices = Range<Int>
        public typealias Element = SampleProperties

        private var items: [SampleProperties] = []

        public init() {}

        public init(
            sampleCount: Int, sizes: SizePerSample?, timings: TimingPerSample?,
            attachments: [SampleAttachments]? = nil
        ) {
            let none = CMSampleTimingInfo(
                duration: .invalid, presentationTimeStamp: .invalid, decodeTimeStamp: .invalid
            )
            items = Array(repeating: SampleProperties(timing: none), count: sampleCount)
            self.sizes = sizes
            self.timings = timings
            self.attachments = attachments
        }

        public var sizes: SizePerSample? {
            get {
                let known = items.compactMap { $0.size }
                guard known.count == items.count, let first = known.first else { return nil }
                return known.allSatisfy { $0 == first } ? .uniform(first) : .distinct(known)
            }
            set {
                for index in items.indices {
                    switch newValue {
                    case .uniform(let size): items[index].size = size
                    case .distinct(let sizes): items[index].size = index < sizes.count ? sizes[index] : nil
                    case nil: items[index].size = nil
                    }
                }
            }
        }

        public var timings: TimingPerSample? {
            get { items.isEmpty ? nil : .distinct(items.map { $0.timing }) }
            set {
                guard let wanted = newValue else { return }
                switch wanted {
                case .distinct(let timings):
                    for index in items.indices where index < timings.count { items[index].timing = timings[index] }
                case .sequential(let first):
                    var timing = first
                    for index in items.indices {
                        items[index].timing = timing
                        timing.presentationTimeStamp = timing.presentationTimeStamp + timing.duration
                        if timing.decodeTimeStamp.isValid {
                            timing.decodeTimeStamp = timing.decodeTimeStamp + timing.duration
                        }
                    }
                }
            }
        }

        public var attachments: [SampleAttachments]? {
            get { items.isEmpty ? nil : items.map { $0.attachments } }
            set {
                for index in items.indices {
                    let wanted = newValue.flatMap { index < $0.count ? $0[index] : $0.last }
                    items[index].attachments = wanted ?? SampleAttachments()
                }
            }
        }

        public var startIndex: Int { 0 }
        public var endIndex: Int { items.count }
        public var count: Int { items.count }

        public subscript(position: Int) -> SampleProperties {
            get { items[position] }
            set { items[position] = newValue }
        }

        public init(_ elements: some Collection<Element>) { items = Array(elements) }
    }
}

extension CMSampleBuffer.SizePerSample: ExpressibleByArrayLiteral {
    public typealias ArrayLiteralElement = Int

    public init(arrayLiteral elements: Int...) {
        self = elements.count == 1 ? .uniform(elements[0]) : .distinct(elements)
    }
}

extension CMSampleBuffer.SizePerSample: Equatable {}

extension CMSampleBuffer.TimingPerSample: ExpressibleByArrayLiteral {
    public typealias ArrayLiteralElement = CMSampleTimingInfo

    public init(arrayLiteral elements: CMSampleTimingInfo...) { self = .distinct(elements) }
}

extension CMSampleBuffer.TimingPerSample: Equatable {}

extension CMSampleBuffer.SamplePropertiesCollection: ExpressibleByArrayLiteral {
    public typealias ArrayLiteralElement = CMSampleBuffer.SampleProperties

    @inlinable public init(arrayLiteral elements: CMSampleBuffer.SampleProperties...) {
        self.init(elements)
    }
}

extension CMSampleBuffer.SamplePropertiesCollection: Equatable {}
