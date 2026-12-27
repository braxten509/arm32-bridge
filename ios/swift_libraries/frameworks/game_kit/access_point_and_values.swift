// The Game Center calls and values that Swift adds to the Objective-C classes.
//
// Used by games that open Game Center from a game activity, or show achievements and activities.
// Uses the access point's own call, which shows nothing on a phone without a Game Center account.
//
// Main parts, in order: opening Game Center, what may be shared between tasks, and two values.

@_exported import GameKit
import Foundation

extension GKAccessPoint {
    @objc(triggerAccessPointWithGameActivityDefinitionID:handler:)
    dynamic public func trigger(gameActivityDefinitionID: String, handler: (@Sendable () -> Void)? = nil) {
        trigger(handler: handler ?? {})
    }

    @objc(triggerAccessPointWithGameActivity:handler:)
    dynamic public func trigger(gameActivity: GKGameActivity, handler: (@Sendable () -> Void)? = nil) {
        trigger(handler: handler ?? {})
    }
}

extension GKAccessPoint: @unchecked Sendable {}

extension GKAchievement: @unchecked Sendable {}

extension GKLeaderboardScore: @unchecked Sendable {}

extension GKGameActivityDefinition {
    /// How many can play, when the activity says so.
    final public var playerRange: (any RangeExpression)? {
        let minimum = __minPlayers?.intValue
        let maximum = __maxPlayers?.intValue
        if let minimum {
            if supportsUnlimitedPlayers { return minimum... }
            if let maximum, maximum >= minimum { return minimum...maximum }
            return minimum...
        }
        if let maximum { return ...maximum }
        return nil
    }
}

extension GKAchievementDescription {
    public var rarityPercent: Double? { __rarityPercent?.doubleValue }
}
