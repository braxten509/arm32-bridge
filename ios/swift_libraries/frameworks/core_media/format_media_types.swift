// The kind of data a media format holds, as four-letter codes.
//
// Used by games that look at what a sample buffer or track carries.
// Uses CoreMedia's format descriptions and four-letter codes.
//
// Main parts, in order: the bridging protocol, media types, media sub types.

import Foundation
@_exported import CoreMedia

public protocol _CMFormatDescriptionFourCCConvertible: _CMObjectiveCBridgeableWithRawValue,
    CustomStringConvertible where RawValue == UInt32, _ObjectiveCType == NSNumber {}

extension _CMFormatDescriptionFourCCConvertible {
    public var description: String {
        let bytes = [24, 16, 8, 0].map { UInt8(truncatingIfNeeded: rawValue >> $0) }
        return "'" + String(decoding: bytes, as: UTF8.self) + "'"
    }

    public init(string: String) {
        var value: UInt32 = 0
        for byte in string.utf8.prefix(4) { value = value << 8 | UInt32(byte) }
        self.init(rawValue: value)!
    }

    public func _bridgeToObjectiveC() -> NSNumber { NSNumber(value: rawValue) }

    public static func _forceBridgeFromObjectiveC(_ source: NSNumber, result: inout Self?) {
        result = Self(rawValue: source.uint32Value)
    }

    public static func _conditionallyBridgeFromObjectiveC(_ source: NSNumber, result: inout Self?) -> Bool {
        result = Self(rawValue: source.uint32Value)
        return result != nil
    }

    public static func _unconditionallyBridgeFromObjectiveC(_ source: NSNumber?) -> Self {
        Self(rawValue: source?.uint32Value ?? 0)!
    }
}

extension CMFormatDescription {
    public struct MediaType: _CMFormatDescriptionFourCCConvertible, Sendable {
        public typealias _ObjectiveCType = NSNumber
        public var rawValue: CMMediaType

        public init(rawValue: CMMediaType) { self.rawValue = rawValue }

        public static let video = MediaType(rawValue: 0x76696465)
        public static let audio = MediaType(rawValue: 0x736F756E)
        public static let muxed = MediaType(rawValue: 0x6D757878)
        public static let text = MediaType(rawValue: 0x74657874)
        public static let closedCaption = MediaType(rawValue: 0x636C6370)
        public static let subtitle = MediaType(rawValue: 0x7362746C)
        public static let timeCode = MediaType(rawValue: 0x746D6364)
        public static let metadata = MediaType(rawValue: 0x6D657461)
        public static let taggedBufferGroup = MediaType(rawValue: 0x74626772)
    }

    public struct MediaSubType: _CMFormatDescriptionFourCCConvertible, Sendable {
        public typealias _ObjectiveCType = NSNumber
        public var rawValue: FourCharCode

        public init(rawValue: FourCharCode) { self.rawValue = rawValue }

        public static let linearPCM = MediaSubType(rawValue: 0x6C70636D)
        public static let ac3 = MediaSubType(rawValue: 0x61632D33)
        public static let iec60958AC3 = MediaSubType(rawValue: 0x63616333)
        public static let appleIMA4 = MediaSubType(rawValue: 0x696D6134)
        public static let mpeg4AAC = MediaSubType(rawValue: 0x61616320)
        public static let mpeg4CELP = MediaSubType(rawValue: 0x63656C70)
        public static let mpeg4HVXC = MediaSubType(rawValue: 0x68767863)
        public static let mpeg4TwinVQ = MediaSubType(rawValue: 0x74777671)
        public static let mace3 = MediaSubType(rawValue: 0x4D414333)
        public static let mace6 = MediaSubType(rawValue: 0x4D414336)
        public static let uLaw = MediaSubType(rawValue: 0x756C6177)
        public static let aLaw = MediaSubType(rawValue: 0x616C6177)
        public static let qDesign = MediaSubType(rawValue: 0x51444D43)
        public static let qDesign2 = MediaSubType(rawValue: 0x51444D32)
        public static let qualcomm = MediaSubType(rawValue: 0x51636C70)
        public static let mpegLayer1 = MediaSubType(rawValue: 0x2E6D7031)
        public static let mpegLayer2 = MediaSubType(rawValue: 0x2E6D7032)
        public static let mpegLayer3 = MediaSubType(rawValue: 0x2E6D7033)
        public static let midiStream = MediaSubType(rawValue: 0x6D696469)
        public static let parameterValueStream = MediaSubType(rawValue: 0x61707673)
        public static let appleLossless = MediaSubType(rawValue: 0x616C6163)
        public static let mpeg4AAC_HE = MediaSubType(rawValue: 0x61616368)
        public static let mpeg4AAC_LD = MediaSubType(rawValue: 0x6161636C)
        public static let mpeg4AAC_ELD = MediaSubType(rawValue: 0x61616365)
        public static let mpeg4AAC_ELD_SBR = MediaSubType(rawValue: 0x61616366)
        public static let mpeg4AAC_ELD_V2 = MediaSubType(rawValue: 0x61616367)
        public static let mpeg4AAC_HE_V2 = MediaSubType(rawValue: 0x61616370)
        public static let mpeg4AAC_Spatial = MediaSubType(rawValue: 0x61616373)
        public static let mpegD_USAC = MediaSubType(rawValue: 0x75736163)
        public static let amr = MediaSubType(rawValue: 0x73616D72)
        public static let amr_WB = MediaSubType(rawValue: 0x73617762)
        public static let audible = MediaSubType(rawValue: 0x41554442)
        public static let iLBC = MediaSubType(rawValue: 0x696C6263)
        public static let dviIntelIMA = MediaSubType(rawValue: 1836253201)
        public static let microsoftGSM = MediaSubType(rawValue: 1836253233)
        public static let aes3 = MediaSubType(rawValue: 0x61657333)
        public static let enhancedAC3 = MediaSubType(rawValue: 0x65632D33)
        public static let flac = MediaSubType(rawValue: 0x666C6163)
        public static let opus = MediaSubType(rawValue: 0x6F707573)
        public static let aacLCProtected = MediaSubType(rawValue: 0x70616163)
        public static let aacAudibleProtected = MediaSubType(rawValue: 0x61617863)
        public static let pixelFormat_32ARGB = MediaSubType(rawValue: 32)
        public static let pixelFormat_32BGRA = MediaSubType(rawValue: 0x42475241)
        public static let pixelFormat_24RGB = MediaSubType(rawValue: 24)
        public static let pixelFormat_16BE555 = MediaSubType(rawValue: 16)
        public static let pixelFormat_16BE565 = MediaSubType(rawValue: 0x42353635)
        public static let pixelFormat_16LE555 = MediaSubType(rawValue: 0x4C353535)
        public static let pixelFormat_16LE565 = MediaSubType(rawValue: 0x4C353635)
        public static let pixelFormat_16LE5551 = MediaSubType(rawValue: 0x35353531)
        public static let pixelFormat_422YpCbCr8 = MediaSubType(rawValue: 0x32767579)
        public static let pixelFormat_422YpCbCr8_yuvs = MediaSubType(rawValue: 0x79757673)
        public static let pixelFormat_444YpCbCr8 = MediaSubType(rawValue: 0x76333038)
        public static let pixelFormat_4444YpCbCrA8 = MediaSubType(rawValue: 0x76343038)
        public static let pixelFormat_422YpCbCr16 = MediaSubType(rawValue: 0x76323136)
        public static let pixelFormat_422YpCbCr10 = MediaSubType(rawValue: 0x76323130)
        public static let pixelFormat_444YpCbCr10 = MediaSubType(rawValue: 0x76343130)
        public static let pixelFormat_8IndexedGray_WhiteIsZero = MediaSubType(rawValue: 40)
        public static let animation = MediaSubType(rawValue: 0x726C6520)
        public static let cinepak = MediaSubType(rawValue: 0x63766964)
        public static let jpeg = MediaSubType(rawValue: 0x6A706567)
        public static let jpeg_OpenDML = MediaSubType(rawValue: 0x646D6231)
        public static let sorensonVideo = MediaSubType(rawValue: 0x53565131)
        public static let sorensonVideo3 = MediaSubType(rawValue: 0x53565133)
        public static let h263 = MediaSubType(rawValue: 0x68323633)
        public static let h264 = MediaSubType(rawValue: 0x61766331)
        public static let hevc = MediaSubType(rawValue: 0x68766331)
        public static let hevcWithAlpha = MediaSubType(rawValue: 0x6D757861)
        public static let mpeg4Video = MediaSubType(rawValue: 0x6D703476)
        public static let mpeg2Video = MediaSubType(rawValue: 0x6D703276)
        public static let mpeg1Video = MediaSubType(rawValue: 0x6D703176)
        public static let dvcNTSC = MediaSubType(rawValue: 0x64766320)
        public static let dvcPAL = MediaSubType(rawValue: 0x64766370)
        public static let dvcProPAL = MediaSubType(rawValue: 0x64767070)
        public static let dvcPro50NTSC = MediaSubType(rawValue: 0x6476356E)
        public static let dvcPro50PAL = MediaSubType(rawValue: 0x64763570)
        public static let dvcPROHD720p60 = MediaSubType(rawValue: 0x64766870)
        public static let dvcPROHD720p50 = MediaSubType(rawValue: 0x64766871)
        public static let dvcPROHD1080i60 = MediaSubType(rawValue: 0x64766836)
        public static let dvcPROHD1080i50 = MediaSubType(rawValue: 0x64766835)
        public static let dvcPROHD1080p30 = MediaSubType(rawValue: 0x64766833)
        public static let dvcPROHD1080p25 = MediaSubType(rawValue: 0x64766832)
        public static let proRes4444XQ = MediaSubType(rawValue: 0x61703478)
        public static let proRes4444 = MediaSubType(rawValue: 0x61703468)
        public static let proRes422HQ = MediaSubType(rawValue: 0x61706368)
        public static let proRes422 = MediaSubType(rawValue: 0x6170636E)
        public static let proRes422LT = MediaSubType(rawValue: 0x61706373)
        public static let proRes422Proxy = MediaSubType(rawValue: 0x6170636F)
        public static let proResRAW = MediaSubType(rawValue: 0x6170726E)
        public static let proResRAWHQ = MediaSubType(rawValue: 0x61707268)
        public static let mpeg1System = MediaSubType(rawValue: 0x6D703173)
        public static let mpeg2Transport = MediaSubType(rawValue: 0x6D703274)
        public static let mpeg2Program = MediaSubType(rawValue: 0x6D703270)
        public static let dv = MediaSubType(rawValue: 0x64762020)
        public static let embeddedDeviceScreenRecording = MediaSubType(rawValue: 0x69737220)
        public static let cea608 = MediaSubType(rawValue: 0x63363038)
        public static let cea708 = MediaSubType(rawValue: 0x63373038)
        public static let atsc = MediaSubType(rawValue: 0x61746363)
        public static let qt = MediaSubType(rawValue: 0x74657874)
        public static let mobile3GPP = MediaSubType(rawValue: 0x74783367)
        public static let webVTT = MediaSubType(rawValue: 0x77767474)
        public static let timeCode32 = MediaSubType(rawValue: 0x746D6364)
        public static let timeCode64 = MediaSubType(rawValue: 0x74633634)
        public static let counter32 = MediaSubType(rawValue: 0x636E3332)
        public static let counter64 = MediaSubType(rawValue: 0x636E3634)
        public static let icy = MediaSubType(rawValue: 0x69637920)
        public static let id3 = MediaSubType(rawValue: 0x69643320)
        public static let boxed = MediaSubType(rawValue: 0x6D656278)
        public static let emsg = MediaSubType(rawValue: 0x656D7367)
        public static let tbgr = MediaSubType(rawValue: 0x74626772)
    }
}
