// The intent results that come with a view, which the system would show in a snippet.
//
// Used by intents that answer with a view.
// Uses AppIntents' result container; the view is kept in it for whoever shows it.
//
// Main parts, in order: a view alone, then with a value, a dialog, and both.

@_exported import AppIntents
import SwiftUI

extension IntentResult {
    public static func result<Content: View>(
        view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: nil,
            opensIntent: nil, following: nil, snippet: view)
    }

    public static func result<Content: View>(
        @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: nil,
            opensIntent: nil, following: nil, snippet: content())
    }
}

extension IntentResult {
    public static func result<Value: _IntentValue, Content: View>(
        value: Value, view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: nil,
            opensIntent: nil, following: nil, snippet: view)
    }

    public static func result<Value: _IntentValue, Content: View>(
        value: Value, @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: nil,
            opensIntent: nil, following: nil, snippet: content())
    }
}

extension IntentResult {
    public static func result<Content: View>(
        dialog: IntentDialog, view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: dialog,
            opensIntent: nil, following: nil, snippet: view)
    }

    public static func result<Content: View>(
        dialog: IntentDialog, @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: dialog,
            opensIntent: nil, following: nil, snippet: content())
    }
}

extension IntentResult {
    public static func result<Value: _IntentValue, Content: View>(
        value: Value, dialog: IntentDialog, view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: dialog,
            opensIntent: nil, following: nil, snippet: view)
    }

    public static func result<Value: _IntentValue, Content: View>(
        value: Value, dialog: IntentDialog, @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: dialog,
            opensIntent: nil, following: nil, snippet: content())
    }
}
