// A tip: its words, picture, actions, rules and options, and how it stands now.
//
// Used by apps' own tips and by TipKit's views.
// Uses the tip datastore and rules.
//
// Main parts, in order: the protocol, status, the erased tip, then asking about and changing a tip.

import Foundation
import SwiftUI

@_typeEraser(AnyTip)
public protocol Tip: Identifiable, Sendable {
    var id: String { get }
    var title: Text { get }
    var message: Text? { get }
    var image: Image? { get }
    @Tips.ActionBuilder var actions: [Self.Action] { get }
    @Tips.RuleBuilder var rules: [Self.Rule] { get }
    @Tips.OptionsBuilder var options: [any TipOption] { get }
}

extension Tip {
    public var id: String {
        String(describing: Self.self)
    }

    public var message: Text? {
        nil
    }

    public var image: Image? {
        nil
    }

    public var rules: [Self.Rule] {
        []
    }

    public var actions: [Self.Action] {
        []
    }

    public var options: [any TipOption] {
        []
    }

    public typealias Status = Tips.Status
    public typealias InvalidationReason = Tips.InvalidationReason
    public typealias Action = Tips.Action
    public typealias Rule = Tips.Rule
    public typealias Event = Tips.Event
    public typealias Option = TipOption
    public typealias IgnoresDisplayFrequency = Tips.IgnoresDisplayFrequency
    public typealias MaxDisplayCount = Tips.MaxDisplayCount
    public typealias MaxDisplayDuration = Tips.MaxDisplayDuration

    public var status: Self.Status {
        TipStore.shared.status(of: self)
    }

    public var shouldDisplay: Bool {
        status == .available
    }

    public var statusUpdates: AsyncStream<Self.Status> {
        TipStore.shared.updates(of: self)
    }

    public var shouldDisplayUpdates: AsyncMapSequence<AsyncStream<Self.Status>, Bool> {
        statusUpdates.map { $0 == .available }
    }

    public func invalidate(reason: Self.InvalidationReason) {
        TipStore.shared.invalidate(id, reason)
    }

    public func resetEligibility() async {
        TipStore.shared.resetEligibility(id)
    }
}

extension Tips {
    public enum Status: Hashable, Sendable {
        case pending
        case available
        case invalidated(InvalidationReason)
    }

    public enum InvalidationReason: Hashable, Sendable {
        case actionPerformed
        case displayCountExceeded
        case displayDurationExceeded
        case tipClosed
    }
}

public struct AnyTip: Tip {
    let base: any Tip

    public init(_ tip: some Tip) {
        base = tip
    }

    public init(erasing tip: some Tip) {
        base = tip
    }

    public var id: String {
        base.id
    }

    public var title: Text {
        base.title
    }

    public var message: Text? {
        base.message
    }

    public var image: Image? {
        base.image
    }

    public var actions: [AnyTip.Action] {
        base.actions
    }

    public var rules: [AnyTip.Rule] {
        base.rules
    }

    public var options: [any TipOption] {
        base.options
    }
}

/// The type of the tip inside, whatever it is wrapped in.
func kind(of tip: any Tip) -> ObjectIdentifier {
    if let erased = tip as? AnyTip {
        return kind(of: erased.base)
    }
    return ObjectIdentifier(type(of: tip))
}

public struct TipKitError: Error, LocalizedError, Hashable {
    enum Value: Hashable, Sendable {
        case invalidPredicateValueType
        case missingGroupContainerEntitlements
        case tipsDatastoreAlreadyConfigured
    }

    let value: Value

    public static let invalidPredicateValueType = TipKitError(value: .invalidPredicateValueType)
    public static let missingGroupContainerEntitlements = TipKitError(value: .missingGroupContainerEntitlements)
    public static let tipsDatastoreAlreadyConfigured = TipKitError(value: .tipsDatastoreAlreadyConfigured)

    public var description: String {
        switch value {
        case .invalidPredicateValueType: "Invalid predicate value type."
        case .missingGroupContainerEntitlements: "Missing group container entitlements."
        case .tipsDatastoreAlreadyConfigured: "The tips datastore is already configured."
        }
    }

    public var errorDescription: String? {
        description
    }

    public static func ~= (lhs: TipKitError, rhs: any Error) -> Bool {
        (rhs as? TipKitError) == lhs
    }
}
