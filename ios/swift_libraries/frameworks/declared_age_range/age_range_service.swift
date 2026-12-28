// The question of how old the person is: this phone has no Apple account to answer it, and says so.
//
// Used by games that gate features by age.
// Uses SwiftUI's environment.
//
// Main parts, in order: the service and its answers, the calls, and SwiftUI's actions.

import Foundation
import SwiftUI
import UIKit

public struct AgeRangeService: Sendable {
    public static let shared = AgeRangeService()

    public enum Error: LocalizedError {
        case notAvailable
        case invalidRequest
        case invalidAccount
        case declinedOnboarding
        case network
    }

    public enum AgeRangeDeclaration: Sendable {
        case selfDeclared
        case guardianDeclared
        case checkedByOtherMethod
        case guardianCheckedByOtherMethod
        case governmentIDChecked
        case guardianGovernmentIDChecked
        case paymentChecked
        case guardianPaymentChecked
        case confirmed
    }

    public struct ParentalControls: OptionSet, Sendable {
        public let rawValue: Int

        public static let communicationLimits = ParentalControls(rawValue: 1 << 0)
        public static let significantAppChangeApprovalRequired = ParentalControls(rawValue: 1 << 1)

        public init(rawValue: Int) { self.rawValue = rawValue }

        public var description: String {
            var names: [String] = []
            if contains(.communicationLimits) { names.append("communicationLimits") }
            if contains(.significantAppChangeApprovalRequired) { names.append("significantAppChangeApprovalRequired") }
            return "[" + names.joined(separator: ", ") + "]"
        }
    }

    public struct AgeRange: Sendable {
        public var lowerBound: Int?
        public var upperBound: Int?
        public var ageRangeDeclaration: AgeRangeDeclaration?
        public var activeParentalControls: ParentalControls
    }

    public enum Response {
        case declinedSharing
        case sharing(range: AgeRange)
    }

    public enum RegulatoryFeature: Hashable, Sendable {
        case significantAppChangeRequiresAdultNotification
        case significantAppChangeRequiresParentalConsent
        case declaredAgeRangeRequired
    }

    /// Throws `invalidRequest` for ages less than two years apart, as iOS does, and `notAvailable` otherwise.
    public func requestAgeRange(
        ageGates threshold1: Int, _ threshold2: Int? = nil, _ threshold3: Int? = nil,
        in viewController: UIViewController
    ) async throws -> Response {
        try refuse([threshold1, threshold2, threshold3])
    }

    public var isEligibleForAgeFeatures: Bool {
        get async throws { false }
    }

    public var requiredRegulatoryFeatures: Set<RegulatoryFeature> {
        get async throws { [] }
    }

    @MainActor public func showSignificantUpdateAcknowledgment(
        in windowScene: UIWindowScene, updateDescription: String
    ) async throws {
        throw Error.notAvailable
    }

    fileprivate func refuse(_ thresholds: [Int?]) throws -> Response {
        let gates = thresholds.compactMap { $0 }.sorted()
        let tooClose = zip(gates, gates.dropFirst()).contains { $1 - $0 < 2 }
        if tooClose { throw Error.invalidRequest }
        throw Error.notAvailable
    }
}

public struct DeclaredAgeRangeAction: Sendable {
    public func callAsFunction(
        ageGates threshold1: Int, _ threshold2: Int? = nil, _ threshold3: Int? = nil
    ) async throws -> AgeRangeService.Response {
        try AgeRangeService.shared.refuse([threshold1, threshold2, threshold3])
    }
}

public struct SignificantUpdateAction: Sendable {
    public func callAsFunction(updateDescription: String) async throws {
        throw AgeRangeService.Error.notAvailable
    }
}

extension EnvironmentValues {
    public var requestAgeRange: DeclaredAgeRangeAction { DeclaredAgeRangeAction() }

    public var showSignificantUpdateAcknowledgment: SignificantUpdateAction { SignificantUpdateAction() }
}

extension AgeRangeService.Error: Equatable {}
extension AgeRangeService.Error: Hashable {}
extension AgeRangeService.AgeRangeDeclaration: Equatable {}
extension AgeRangeService.AgeRangeDeclaration: Hashable {}
