// Runs an intent as the system would: its dependencies and required values, its work, then what it asks to run next.
//
// Used by buttons, toggles and controls with intents, and by `callAsFunction`.
// Uses the dependency manager, and UIKit's way of opening links through the Objective-C runtime: a library that
// imports both UIKit and AppIntents pulls in `_AppIntents_UIKit`, which needs this one first.
//
// Main parts, in order: running, the `callAsFunction` calls, and the intent that opens a link.

import Foundation

/// Performs `intent` and then every intent its result asks for; gives back the first result.
@discardableResult
public func _gamebridgePerform<Intent: AppIntent>(_ intent: Intent) async throws -> Intent.PerformResult {
    try await resolveNeeds(of: intent)
    if Intent.PerformResult.self == Never.self, let linked = intent as? any URLRepresentableIntent {
        await openRepresentation(of: linked)
        // An intent that is only a link has no result to give back.
        throw CancellationError()
    }
    let result = try await work(of: intent)
    var next = (result as? any FollowingIntent)?.followingIntent
    var turns = 0
    // A chain of intents that never ends is stopped, as the system stops one that runs too long.
    while let following = next, turns < 16 {
        next = try await performFollowing(following)
        turns += 1
    }
    return result
}

private func performFollowing<Intent: AppIntent>(_ intent: Intent) async throws -> (any AppIntent)? {
    try await resolveNeeds(of: intent)
    if Intent.PerformResult.self == Never.self, let linked = intent as? any URLRepresentableIntent {
        await openRepresentation(of: linked)
        return nil
    }
    let result = try await work(of: intent)
    return (result as? any FollowingIntent)?.followingIntent
}

/// The intent's own work, and what it asked to have done in front when it stopped for that.
private func work<Intent: AppIntent>(of intent: Intent) async throws -> Intent.PerformResult {
    do {
        return try await intent.perform()
    } catch let stop as AppIntentError where stop.continuation != nil {
        try await stop.continuation?()
        throw stop
    }
}

private func openRepresentation(of intent: some URLRepresentableIntent) async {
    if let address = await intent.urlRepresentation { await openLink(address) }
}

/// What has to be there before the intent's work: what it depends on, then its required values.
private func resolveNeeds(of intent: Any) async throws {
    let children = Mirror(reflecting: intent).children
    for child in children {
        if let dependency = child.value as? any ResolvableDependency {
            try await dependency.resolve()
        }
    }
    // An options provider may use a dependency, so the values come second.
    for child in children {
        if let parameter = child.value as? any RequiredParameter {
            try await parameter.resolveValue()
        }
    }
}

extension AppIntent {
    public func callAsFunction(donate donateOnCompletion: Bool = true) async throws -> PerformResult.Value
    where PerformResult: ReturnsValue {
        let result = try await _gamebridgePerform(self)
        if donateOnCompletion { _ = try? await IntentDonationManager.shared.donate(intent: self) }
        guard let value = result.value else { throw AppIntentError.Unrecoverable.unknown }
        return value
    }

    public func callAsFunction(donate donateOnCompletion: Bool = true) async throws
    where PerformResult.Value == Never {
        _ = try await _gamebridgePerform(self)
        if donateOnCompletion { _ = try? await IntentDonationManager.shared.donate(intent: self) }
    }
}

public struct OpenURLIntent: SystemIntent, URLRepresentableIntent {
    public static var title: LocalizedStringResource = "Open URL"

    public static var urlRepresentation: IntentURLRepresentation<OpenURLIntent> {
        IntentURLRepresentation(place: { $0.url.absoluteString })
    }

    @IntentParameter public var url: URL

    public init() {}

    public init(_ url: URL) {
        self.url = url
    }

    public init(urlRepresentable: some URLRepresentableEnum) throws {
        guard let address = urlRepresentable.urlRepresentation else { throw URLError(.badURL) }
        self.init(address)
    }

    public init(urlRepresentable: some URLRepresentableEntity) async throws {
        guard let address = await urlRepresentable.urlRepresentation else { throw URLError(.badURL) }
        self.init(address)
    }

    public func perform() async throws -> IntentResultContainer<Never, Never, Never, Never> {
        let address = url
        await openLink(address)
        return IntentResultContainer()
    }
}

/// Opens `address` as `UIApplication.shared.open` does.
@MainActor private func openLink(_ address: URL) {
    let shared = NSSelectorFromString("sharedApplication")
    let open = NSSelectorFromString("openURL:options:completionHandler:")
    guard let type = NSClassFromString("UIApplication") as? NSObject.Type,
        let application = type.perform(shared)?.takeUnretainedValue() as? NSObject,
        let found = application.method(for: open)
    else { return }
    typealias Open = @convention(c) (NSObject, Selector, NSURL, NSDictionary, UnsafeRawPointer?) -> Void
    unsafeBitCast(found, to: Open.self)(application, open, address as NSURL, NSDictionary(), nil)
}
