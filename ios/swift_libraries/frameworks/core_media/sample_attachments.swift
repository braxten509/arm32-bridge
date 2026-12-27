// The notes kept with a sample buffer and with each sample in it.
//
// Used by games that mark samples, such as ones to show at once.
// Uses CoreMedia's sample attachment dictionaries.
//
// Main parts, in order: notes of one sample, the list over samples, buffer keys and notices.

import Foundation
@_exported import CoreMedia

extension CMSampleBuffer {
    public struct PerSampleAttachmentsDictionary: Sequence {
        public struct Key: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
            public typealias _ObjectiveCType = CFString
            public var rawValue: CFString

            public init(rawValue: CFString) { self.rawValue = rawValue }

            public static let notSync = Key(rawValue: kCMSampleAttachmentKey_NotSync)
            public static let partialSync = Key(rawValue: kCMSampleAttachmentKey_PartialSync)
            public static let hasRedundantCoding = Key(rawValue: kCMSampleAttachmentKey_HasRedundantCoding)
            public static let isDependedOnByOthers = Key(rawValue: kCMSampleAttachmentKey_IsDependedOnByOthers)
            public static let dependsOnOthers = Key(rawValue: kCMSampleAttachmentKey_DependsOnOthers)
            public static let earlierDisplayTimesAllowed =
                Key(rawValue: kCMSampleAttachmentKey_EarlierDisplayTimesAllowed)
            public static let displayImmediately = Key(rawValue: kCMSampleAttachmentKey_DisplayImmediately)
            public static let doNotDisplay = Key(rawValue: kCMSampleAttachmentKey_DoNotDisplay)
            public static let hevcTemporalLevelInfo = Key(rawValue: kCMSampleAttachmentKey_HEVCTemporalLevelInfo)
            public static let hevcTemporalSubLayerAccess =
                Key(rawValue: kCMSampleAttachmentKey_HEVCTemporalSubLayerAccess)
            public static let hevcStepwiseTemporalSubLayerAccess =
                Key(rawValue: kCMSampleAttachmentKey_HEVCStepwiseTemporalSubLayerAccess)
            public static let hevcSyncSampleNALUnitType =
                Key(rawValue: kCMSampleAttachmentKey_HEVCSyncSampleNALUnitType)
            public static let audioIndependentSampleDecoderRefreshCount =
                Key(rawValue: kCMSampleAttachmentKey_AudioIndependentSampleDecoderRefreshCount)
        }

        public typealias Element = (key: Key, value: Any)

        let entries: NSMutableDictionary

        public struct Iterator: IteratorProtocol {
            var rest: IndexingIterator<[Element]>

            public mutating func next() -> Element? { rest.next() }
        }

        public func makeIterator() -> Iterator {
            let list: [Element] = entries.allKeys.compactMap { name in
                guard let text = name as? String, let value = entries[text] else { return nil }
                return (Key(rawValue: text as CFString), value)
            }
            return Iterator(rest: list.makeIterator())
        }

        public subscript(key: Key) -> Any? {
            get { entries[key.rawValue as String] }
            set {
                if let value = newValue {
                    entries[key.rawValue as String] = value
                } else {
                    entries.removeObject(forKey: key.rawValue as String)
                }
            }
        }
    }

    public struct SampleAttachmentsArray: Collection {
        let list: NSArray

        public var startIndex = 0
        public var endIndex: Int

        public func index(after i: Int) -> Int { i + 1 }

        public subscript(sample: Int) -> PerSampleAttachmentsDictionary {
            get { PerSampleAttachmentsDictionary(entries: list[sample] as! NSMutableDictionary) }
            _modify {
                var entries = self[sample]
                yield &entries
            }
        }
    }

    // The dictionaries belong to the buffer, so writing into them changes the buffer.
    public var sampleAttachments: SampleAttachmentsArray {
        get {
            let list = CMSampleBufferGetSampleAttachmentsArray(self, createIfNecessary: true) as NSArray? ?? []
            return SampleAttachmentsArray(list: list, endIndex: list.count)
        }
        _modify {
            var attachments = self.sampleAttachments
            yield &attachments
        }
    }
}

extension CMSampleBuffer {
    public struct AttachmentKey: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
        public typealias _ObjectiveCType = CFString
        public var rawValue: CFString

        public init(rawValue: CFString) { self.rawValue = rawValue }

        public static let resetDecoderBeforeDecoding =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_ResetDecoderBeforeDecoding)
        public static let drainAfterDecoding =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_DrainAfterDecoding)
        public static let postNotificationWhenConsumed =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_PostNotificationWhenConsumed)
        public static let resumeOutput = AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_ResumeOutput)
        public static let transitionID = AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_TransitionID)
        public static let trimDurationAtStart =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_TrimDurationAtStart)
        public static let trimDurationAtEnd =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_TrimDurationAtEnd)
        public static let speedMultiplier = AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_SpeedMultiplier)
        public static let reverse = AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_Reverse)
        public static let fillDiscontinuitiesWithSilence =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_FillDiscontinuitiesWithSilence)
        public static let emptyMedia = AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_EmptyMedia)
        public static let permanentEmptyMedia =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_PermanentEmptyMedia)
        public static let displayEmptyMediaImmediately =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_DisplayEmptyMediaImmediately)
        public static let endsPreviousSampleDuration =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_EndsPreviousSampleDuration)
        public static let sampleReferenceURL =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_SampleReferenceURL)
        public static let sampleReferenceByteOffset =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_SampleReferenceByteOffset)
        public static let gradualDecoderRefresh =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_GradualDecoderRefresh)
        public static let droppedFrameReason =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_DroppedFrameReason)
        public static let droppedFrameReasonInfo =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_DroppedFrameReasonInfo)
        public static let stillImageLensStabilizationInfo =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_StillImageLensStabilizationInfo)
        public static let cameraIntrinsicMatrix =
            AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_CameraIntrinsicMatrix)
        public static let forceKeyFrame = AttachmentKey(rawValue: kCMSampleBufferAttachmentKey_ForceKeyFrame)
    }

    public static let dataBecameReady =
        NSNotification.Name(kCMSampleBufferNotification_DataBecameReady as String)
    public static let dataFailed = NSNotification.Name(kCMSampleBufferNotification_DataFailed as String)

    public struct NotificationKey: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
        public typealias _ObjectiveCType = CFString
        public var rawValue: CFString

        public init(rawValue: CFString) { self.rawValue = rawValue }

        public static let status =
            NotificationKey(rawValue: kCMSampleBufferNotificationParameter_OSStatus)
    }
}
