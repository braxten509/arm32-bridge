// The values that describe how a video picture is coloured, shaped and packed.
//
// Used by games that build formats for wide-colour, two-eye or all-around video.
// Uses CoreMedia's named constants.
//
// Main parts, in order: named choices, the colour volume record and its byte form.

import Foundation
@_exported import CoreMedia

extension CMFormatDescription.Extensions.Value {
    @frozen
    public struct LogTransferFunction: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
        public typealias _ObjectiveCType = CFString
        public var rawValue: CFString

        public init(rawValue: CFString) { self.rawValue = rawValue }

        public static let appleLog = Self(rawValue: kCMFormatDescriptionLogTransferFunction_AppleLog)
        public static let appleLog2 = Self(rawValue: kCMFormatDescriptionLogTransferFunction_AppleLog2)
    }

    public static func logTransferFunction(_ logTransferFunction: LogTransferFunction) -> Self {
        Self(logTransferFunction.rawValue)
    }

    public struct HeroEye: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
        public typealias _ObjectiveCType = CFString
        public var rawValue: CFString

        public init(rawValue: CFString) { self.rawValue = rawValue }

        public static let left = Self(rawValue: kCMFormatDescriptionHeroEye_Left)
        public static let right = Self(rawValue: kCMFormatDescriptionHeroEye_Right)
    }

    public static func heroEye(_ heroEye: HeroEye) -> Self { Self(heroEye.rawValue) }

    public struct ProjectionKind: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
        public typealias _ObjectiveCType = CFString
        public var rawValue: CFString

        public init(rawValue: CFString) { self.rawValue = rawValue }

        public static let rectilinear = Self(rawValue: kCMFormatDescriptionProjectionKind_Rectilinear)
        public static let equirectangular = Self(rawValue: kCMFormatDescriptionProjectionKind_Equirectangular)
        public static let halfEquirectangular =
            Self(rawValue: kCMFormatDescriptionProjectionKind_HalfEquirectangular)
        public static let parametricImmersive =
            Self(rawValue: kCMFormatDescriptionProjectionKind_ParametricImmersive)
        public static let appleImmersiveVideo =
            Self(rawValue: kCMFormatDescriptionProjectionKind_AppleImmersiveVideo)
    }

    public static func projectionKind(_ projectionKind: ProjectionKind) -> Self { Self(projectionKind.rawValue) }

    public struct ViewPackingKind: _CMObjectiveCBridgeableWithRawValue, @unchecked Sendable {
        public typealias _ObjectiveCType = CFString
        public var rawValue: CFString

        public init(rawValue: CFString) { self.rawValue = rawValue }

        public static let sideBySide = Self(rawValue: kCMFormatDescriptionViewPackingKind_SideBySide)
        public static let overUnder = Self(rawValue: kCMFormatDescriptionViewPackingKind_OverUnder)
    }

    public static func viewPackingKind(_ viewPackingKind: ViewPackingKind) -> Self {
        Self(viewPackingKind.rawValue)
    }
}

extension CMFormatDescription.Extensions.Value {
    public struct ContentColorVolume: Sendable, Hashable, RawRepresentable {
        @frozen
        public struct ColorVolume: Sendable, Hashable {
            public var green: Int32
            public var blue: Int32
            public var red: Int32

            public init(green: Int32, blue: Int32, red: Int32) {
                self.green = green
                self.blue = blue
                self.red = red
            }
        }

        @frozen
        public struct ColorPrimaries: Sendable, Hashable {
            public var x: ColorVolume
            public var y: ColorVolume

            public init(x: ColorVolume, y: ColorVolume) {
                self.x = x
                self.y = y
            }
        }

        public var colorPrimaries: ColorPrimaries?
        public var minimumLuminance: UInt32?
        public var maximumLuminance: UInt32?
        public var averageLuminance: UInt32?

        public init(
            colorPrimaries: ColorPrimaries? = nil, minimumLuminance: UInt32? = nil,
            maximumLuminance: UInt32? = nil, averageLuminance: UInt32? = nil
        ) {
            self.colorPrimaries = colorPrimaries
            self.minimumLuminance = minimumLuminance
            self.maximumLuminance = maximumLuminance
            self.averageLuminance = averageLuminance
        }

        // The bytes follow the "content colour volume" note of the H.265 video standard: a flag byte, then
        // the numbers the flags name, each in four bytes with the biggest part first.
        public var rawValue: CMFormatDescription.Extensions.Value {
            var flags: UInt8 = 0
            var numbers: [UInt32] = []
            if let primaries = colorPrimaries {
                flags |= 0x20
                let pairs = [
                    (primaries.x.green, primaries.y.green), (primaries.x.blue, primaries.y.blue),
                    (primaries.x.red, primaries.y.red),
                ]
                numbers += pairs.flatMap { [UInt32(bitPattern: $0.0), UInt32(bitPattern: $0.1)] }
            }
            let levels: [(UInt32?, UInt8)] = [
                (minimumLuminance, 0x10), (maximumLuminance, 0x08), (averageLuminance, 0x04),
            ]
            for case let (level?, flag) in levels {
                flags |= flag
                numbers.append(level)
            }
            var bytes = Data([flags])
            for number in numbers {
                withUnsafeBytes(of: number.bigEndian) { bytes.append(contentsOf: $0) }
            }
            return CMFormatDescription.Extensions.Value(bytes as NSData)
        }

        public init?(rawValue: CMFormatDescription.Extensions.Value) {
            guard let data = rawValue.propertyListRepresentation as? NSData else { return nil }
            var bytes = [UInt8](data as Data)[...]
            guard let flags = bytes.popFirst() else { return nil }
            func next() -> UInt32? {
                guard bytes.count >= 4 else { return nil }
                defer { bytes.removeFirst(4) }
                return bytes.prefix(4).reduce(0) { $0 << 8 | UInt32($1) }
            }
            var primaries: ColorPrimaries?
            if flags & 0x20 != 0 {
                var numbers: [Int32] = []
                for _ in 0..<6 {
                    guard let number = next() else { return nil }
                    numbers.append(Int32(bitPattern: number))
                }
                primaries = ColorPrimaries(
                    x: ColorVolume(green: numbers[0], blue: numbers[2], red: numbers[4]),
                    y: ColorVolume(green: numbers[1], blue: numbers[3], red: numbers[5]))
            }
            var levels: [UInt32?] = [nil, nil, nil]
            for (position, flag) in [UInt8(0x10), 0x08, 0x04].enumerated() where flags & flag != 0 {
                guard let level = next() else { return nil }
                levels[position] = level
            }
            self.init(
                colorPrimaries: primaries, minimumLuminance: levels[0], maximumLuminance: levels[1],
                averageLuminance: levels[2])
        }
    }
}
