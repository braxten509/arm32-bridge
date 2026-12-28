// Intents that draw a small card the system shows after another intent, and results that ask for one.
//
// Used by intents that answer with `snippetIntent:`.
// Uses `intent_results.swift`. This phone has no place where the system shows such cards, so none is drawn.
//
// Main parts, in order: the protocol and the empty one, asking first, and the results that name one.

import Foundation

public protocol SnippetIntent: AppIntent where PerformResult: ShowsSnippetView {}

extension SnippetIntent {
    /// Asks the system to draw its cards again; it shows none.
    public static func reload() {}
}

public struct EmptySnippetIntent: SnippetIntent {
    public static var title: LocalizedStringResource = "Snippet"
    public static var isDiscoverable: Bool = false

    public init() {}

    public func perform() async throws -> some ShowsSnippetView {
        IntentResultContainer<Never, Never, _SnippetViewContainer, Never>()
    }
}

extension AppIntent {
    // A card with a question is put by the system, which has no place to show it here.
    @discardableResult
    public func requestConfirmation<Snippet: SnippetIntent>(
        conditions: ConfirmationConditions = [], actionName: ConfirmationActionName = .`continue`,
        dialog: IntentDialog? = nil, showDialogAsPrompt: Bool = true, snippetIntent: Snippet
    ) async throws -> Snippet.PerformResult.Value where Snippet.PerformResult: ReturnsValue {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }

    public func requestConfirmation<Snippet: SnippetIntent>(
        conditions: ConfirmationConditions = [], actionName: ConfirmationActionName = .`continue`,
        dialog: IntentDialog? = nil, showDialogAsPrompt: Bool = true, snippetIntent: Snippet
    ) async throws {
        throw AppIntentError.Unrecoverable.unsupportedOnDevice
    }
}

extension IntentResult {
    public static func result(
        snippetIntent: some SnippetIntent = EmptySnippetIntent()
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetIntentContainer, Never> {
        IntentResultContainer()
    }

    public static func result<Value: _IntentValue>(
        value: Value, snippetIntent: some SnippetIntent = EmptySnippetIntent()
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetIntentContainer, Never> {
        IntentResultContainer(value: value)
    }

    public static func result<Value: _IntentValue>(
        value: Value, opensIntent: some AppIntent, snippetIntent: some SnippetIntent = EmptySnippetIntent()
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetIntentContainer, Never> {
        IntentResultContainer(value: value, following: opensIntent)
    }

    public static func result<Value: _IntentValue>(
        value: Value, opensIntent: some AppIntent, dialog: IntentDialog,
        snippetIntent: some SnippetIntent = EmptySnippetIntent()
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetIntentContainer, IntentDialog> {
        IntentResultContainer(value: value, dialog: dialog, following: opensIntent)
    }

    public static func result<Value: _IntentValue>(
        value: Value, dialog: IntentDialog, snippetIntent: some SnippetIntent = EmptySnippetIntent()
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetIntentContainer, IntentDialog> {
        IntentResultContainer(value: value, dialog: dialog)
    }

    public static func result(
        opensIntent: some AppIntent, snippetIntent: some SnippetIntent = EmptySnippetIntent()
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetIntentContainer, Never> {
        IntentResultContainer(following: opensIntent)
    }

    public static func result(
        opensIntent: some AppIntent, dialog: IntentDialog,
        snippetIntent: some SnippetIntent = EmptySnippetIntent()
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetIntentContainer, IntentDialog> {
        IntentResultContainer(dialog: dialog, following: opensIntent)
    }

    public static func result(
        dialog: IntentDialog, snippetIntent: some SnippetIntent = EmptySnippetIntent()
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetIntentContainer, IntentDialog> {
        IntentResultContainer(dialog: dialog)
    }
}
