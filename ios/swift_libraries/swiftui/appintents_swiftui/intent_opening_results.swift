// The intent results that show a view and also ask for another intent to run.
//
// Used by intents that answer with a view and open the app.
// Uses AppIntents' result container; the runner performs the asked-for intent next.
//
// Main parts, in order: with a value, with a value and a dialog, the intent alone, then with a dialog.

@_exported import AppIntents
import SwiftUI

extension IntentResult {
    @_disfavoredOverload
    public static func result<Value: _IntentValue, OpensAppIntent: AppIntent, Content: View>(
        value: Value, opensIntent: OpensAppIntent, view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Value, OpensAppIntent, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: nil,
            opensIntent: opensIntent, following: nil, snippet: view)
    }

    public static func result<Value: _IntentValue, Content: View>(
        value: Value, opensIntent: some AppIntent, view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: nil,
            opensIntent: nil, following: opensIntent, snippet: view)
    }

    @_disfavoredOverload
    public static func result<Value: _IntentValue, OpensAppIntent: AppIntent, Content: View>(
        value: Value, opensIntent: OpensAppIntent, @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Value, OpensAppIntent, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: nil,
            opensIntent: opensIntent, following: nil, snippet: content())
    }

    public static func result<Value: _IntentValue, Content: View>(
        value: Value, opensIntent: some AppIntent, @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: nil,
            opensIntent: nil, following: opensIntent, snippet: content())
    }
}

extension IntentResult {
    @_disfavoredOverload
    public static func result<Value: _IntentValue, OpensAppIntent: AppIntent, Content: View>(
        value: Value, opensIntent: OpensAppIntent, dialog: IntentDialog, view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Value, OpensAppIntent, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: dialog,
            opensIntent: opensIntent, following: nil, snippet: view)
    }

    public static func result<Value: _IntentValue, Content: View>(
        value: Value, opensIntent: some AppIntent, dialog: IntentDialog, view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: dialog,
            opensIntent: nil, following: opensIntent, snippet: view)
    }

    @_disfavoredOverload
    public static func result<Value: _IntentValue, OpensAppIntent: AppIntent, Content: View>(
        value: Value, opensIntent: OpensAppIntent, dialog: IntentDialog, @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Value, OpensAppIntent, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: dialog,
            opensIntent: opensIntent, following: nil, snippet: content())
    }

    public static func result<Value: _IntentValue, Content: View>(
        value: Value, opensIntent: some AppIntent, dialog: IntentDialog, @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Value, Never, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: value, dialog: dialog,
            opensIntent: nil, following: opensIntent, snippet: content())
    }
}

extension IntentResult {
    @_disfavoredOverload
    public static func result<OpensAppIntent: AppIntent, Content: View>(
        opensIntent: OpensAppIntent, view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Never, OpensAppIntent, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: nil,
            opensIntent: opensIntent, following: nil, snippet: view)
    }

    public static func result<Content: View>(
        opensIntent: some AppIntent, view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: nil,
            opensIntent: nil, following: opensIntent, snippet: view)
    }

    @_disfavoredOverload
    public static func result<OpensAppIntent: AppIntent, Content: View>(
        opensIntent: OpensAppIntent, @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Never, OpensAppIntent, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: nil,
            opensIntent: opensIntent, following: nil, snippet: content())
    }

    public static func result<Content: View>(
        opensIntent: some AppIntent, @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetViewContainer, Never> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: nil,
            opensIntent: nil, following: opensIntent, snippet: content())
    }
}

extension IntentResult {
    @_disfavoredOverload
    public static func result<OpensAppIntent: AppIntent, Content: View>(
        opensIntent: OpensAppIntent, dialog: IntentDialog, view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Never, OpensAppIntent, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: dialog,
            opensIntent: opensIntent, following: nil, snippet: view)
    }

    public static func result<Content: View>(
        opensIntent: some AppIntent, dialog: IntentDialog, view: Content = EmptyView()
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: dialog,
            opensIntent: nil, following: opensIntent, snippet: view)
    }

    @_disfavoredOverload
    public static func result<OpensAppIntent: AppIntent, Content: View>(
        opensIntent: OpensAppIntent, dialog: IntentDialog, @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Never, OpensAppIntent, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: dialog,
            opensIntent: opensIntent, following: nil, snippet: content())
    }

    public static func result<Content: View>(
        opensIntent: some AppIntent, dialog: IntentDialog, @ViewBuilder content: () -> Content
    ) -> Self where Self == IntentResultContainer<Never, Never, _SnippetViewContainer, IntentDialog> {
        IntentResultContainer(
            _gamebridgeValue: nil, dialog: dialog,
            opensIntent: nil, following: opensIntent, snippet: content())
    }
}
