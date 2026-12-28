// What an intent gives back: a value, a spoken answer, a view, or another intent to run.
//
// Used by every intent's `perform`.
// Uses the value protocol and the dialogs beside this file.
//
// Main parts, in order: the result protocols, the container, and the ways to make one.

import Foundation

public protocol IntentResult: Sendable {
    associatedtype Value: _IntentValue = Never
    associatedtype Snippet = Never
    associatedtype Dialog = Never
    associatedtype OpensAppIntent: AppIntent = Never

    var value: Value? { get }
}

public protocol ReturnsValue<Value>: IntentResult {}
public protocol OpensIntent: IntentResult {}
public protocol ProvidesDialog: IntentResult where Dialog == IntentDialog {}
public protocol ShowsSnippetView: IntentResult where Snippet == _SnippetViewContainer {}
public protocol ShowsSnippetIntent: IntentResult where Snippet == _SnippetIntentContainer {}

public struct _SnippetViewContainer {
    public let _gamebridgeView: Any?

    public init(_gamebridgeView: Any? = nil) { self._gamebridgeView = _gamebridgeView }
}

public struct _SnippetIntentContainer {
    public init() {}
}

public struct IntentResultContainer<Value, OpensAppIntent, Snippet, Dialog>: IntentResult, @unchecked Sendable
where Value: _IntentValue, OpensAppIntent: AppIntent {
    public var value: Value?
    public var dialog: IntentDialog?
    public var opensIntent: OpensAppIntent?
    public var activityIdentifier: String?
    /// An intent to run next whose type the container doesn't name.
    var following: (any AppIntent)?
    var snippet: Any?

    init(
        value: Value? = nil, dialog: IntentDialog? = nil, opensIntent: OpensAppIntent? = nil,
        activityIdentifier: String? = nil, following: (any AppIntent)? = nil
    ) {
        self.value = value
        self.dialog = dialog
        self.opensIntent = opensIntent
        self.activityIdentifier = activityIdentifier
        self.following = following
    }

    /// For the results with views, which `_AppIntents_SwiftUI` makes.
    public init(
        _gamebridgeValue value: Value?, dialog: IntentDialog?, opensIntent: OpensAppIntent?,
        following: (any AppIntent)?, snippet: Any?
    ) {
        self.init(value: value, dialog: dialog, opensIntent: opensIntent, following: following)
        self.snippet = snippet
    }
}

extension IntentResultContainer: ReturnsValue {}
extension IntentResultContainer: OpensIntent {}
extension IntentResultContainer: ProvidesDialog where Dialog == IntentDialog {}
extension IntentResultContainer: ShowsSnippetView where Snippet == _SnippetViewContainer {}
extension IntentResultContainer: ShowsSnippetIntent where Snippet == _SnippetIntentContainer {}

extension Never: IntentResult {
    public typealias Value = Never
    public typealias Snippet = Never
    public typealias Dialog = Never
    public typealias OpensAppIntent = Never

    public var value: Never? { nil }
}

/// The intent a result asks to run next, for the runner.
protocol FollowingIntent {
    var followingIntent: (any AppIntent)? { get }
}

extension IntentResultContainer: FollowingIntent {
    var followingIntent: (any AppIntent)? { opensIntent ?? following }
}

extension IntentResult {
    public static func result() -> Self where Self == IntentResultContainer<Never, Never, Never, Never> {
        IntentResultContainer()
    }

    public static func result<Value: _IntentValue>(
        value: Value
    ) -> Self where Self == IntentResultContainer<Value, Never, Never, Never> {
        IntentResultContainer(value: value)
    }

    @_disfavoredOverload
    public static func result<OpensAppIntent: AppIntent>(
        opensIntent: OpensAppIntent
    ) -> Self where Self == IntentResultContainer<Never, OpensAppIntent, Never, Never> {
        IntentResultContainer(opensIntent: opensIntent)
    }

    public static func result(
        opensIntent: some AppIntent
    ) -> Self where Self == IntentResultContainer<Never, Never, Never, Never> {
        IntentResultContainer(following: opensIntent)
    }

    public static func result(
        dialog: IntentDialog
    ) -> Self where Self == IntentResultContainer<Never, Never, Never, IntentDialog> {
        IntentResultContainer(dialog: dialog)
    }

    @_disfavoredOverload
    public static func result<Value: _IntentValue, OpensAppIntent: AppIntent>(
        value: Value, opensIntent: OpensAppIntent
    ) -> Self where Self == IntentResultContainer<Value, OpensAppIntent, Never, Never> {
        IntentResultContainer(value: value, opensIntent: opensIntent)
    }

    public static func result<Value: _IntentValue>(
        value: Value, opensIntent: some AppIntent
    ) -> Self where Self == IntentResultContainer<Value, Never, Never, Never> {
        IntentResultContainer(value: value, following: opensIntent)
    }

    public static func result<Value: _IntentValue>(
        value: Value, dialog: IntentDialog
    ) -> Self where Self == IntentResultContainer<Value, Never, Never, IntentDialog> {
        IntentResultContainer(value: value, dialog: dialog)
    }

    @_disfavoredOverload
    public static func result<Value: _IntentValue, OpensAppIntent: AppIntent>(
        value: Value, opensIntent: OpensAppIntent, dialog: IntentDialog
    ) -> Self where Self == IntentResultContainer<Value, OpensAppIntent, Never, IntentDialog> {
        IntentResultContainer(value: value, dialog: dialog, opensIntent: opensIntent)
    }

    public static func result<Value: _IntentValue>(
        value: Value, opensIntent: some AppIntent, dialog: IntentDialog
    ) -> Self where Self == IntentResultContainer<Value, Never, Never, IntentDialog> {
        IntentResultContainer(value: value, dialog: dialog, following: opensIntent)
    }

    @_disfavoredOverload
    public static func result<OpensAppIntent: AppIntent>(
        opensIntent: OpensAppIntent, dialog: IntentDialog
    ) -> Self where Self == IntentResultContainer<Never, OpensAppIntent, Never, IntentDialog> {
        IntentResultContainer(dialog: dialog, opensIntent: opensIntent)
    }

    public static func result(
        opensIntent: some AppIntent, dialog: IntentDialog
    ) -> Self where Self == IntentResultContainer<Never, Never, Never, IntentDialog> {
        IntentResultContainer(dialog: dialog, following: opensIntent)
    }

    public static func result<Intent: AppIntent>(
        actionButtonIntent: Intent
    ) -> Self where Self == IntentResultContainer<Never, Never, Never, Never> {
        IntentResultContainer()
    }

    public static func result<Intent: AppIntent>(
        actionButtonIntent: Intent, dialog: IntentDialog
    ) -> Self where Self == IntentResultContainer<Never, Never, Never, IntentDialog> {
        IntentResultContainer(dialog: dialog)
    }

    public static func result<Value: _IntentValue, Intent: AppIntent>(
        value: Value, actionButtonIntent: Intent
    ) -> Self where Self == IntentResultContainer<Value, Never, Never, Never> {
        IntentResultContainer(value: value)
    }

    public static func result<Value: _IntentValue, Intent: AppIntent>(
        value: Value, actionButtonIntent: Intent, dialog: IntentDialog
    ) -> Self where Self == IntentResultContainer<Value, Never, Never, IntentDialog> {
        IntentResultContainer(value: value, dialog: dialog)
    }

    public static func result<Intent: AppIntent>(
        actionButtonIntent: Intent, activityIdentifier: String
    ) -> Self where Self == IntentResultContainer<Never, Never, Never, Never> {
        IntentResultContainer(activityIdentifier: activityIdentifier)
    }

    public static func result<Intent: AppIntent>(
        actionButtonIntent: Intent, activityIdentifier: String, dialog: IntentDialog
    ) -> Self where Self == IntentResultContainer<Never, Never, Never, IntentDialog> {
        IntentResultContainer(dialog: dialog, activityIdentifier: activityIdentifier)
    }

    public static func result<Value: _IntentValue, Intent: AppIntent>(
        value: Value, actionButtonIntent: Intent, activityIdentifier: String
    ) -> Self where Self == IntentResultContainer<Value, Never, Never, Never> {
        IntentResultContainer(value: value, activityIdentifier: activityIdentifier)
    }

    public static func result<Value: _IntentValue, Intent: AppIntent>(
        value: Value, actionButtonIntent: Intent, activityIdentifier: String, dialog: IntentDialog
    ) -> Self where Self == IntentResultContainer<Value, Never, Never, IntentDialog> {
        IntentResultContainer(value: value, dialog: dialog, activityIdentifier: activityIdentifier)
    }
}
