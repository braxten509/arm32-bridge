// The named profiles of MPEG-2 video.
//
// Used by games that describe MPEG-2 video.
// Uses CoreMedia's named codes.
//
// Main parts, in order: the profile type, the named profiles, the value maker.

import Foundation
@_exported import CoreMedia

extension CMFormatDescription.Extensions.Value {
    public struct MPEG2VideoProfile: _CMFormatDescriptionFourCCConvertible, @unchecked Sendable {
        public typealias _ObjectiveCType = NSNumber
        public var rawValue: FourCharCode

        public init(rawValue: FourCharCode) { self.rawValue = rawValue }

        public init(rawValue: Int32) { self.rawValue = FourCharCode(bitPattern: rawValue) }

        private static func named<Code: BinaryInteger>(_ code: Code) -> MPEG2VideoProfile {
            MPEG2VideoProfile(rawValue: FourCharCode(truncatingIfNeeded: code))
        }

        public static let hdv_720p30 = named(kCMMPEG2VideoProfile_HDV_720p30)
        public static let hdv_1080i60 = named(kCMMPEG2VideoProfile_HDV_1080i60)
        public static let hdv_1080i50 = named(kCMMPEG2VideoProfile_HDV_1080i50)
        public static let hdv_720p24 = named(kCMMPEG2VideoProfile_HDV_720p24)
        public static let hdv_720p25 = named(kCMMPEG2VideoProfile_HDV_720p25)
        public static let hdv_1080p24 = named(kCMMPEG2VideoProfile_HDV_1080p24)
        public static let hdv_1080p25 = named(kCMMPEG2VideoProfile_HDV_1080p25)
        public static let hdv_1080p30 = named(kCMMPEG2VideoProfile_HDV_1080p30)
        public static let hdv_720p60 = named(kCMMPEG2VideoProfile_HDV_720p60)
        public static let hdv_720p50 = named(kCMMPEG2VideoProfile_HDV_720p50)
        public static let xdcam_HD_1080i60_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_HD_1080i60_VBR35)
        public static let xdcam_HD_1080i50_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_HD_1080i50_VBR35)
        public static let xdcam_HD_1080p24_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_HD_1080p24_VBR35)
        public static let xdcam_HD_1080p25_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_HD_1080p25_VBR35)
        public static let xdcam_HD_1080p30_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_HD_1080p30_VBR35)
        public static let xdcam_EX_720p24_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_EX_720p24_VBR35)
        public static let xdcam_EX_720p25_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_EX_720p25_VBR35)
        public static let xdcam_EX_720p30_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_EX_720p30_VBR35)
        public static let xdcam_EX_720p50_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_EX_720p50_VBR35)
        public static let xdcam_EX_720p60_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_EX_720p60_VBR35)
        public static let xdcam_EX_1080i60_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_EX_1080i60_VBR35)
        public static let xdcam_EX_1080i50_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_EX_1080i50_VBR35)
        public static let xdcam_EX_1080p24_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_EX_1080p24_VBR35)
        public static let xdcam_EX_1080p25_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_EX_1080p25_VBR35)
        public static let xdcam_EX_1080p30_VBR35 = named(kCMMPEG2VideoProfile_XDCAM_EX_1080p30_VBR35)
        public static let xdcam_HD422_720p50_CBR50 = named(kCMMPEG2VideoProfile_XDCAM_HD422_720p50_CBR50)
        public static let xdcam_HD422_720p60_CBR50 = named(kCMMPEG2VideoProfile_XDCAM_HD422_720p60_CBR50)
        public static let xdcam_HD422_1080i60_CBR50 = named(kCMMPEG2VideoProfile_XDCAM_HD422_1080i60_CBR50)
        public static let xdcam_HD422_1080i50_CBR50 = named(kCMMPEG2VideoProfile_XDCAM_HD422_1080i50_CBR50)
        public static let xdcam_HD422_1080p24_CBR50 = named(kCMMPEG2VideoProfile_XDCAM_HD422_1080p24_CBR50)
        public static let xdcam_HD422_1080p25_CBR50 = named(kCMMPEG2VideoProfile_XDCAM_HD422_1080p25_CBR50)
        public static let xdcam_HD422_1080p30_CBR50 = named(kCMMPEG2VideoProfile_XDCAM_HD422_1080p30_CBR50)
        public static let xdcam_HD_540p = named(kCMMPEG2VideoProfile_XDCAM_HD_540p)
        public static let xdcam_HD422_540p = named(kCMMPEG2VideoProfile_XDCAM_HD422_540p)
        public static let xdcam_HD422_720p24_CBR50 = named(kCMMPEG2VideoProfile_XDCAM_HD422_720p24_CBR50)
        public static let xdcam_HD422_720p25_CBR50 = named(kCMMPEG2VideoProfile_XDCAM_HD422_720p25_CBR50)
        public static let xdcam_HD422_720p30_CBR50 = named(kCMMPEG2VideoProfile_XDCAM_HD422_720p30_CBR50)
        public static let xf = named(kCMMPEG2VideoProfile_XF)
    }

    public static func mpeg2VideoProfile(_ mpeg2VideoProfile: MPEG2VideoProfile) -> Self {
        Self(NSNumber(value: mpeg2VideoProfile.rawValue))
    }
}
