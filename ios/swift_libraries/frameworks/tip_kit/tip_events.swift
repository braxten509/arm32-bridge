// Events an app counts, their donations and time ranges, and parameters tips depend on.
//
// Used by tips' rules and by apps when something happens.
// Uses the tip datastore.
//
// Main parts, in order: events and donations, time ranges, donation lists, then parameters.

import Foundation

extension Tips {
    public struct EmptyDonation: Codable, Sendable {
        init() {}

        public func encode(to encoder: any Encoder) throws {
            _ = encoder.container(keyedBy: EmptyKeys.self)
        }

        public init(from decoder: any Decoder) throws {}
    }

    private enum EmptyKeys: CodingKey {}

    public struct DonationTimeRange: Hashable, Codable, Sendable {
        let seconds: Int

        init(seconds: Int) {
            self.seconds = seconds
        }

        public static var minute: DonationTimeRange {
            DonationTimeRange(seconds: 60)
        }

        public static var hour: DonationTimeRange {
            DonationTimeRange(seconds: 3600)
        }

        public static var day: DonationTimeRange {
            DonationTimeRange(seconds: 86_400)
        }

        public static var week: DonationTimeRange {
            DonationTimeRange(seconds: 604_800)
        }

        public static func minutes(_ value: Int) -> DonationTimeRange {
            DonationTimeRange(seconds: value * 60)
        }

        public static func hours(_ value: Int) -> DonationTimeRange {
            DonationTimeRange(seconds: value * 3600)
        }

        public static func days(_ value: Int) -> DonationTimeRange {
            DonationTimeRange(seconds: value * 86_400)
        }

        public static func weeks(_ value: Int) -> DonationTimeRange {
            DonationTimeRange(seconds: value * 604_800)
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.singleValueContainer()
            try container.encode(seconds)
        }

        public init(from decoder: any Decoder) throws {
            seconds = try decoder.singleValueContainer().decode(Int.self)
        }
    }

    public struct DonationLimit: Sendable {
        public let maximumCount: Int
        public let maximumAge: DonationTimeRange?

        public init(maximumCount: Int, maximumAge: DonationTimeRange? = nil) {
            self.maximumCount = maximumCount
            self.maximumAge = maximumAge
        }
    }

    public struct Event<DonationInfo>: Identifiable, Sendable
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable {
        public typealias ID = String

        private let name: String
        let limit: DonationLimit?

        public var id: String {
            name
        }

        public var donations: [Donation] {
            TipStore.shared.donations(of: name).compactMap { kept in
                guard let info = try? JSONDecoder().decode(DonationInfo.self, from: kept.info) else { return nil }
                return Donation(date: kept.date, info: info)
            }
        }

        public init(id: String) where DonationInfo == Tips.EmptyDonation {
            name = id
            limit = nil
        }

        public init(id: String) {
            name = id
            limit = nil
        }

        public init(id: String, donationLimit: DonationLimit) where DonationInfo == Tips.EmptyDonation {
            name = id
            limit = donationLimit
        }

        public init(id: String, donationLimit: DonationLimit) {
            name = id
            limit = donationLimit
        }
    }
}

extension Tips.Event {
    @dynamicMemberLookup
    public struct Donation: Codable, Sendable {
        public let date: Date
        let info: DonationInfo

        init(date: Date, info: DonationInfo) {
            self.date = date
            self.info = info
        }

        public subscript<Value>(dynamicMember keyPath: KeyPath<DonationInfo, Value>) -> Value {
            info[keyPath: keyPath]
        }

        private enum CodingKeys: CodingKey {
            case date
            case info
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.container(keyedBy: CodingKeys.self)
            try container.encode(date, forKey: .date)
            try container.encode(info, forKey: .info)
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            date = try container.decode(Date.self, forKey: .date)
            info = try container.decode(DonationInfo.self, forKey: .info)
        }
    }

    private func keep(_ donation: DonationInfo) {
        guard let data = try? JSONEncoder().encode(donation) else { return }
        TipStore.shared.donate(name: id, info: data, limit: limit)
    }

    public func donate() async where DonationInfo == Tips.EmptyDonation {
        keep(Tips.EmptyDonation())
    }

    public func donate(_ donation: DonationInfo) async {
        keep(donation)
    }

    public func sendDonation(_ completion: (@Sendable () -> Void)? = nil) where DonationInfo == Tips.EmptyDonation {
        keep(Tips.EmptyDonation())
        if let completion {
            DispatchQueue.global().async(execute: completion)
        }
    }

    public func sendDonation(_ donation: DonationInfo, _ completion: (@Sendable () -> Void)? = nil) {
        keep(donation)
        if let completion {
            DispatchQueue.global().async(execute: completion)
        }
    }

    public func deleteDonations() async throws {
        TipStore.shared.deleteDonations(of: id)
    }
}

extension Sequence {
    public func donatedWithin<DonationInfo>(_ timeRange: Tips.DonationTimeRange) -> [Self.Element]
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable,
        Self.Element == Tips.Event<DonationInfo>.Donation {
        let earliest = Date().addingTimeInterval(-Double(timeRange.seconds))
        return filter { $0.date >= earliest }
    }

    public func largestSubset<DonationInfo, Value>(groupedBy keyPath: KeyPath<DonationInfo, Value>) -> [Self.Element]
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable, Value: Hashable,
        Self.Element == Tips.Event<DonationInfo>.Donation {
        let groups = Dictionary(grouping: self) { $0.info[keyPath: keyPath] }
        return groups.values.max { $0.count < $1.count } ?? []
    }

    public func smallestSubset<DonationInfo, Value>(groupedBy keyPath: KeyPath<DonationInfo, Value>) -> [Self.Element]
    where DonationInfo: Decodable, DonationInfo: Encodable, DonationInfo: Sendable, Value: Hashable,
        Self.Element == Tips.Event<DonationInfo>.Donation {
        let groups = Dictionary(grouping: self) { $0.info[keyPath: keyPath] }
        return groups.values.min { $0.count < $1.count } ?? []
    }
}

extension Tips {
    public struct ParameterOption: Sendable {
        let isTransient: Bool

        public static var transient: ParameterOption {
            ParameterOption(isTransient: true)
        }
    }

    public struct Parameter<Value>: Identifiable, Sendable
    where Value: Decodable, Value: Encodable, Value: Sendable {
        public typealias ID = String

        private let name: String
        private let initial: Value
        private let isTransient: Bool

        public var id: String {
            name
        }

        public var wrappedValue: Value {
            get {
                guard let data = TipStore.shared.parameter(name),
                    let value = try? JSONDecoder().decode([Value].self, from: data).first
                else { return initial }
                return value
            }
            set {
                guard let data = try? JSONEncoder().encode([newValue]) else { return }
                TipStore.shared.setParameter(name, data, transient: isTransient)
            }
        }

        public init(
            _ enclosingInstance: (some Any).Type, _ name: String, _ initialValue: Value,
            _ options: Tips.ParameterOption...
        ) {
            self.name = String(describing: enclosingInstance) + "." + name
            initial = initialValue
            isTransient = options.contains { $0.isTransient }
        }

        @_disfavoredOverload
        public init<T>(_ keyPath: KeyPath<T, Value>, _ initialValue: Value, _ options: Tips.ParameterOption...) {
            name = String(describing: keyPath)
            initial = initialValue
            isTransient = options.contains { $0.isTransient }
        }
    }
}
