// The small values music items are described with: identifiers, artwork, notes, ratings.
//
// Used by programs that import MusicKit and by the item types of this folder.
// Uses Core Graphics colors.
//
// Main parts, in order: the identifier, item protocols, artwork, notes and previews, the kinds.

import CoreGraphics
import Foundation

@frozen public struct MusicItemID: Equatable, Hashable, Sendable, RawRepresentable, ExpressibleByStringLiteral {
    public init(_ rawValue: String) { self.rawValue = rawValue }
    public init(rawValue: String) { self.rawValue = rawValue }
    public init(stringLiteral value: String) { rawValue = value }
    public let rawValue: String
}

extension MusicItemID: Codable {
    public init(from decoder: any Decoder) throws {
        rawValue = try decoder.singleValueContainer().decode(String.self)
    }

    public func encode(to encoder: any Encoder) throws {
        var single = encoder.singleValueContainer()
        try single.encode(rawValue)
    }
}

extension MusicItemID: CustomStringConvertible {
    public var description: String { return rawValue }
}

public protocol MusicItem: Sendable {
    var id: MusicItemID { get }
}

public protocol PlayableMusicItem: MusicItem {
    var playParameters: PlayParameters? { get }
}

public protocol FilterableMusicItem: MusicItem {
    associatedtype FilterType
}

public protocol MusicCatalogSearchable: MusicItem {}
public protocol MusicCatalogChartRequestable: MusicItem {}
public protocol MusicCatalogTopLevelResourceRequesting: MusicItem {}
public protocol MusicRecentlyPlayedRequestable: MusicItem {}
public protocol MusicPersonalRecommendationItem: MusicItem {}
public protocol MusicLibraryAddable: MusicItem {}
public protocol MusicPlaylistAddable: MusicItem {}
public protocol MusicLibrarySearchable: MusicItem {}
public protocol MusicLibrarySectionRequestable {}

public protocol MusicLibraryRequestable: MusicItem {
    associatedtype LibraryFilter
    associatedtype LibrarySortProperties
}

/// How to play an item, as the API wrote it; only the player reads it.
public struct PlayParameters: Equatable, Hashable, Sendable {
    let written: JSONValue
}

extension PlayParameters: Codable {
    public init(from decoder: any Decoder) throws { written = try JSONValue(from: decoder) }
    public func encode(to encoder: any Encoder) throws { try written.encode(to: encoder) }
}

public struct Artwork: Equatable, Hashable, Sendable {
    private struct Written: Codable, Hashable {
        var width: Int?
        var height: Int?
        var url: String?
        var bgColor: String?
        var textColor1: String?
        var textColor2: String?
        var textColor3: String?
        var textColor4: String?
    }

    private let written: Written

    public let maximumWidth: Int
    public let maximumHeight: Int
    public let alternateText: String?
    public let backgroundColor: CGColor?
    public let primaryTextColor: CGColor?
    public let secondaryTextColor: CGColor?
    public let tertiaryTextColor: CGColor?
    public let quaternaryTextColor: CGColor?

    private init(_ written: Written) {
        self.written = written
        maximumWidth = written.width ?? 0
        maximumHeight = written.height ?? 0
        alternateText = nil
        backgroundColor = Artwork.color(written.bgColor)
        primaryTextColor = Artwork.color(written.textColor1)
        secondaryTextColor = Artwork.color(written.textColor2)
        tertiaryTextColor = Artwork.color(written.textColor3)
        quaternaryTextColor = Artwork.color(written.textColor4)
    }

    /// Six hexadecimal digits, red first.
    private static func color(_ digits: String?) -> CGColor? {
        guard let digits, digits.count == 6, let value = UInt32(digits, radix: 16) else { return nil }
        return CGColor(
            srgbRed: CGFloat(value >> 16 & 255) / 255, green: CGFloat(value >> 8 & 255) / 255,
            blue: CGFloat(value & 255) / 255, alpha: 1)
    }

    public func url(width: Int, height: Int) -> URL? {
        guard let template = written.url else { return nil }
        return URL(
            string: template.replacingOccurrences(of: "{w}", with: String(width))
                .replacingOccurrences(of: "{h}", with: String(height)))
    }

    public static func == (a: Artwork, b: Artwork) -> Bool { return a.written == b.written }
    public func hash(into hasher: inout Hasher) { hasher.combine(written) }
}

extension Artwork: Codable {
    public init(from decoder: any Decoder) throws { self.init(try Written(from: decoder)) }
    public func encode(to encoder: any Encoder) throws { try written.encode(to: encoder) }
}

extension Artwork: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "Artwork(\(maximumWidth)x\(maximumHeight))" }
    public var debugDescription: String { return "Artwork(\(maximumWidth)x\(maximumHeight), \(written.url ?? ""))" }
}

public struct EditorialNotes: Equatable, Hashable, Sendable {
    public let short: String?
    public let standard: String?
    public let name: String?
    public let tagline: String?
}

extension EditorialNotes: Codable {
    private enum CodingKeys: String, CodingKey { case short, standard, name, tagline }

    public init(from decoder: any Decoder) throws {
        let keyed = try decoder.container(keyedBy: CodingKeys.self)
        short = try keyed.decodeIfPresent(String.self, forKey: .short)
        standard = try keyed.decodeIfPresent(String.self, forKey: .standard)
        name = try keyed.decodeIfPresent(String.self, forKey: .name)
        tagline = try keyed.decodeIfPresent(String.self, forKey: .tagline)
    }

    public func encode(to encoder: any Encoder) throws {
        var keyed = encoder.container(keyedBy: CodingKeys.self)
        try keyed.encodeIfPresent(short, forKey: .short)
        try keyed.encodeIfPresent(standard, forKey: .standard)
        try keyed.encodeIfPresent(name, forKey: .name)
        try keyed.encodeIfPresent(tagline, forKey: .tagline)
    }
}

extension EditorialNotes: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return standard ?? short ?? "" }
    public var debugDescription: String { return "EditorialNotes(\(description.debugDescription))" }
}

public struct PreviewAsset: Equatable, Hashable, Sendable {
    public let artwork: Artwork?
    public let url: URL?
    public let hlsURL: URL?
}

extension PreviewAsset: Codable {
    private enum CodingKeys: String, CodingKey {
        case artwork, url
        case hlsURL = "hlsUrl"
    }

    public init(from decoder: any Decoder) throws {
        let keyed = try decoder.container(keyedBy: CodingKeys.self)
        artwork = try keyed.decodeIfPresent(Artwork.self, forKey: .artwork)
        url = try keyed.decodeIfPresent(URL.self, forKey: .url)
        hlsURL = try keyed.decodeIfPresent(URL.self, forKey: .hlsURL)
    }

    public func encode(to encoder: any Encoder) throws {
        var keyed = encoder.container(keyedBy: CodingKeys.self)
        try keyed.encodeIfPresent(artwork, forKey: .artwork)
        try keyed.encodeIfPresent(url, forKey: .url)
        try keyed.encodeIfPresent(hlsURL, forKey: .hlsURL)
    }
}

extension PreviewAsset: CustomStringConvertible, CustomDebugStringConvertible {
    public var description: String { return "PreviewAsset(\(url?.absoluteString ?? ""))" }
    public var debugDescription: String { return description }
}

public enum ContentRating: Codable, Equatable, Hashable, Sendable {
    case clean
    case explicit

    public func encode(to encoder: any Encoder) throws {
        var single = encoder.singleValueContainer()
        try single.encode(self == .clean ? "clean" : "explicit")
    }

    public init(from decoder: any Decoder) throws {
        let written = try decoder.singleValueContainer().decode(String.self)
        self = written == "clean" ? .clean : .explicit
    }
}

public enum AudioVariant: CaseIterable, Equatable, Hashable, Sendable {
    case dolbyAtmos
    case dolbyAudio
    case lossless
    case highResolutionLossless
    case lossyStereo
    case spatialAudio

    public static var allCases: [AudioVariant] {
        return [.dolbyAtmos, .dolbyAudio, .lossless, .highResolutionLossless, .lossyStereo, .spatialAudio]
    }

    private static let written = [
        "dolby-atmos", "dolby-audio", "lossless", "hi-res-lossless", "lossy-stereo", "spatial",
    ]
}

extension AudioVariant: Codable {
    public init(from decoder: any Decoder) throws {
        let written = try decoder.singleValueContainer().decode(String.self)
        guard let index = AudioVariant.written.firstIndex(of: written) else {
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "Unknown audio variant " + written))
        }
        self = AudioVariant.allCases[index]
    }

    public func encode(to encoder: any Encoder) throws {
        var single = encoder.singleValueContainer()
        try single.encode(AudioVariant.written[AudioVariant.allCases.firstIndex(of: self) ?? 0])
    }
}

extension AudioVariant: CustomStringConvertible {
    public var description: String {
        return AudioVariant.written[AudioVariant.allCases.firstIndex(of: self) ?? 0]
    }
}

extension Curator {
    public enum Kind: Codable, Equatable, Hashable, Sendable {
        case editorial
        case external

        public func encode(to encoder: any Encoder) throws {
            var single = encoder.singleValueContainer()
            try single.encode(self == .editorial ? "editorial" : "external")
        }

        public init(from decoder: any Decoder) throws {
            let written = try decoder.singleValueContainer().decode(String.self)
            self = written == "external" ? .external : .editorial
        }
    }
}

extension Playlist {
    public enum Kind: Codable, Equatable, Hashable, Sendable {
        case editorial
        case external
        case personalMix
        case replay
        case userShared

        private static let all: [(Playlist.Kind, String)] = [
            (.editorial, "editorial"), (.external, "external"), (.personalMix, "personal-mix"),
            (.replay, "replay"), (.userShared, "user-shared"),
        ]

        public func encode(to encoder: any Encoder) throws {
            var single = encoder.singleValueContainer()
            try single.encode(Kind.all.first { $0.0 == self }?.1 ?? "external")
        }

        public init(from decoder: any Decoder) throws {
            let written = try decoder.singleValueContainer().decode(String.self)
            self = Kind.all.first { $0.1 == written }?.0 ?? .external
        }
    }
}
