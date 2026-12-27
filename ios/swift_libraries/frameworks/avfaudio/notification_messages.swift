// Gives the audio session's and audio component notifications typed Swift messages.
//
// Used by games that observe audio events through NotificationCenter's messages.
// Uses Foundation's message protocols and the notifications AVFAudio posts.
//
// Main parts, in order: component registrations, session activity, deactivation results, and locations.

@_exported import AVFAudio
import Foundation

extension AVAudioUnitComponentManager {
    public struct RegistrationsChangedMessage: NotificationCenter.AsyncMessage {
        public typealias Subject = AVAudioUnitComponentManager

        public static var name: Notification.Name {
            Notification.Name(rawValue: "AVAudioUnitComponentManagerRegistrationsChangedNotification")
        }

        public static func makeNotification(
            _ message: AVAudioUnitComponentManager.RegistrationsChangedMessage
        ) -> Notification {
            Notification(name: name)
        }

        public static func makeMessage(
            _ notification: Notification
        ) -> AVAudioUnitComponentManager.RegistrationsChangedMessage? {
            RegistrationsChangedMessage()
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<AVAudioUnitComponentManager.RegistrationsChangedMessage> {
    public static var registrationsChanged:
        NotificationCenter.BaseMessageIdentifier<AVAudioUnitComponentManager.RegistrationsChangedMessage>
    {
        .init()
    }
}

private let deactivationContextKey = "AVAudioSessionDeactivationContextKey"
private let recommendationKey = "AVAudioSessionResumptionRecommendationKey"

extension AVAudioSession {
    public enum DeactivationResult: Sendable {
        case systemInterruption(AVAudioSession.InterruptionContext)
        case appDeactivated
    }

    public struct DidBecomeActiveMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = AVAudioSession

        public static var name: Notification.Name {
            Notification.Name(rawValue: "AVAudioSessionDidBecomeActiveNotification")
        }

        @MainActor public static func makeNotification(
            _ message: AVAudioSession.DidBecomeActiveMessage
        ) -> Notification {
            Notification(name: name)
        }

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> AVAudioSession.DidBecomeActiveMessage? {
            DidBecomeActiveMessage()
        }
    }

    public struct DidBecomeInactiveMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = AVAudioSession

        public static var name: Notification.Name {
            Notification.Name(rawValue: "AVAudioSessionDidBecomeInactiveNotification")
        }

        public let deactivationResult: AVAudioSession.DeactivationResult

        @MainActor public static func makeNotification(
            _ message: AVAudioSession.DidBecomeInactiveMessage
        ) -> Notification {
            var information: [String: Any] = [:]
            if case .systemInterruption(let context) = message.deactivationResult {
                information[deactivationContextKey] = context
            }
            return Notification(name: name, userInfo: information)
        }

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> AVAudioSession.DidBecomeInactiveMessage? {
            let context = notification.userInfo?[deactivationContextKey] as? AVAudioSession.InterruptionContext
            return DidBecomeInactiveMessage(
                deactivationResult: context.map { .systemInterruption($0) } ?? .appDeactivated)
        }
    }

    public struct ResumptionRecommendationMessage: NotificationCenter.MainActorMessage {
        public typealias Subject = AVAudioSession

        public static var name: Notification.Name {
            Notification.Name(rawValue: "AVAudioSessionResumptionRecommendationNotification")
        }

        public let recommendation: AVAudioSession.ResumptionRecommendation

        @MainActor public static func makeNotification(
            _ message: AVAudioSession.ResumptionRecommendationMessage
        ) -> Notification {
            Notification(name: name, userInfo: [recommendationKey: message.recommendation.rawValue])
        }

        @MainActor public static func makeMessage(
            _ notification: Notification
        ) -> AVAudioSession.ResumptionRecommendationMessage? {
            guard let number = notification.userInfo?[recommendationKey] as? Int,
                let recommendation = AVAudioSession.ResumptionRecommendation(rawValue: number)
            else { return nil }
            return ResumptionRecommendationMessage(recommendation: recommendation)
        }
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<AVAudioSession.DidBecomeActiveMessage> {
    public static var didBecomeActive:
        NotificationCenter.BaseMessageIdentifier<AVAudioSession.DidBecomeActiveMessage>
    {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<AVAudioSession.DidBecomeInactiveMessage> {
    public static var didBecomeInactive:
        NotificationCenter.BaseMessageIdentifier<AVAudioSession.DidBecomeInactiveMessage>
    {
        .init()
    }
}

extension NotificationCenter.MessageIdentifier
where Self == NotificationCenter.BaseMessageIdentifier<AVAudioSession.ResumptionRecommendationMessage> {
    public static var resumptionRecommendation:
        NotificationCenter.BaseMessageIdentifier<AVAudioSession.ResumptionRecommendationMessage>
    {
        .init()
    }
}

extension AVAudioSession.Location {
    @_alwaysEmitIntoClient public static var orientationTop: AVAudioSession.Location {
        Self(rawValue: AVAudioSession.Orientation.top.rawValue)
    }
    @_alwaysEmitIntoClient public static var orientationBottom: AVAudioSession.Location {
        Self(rawValue: AVAudioSession.Orientation.bottom.rawValue)
    }
    @_alwaysEmitIntoClient public static var orientationFront: AVAudioSession.Location {
        Self(rawValue: AVAudioSession.Orientation.front.rawValue)
    }
    @_alwaysEmitIntoClient public static var orientationBack: AVAudioSession.Location {
        Self(rawValue: AVAudioSession.Orientation.back.rawValue)
    }
    @_alwaysEmitIntoClient public static var orientationLeft: AVAudioSession.Location {
        Self(rawValue: AVAudioSession.Orientation.left.rawValue)
    }
    @_alwaysEmitIntoClient public static var orientationRight: AVAudioSession.Location {
        Self(rawValue: AVAudioSession.Orientation.right.rawValue)
    }
    @_alwaysEmitIntoClient public static var polarPatternCardioid: AVAudioSession.Location {
        Self(rawValue: AVAudioSession.PolarPattern.cardioid.rawValue)
    }
    @_alwaysEmitIntoClient public static var polarPatternOmnidirectional: AVAudioSession.Location {
        Self(rawValue: AVAudioSession.PolarPattern.omnidirectional.rawValue)
    }
    @_alwaysEmitIntoClient public static var polarPatternSubcardioid: AVAudioSession.Location {
        Self(rawValue: AVAudioSession.PolarPattern.subcardioid.rawValue)
    }
}
