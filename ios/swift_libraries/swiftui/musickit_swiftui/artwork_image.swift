// MusicKit's picture of an item, its picker and its offer to subscribe, in SwiftUI.
//
// Used by programs that import MusicKit beside SwiftUI.
// Uses `AsyncImage` for artwork a program decoded; there is no music to pick and no offer to make.
//
// Main parts, in order: the artwork, the picker, then the subscription offer.

import CoreGraphics
import Foundation
@_exported import MusicKit
import SwiftUI

@MainActor @preconcurrency public struct ArtworkImage: View {
    private let artwork: Artwork
    private let width: CGFloat?
    private let height: CGFloat?

    private nonisolated init(artwork: Artwork, width: CGFloat?, height: CGFloat?) {
        (self.artwork, self.width, self.height) = (artwork, width, height)
    }

    nonisolated public init(_ artwork: Artwork, width: CGFloat, height: CGFloat) {
        self.init(artwork: artwork, width: width, height: height)
    }

    nonisolated public init(_ artwork: Artwork, width: CGFloat) {
        self.init(artwork: artwork, width: width, height: nil)
    }

    nonisolated public init(_ artwork: Artwork, height: CGFloat) {
        self.init(artwork: artwork, width: nil, height: height)
    }

    /// The side not given keeps the artwork's own shape.
    private var size: CGSize {
        var shape: CGFloat = 1
        if artwork.maximumWidth > 0 && artwork.maximumHeight > 0 {
            shape = CGFloat(artwork.maximumWidth) / CGFloat(artwork.maximumHeight)
        }
        let wide = drawable(width ?? drawable(height ?? 0) * shape)
        return CGSize(width: wide, height: drawable(height ?? wide / shape))
    }

    // A side a program asked for, as one that can be drawn: a number, not below nothing, not boundless.
    private func drawable(_ length: CGFloat) -> CGFloat {
        return length.isNaN ? 0 : min(max(length, 0), 4096)
    }

    @MainActor @preconcurrency public var body: some View {
        AsyncImage(url: artwork.url(width: Int(size.width * 3), height: Int(size.height * 3))) { image in
            image.resizable()
        } placeholder: {
            Color(cgColor: artwork.backgroundColor ?? CGColor(gray: 0.5, alpha: 0.3))
        }
        .frame(width: size.width, height: size.height)
    }
}

extension ArtworkImage: Sendable {}

// MARK: The picker

public protocol PickableMusicItem: MusicItem, Decodable, Encodable, Hashable {}

extension MusicVideo: PickableMusicItem {}
extension Song: PickableMusicItem {}
extension Track: PickableMusicItem {}

/// What the picker shows where there is no music: that there is none, and a way out.
private struct EmptyPicker: View {
    let title: Text?
    @Binding var isPresented: Bool

    var body: some View {
        VStack(spacing: 16) {
            (title ?? Text("Music")).font(.headline)
            Spacer()
            Image(systemName: "music.note.list").font(.largeTitle)
            Text("Apple Music is not available on this device.")
            Spacer()
            Button("Cancel") { isPresented = false }
        }
        .padding()
    }
}

extension View {
    private func emptyPicker(_ isPresented: Binding<Bool>, _ title: Text?) -> some View {
        return sheet(isPresented: isPresented) { EmptyPicker(title: title, isPresented: isPresented) }
    }

    @MainActor @preconcurrency public func musicPicker<Selection>(
        isPresented: Binding<Bool>, title: Text? = nil, selection: Binding<Selection?>
    ) -> some View where Selection: PickableMusicItem {
        return emptyPicker(isPresented, title)
    }

    @MainActor @preconcurrency public func musicPicker<Selection>(
        isPresented: Binding<Bool>, title: Text? = nil, selection: Binding<[Selection]>
    ) -> some View where Selection: PickableMusicItem {
        return emptyPicker(isPresented, title)
    }

    @MainActor @preconcurrency public func musicPicker<Selection>(
        isPresented: Binding<Bool>, title: Text? = nil, selection: Binding<MusicItemCollection<Selection>>
    ) -> some View where Selection: PickableMusicItem {
        return emptyPicker(isPresented, title)
    }
}

// MARK: The subscription offer

public struct MusicSubscriptionOffer {}

extension MusicSubscriptionOffer {
    public struct Action: RawRepresentable, Equatable, Hashable, Sendable {
        public init(_ rawValue: String) { self.rawValue = rawValue }
        public init(rawValue: String) { self.rawValue = rawValue }
        public let rawValue: String
        public static let subscribe = Action("subscribe")
    }

    public struct MessageIdentifier: RawRepresentable, Equatable, Hashable, Sendable {
        public init(_ rawValue: String) { self.rawValue = rawValue }
        public init(rawValue: String) { self.rawValue = rawValue }
        public let rawValue: String
        public static let join = MessageIdentifier("join")
        public static let addMusic = MessageIdentifier("addMusic")
        public static let playMusic = MessageIdentifier("playMusic")
    }

    public struct Options: Sendable {
        public var action: MusicSubscriptionOffer.Action
        public var messageIdentifier: MusicSubscriptionOffer.MessageIdentifier
        public var itemID: MusicItemID?
        public var affiliateToken: String?
        public var campaignToken: String?

        public static let `default` = Options()

        public init(
            action: MusicSubscriptionOffer.Action = .subscribe,
            messageIdentifier: MusicSubscriptionOffer.MessageIdentifier = .join, itemID: MusicItemID? = nil,
            affiliateToken: String? = nil, campaignToken: String? = nil
        ) {
            (self.action, self.messageIdentifier, self.itemID) = (action, messageIdentifier, itemID)
            (self.affiliateToken, self.campaignToken) = (affiliateToken, campaignToken)
        }
    }
}

extension MusicSubscriptionOffer.Options: Equatable {}
extension MusicSubscriptionOffer.Options: Hashable {}

extension MusicSubscriptionOffer.Options: CustomStringConvertible {
    public var description: String { return "Options(\(action), \(messageIdentifier))" }
}

extension MusicSubscriptionOffer.Action: CustomStringConvertible {
    public var description: String { return rawValue }
}

extension MusicSubscriptionOffer.MessageIdentifier: CustomStringConvertible {
    public var description: String { return rawValue }
}

extension View {
    /// No subscription is sold here: the offer fails to load and takes itself down.
    nonisolated public func musicSubscriptionOffer(
        isPresented: Binding<Bool>, options: MusicSubscriptionOffer.Options = .default,
        onLoadCompletion: @escaping ((any Error)?) -> Void = { _ in }
    ) -> some View {
        return onChange(of: isPresented.wrappedValue, initial: true) { _, asked in
            guard asked else { return }
            isPresented.wrappedValue = false
            onLoadCompletion(MusicSubscription.Error.unknown)
        }
    }
}
