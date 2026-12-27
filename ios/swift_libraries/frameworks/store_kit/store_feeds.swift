// News the store would send: messages, purchase intents, storefronts, all of which never come.
//
// Used by games that listen for the store's news.
// Uses a stream nobody writes to, which ends when the listening task is cancelled.
//
// Main parts, in order: waiting, messages, purchase intents, and storefronts.

import Foundation
import UIKit

/// Waits for news that never comes, until the task is cancelled.
struct StoreWaiting {
    private var iterator = AsyncStream<Void> { _ in }.makeAsyncIterator()

    mutating func untilCancelled() async {
        _ = await iterator.next()
    }
}

public struct Message: Sendable {
    public let reason: Message.Reason

    public struct Reason: RawRepresentable, Equatable, Hashable, Sendable {
        public let rawValue: Int

        public init(rawValue: Int) { self.rawValue = rawValue }

        public static let generic = Reason(rawValue: 0)
        public static let priceIncreaseConsent = Reason(rawValue: 1)
        public static let billingIssue = Reason(rawValue: 2)
        public static let winBackOffer = Reason(rawValue: 3)
    }
}

extension Message: Equatable {
    public static func == (lhs: Message, rhs: Message) -> Bool { lhs.reason == rhs.reason }
}

extension Message: Hashable {
    public func hash(into hasher: inout Hasher) {
        hasher.combine(reason)
    }
}

extension Message {
    @MainActor public func display(in scene: UIWindowScene) throws {
        throw StoreKitError.notAvailableInStorefront
    }

    public struct Messages: AsyncSequence, Sendable {
        public typealias Element = Message

        public struct AsyncIterator: AsyncIteratorProtocol {
            public typealias Element = Message.Messages.Element

            var waiting = StoreWaiting()

            public mutating func next() async -> Element? {
                await waiting.untilCancelled()
                return nil
            }
        }

        public func makeAsyncIterator() -> AsyncIterator { AsyncIterator() }
    }

    public static var messages: Message.Messages { Messages() }
}

public struct PurchaseIntent: Equatable, Sendable {
    public let product: Product
    public let offer: Product.SubscriptionOffer?

    @backDeployed(before: iOS 18.0)
    @available(iOS 16.4, *)
    public var id: Product.ID { product.id }

    public static func == (a: PurchaseIntent, b: PurchaseIntent) -> Bool {
        a.product == b.product && a.offer == b.offer
    }
}

extension PurchaseIntent: Identifiable {
    public typealias ID = Product.ID
}

extension PurchaseIntent {
    public struct PurchaseIntents: AsyncSequence {
        public typealias Element = PurchaseIntent

        public struct AsyncIterator: AsyncIteratorProtocol {
            public typealias Element = PurchaseIntent.PurchaseIntents.Element

            var waiting = StoreWaiting()

            public mutating func next() async -> Element? {
                await waiting.untilCancelled()
                return nil
            }
        }

        public func makeAsyncIterator() -> AsyncIterator { AsyncIterator() }
    }

    public static var intents: PurchaseIntent.PurchaseIntents { PurchaseIntents() }
}

public struct Storefront: Identifiable, Sendable {
    public let countryCode: String
    public let id: String

    @usableFromInline
    internal let localeStorage: Locale

    public var currency: Locale.Currency? {
        localeStorage.currency
    }

    @usableFromInline
    internal init(iso3ACountryCode countryCode: String, id: String, locale: Locale) {
        self.countryCode = countryCode
        self.id = id
        localeStorage = locale
    }

    /// A phone without a store has no storefront.
    public static var current: Storefront? {
        get async { nil }
    }
}

extension Storefront {
    public struct Storefronts: AsyncSequence, Sendable {
        public typealias Element = Storefront

        public struct AsyncIterator: AsyncIteratorProtocol {
            public typealias Element = Storefront

            var waiting = StoreWaiting()

            public mutating func next() async -> Storefront? {
                await waiting.untilCancelled()
                return nil
            }
        }

        public func makeAsyncIterator() -> AsyncIterator { AsyncIterator() }
    }

    public static var updates: Storefront.Storefronts { Storefronts() }
}
