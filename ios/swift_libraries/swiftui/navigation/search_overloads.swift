// Builds each kind of searchable field from the same request.
//
// Used by searchable pages with plain text, suggestions, or tokens.
// Uses the requested text and token bindings directly.
//
// Main parts, in order: plain fields, token fields, and token binding operations.

import UIKit

extension View {
    nonisolated public func searchable(
        text: Binding<String>,
        placement: SearchFieldPlacement = .automatic,
        prompt: Text? = nil
    ) -> some View {
        return searchField(SearchRequest(text: text, placement: placement, prompt: prompt))
    }

    nonisolated public func searchable(
        text: Binding<String>,
        placement: SearchFieldPlacement = .automatic,
        prompt: LocalizedStringKey
    ) -> some View {
        return searchable(text: text, placement: placement, prompt: Text(prompt))
    }

    @_disfavoredOverload
    nonisolated public func searchable<Prompt: StringProtocol>(
        text: Binding<String>,
        placement: SearchFieldPlacement = .automatic,
        prompt: Prompt
    ) -> some View {
        return searchable(text: text, placement: placement, prompt: Text(prompt))
    }

    nonisolated public func searchable(
        text: Binding<String>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic,
        prompt: Text? = nil
    ) -> some View {
        return searchField(SearchRequest(text: text, presented: isPresented, placement: placement, prompt: prompt))
    }

    nonisolated public func searchable(
        text: Binding<String>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic,
        prompt: LocalizedStringKey
    ) -> some View {
        return searchable(text: text, isPresented: isPresented, placement: placement, prompt: Text(prompt))
    }

    @_disfavoredOverload
    nonisolated public func searchable<Prompt: StringProtocol>(
        text: Binding<String>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic,
        prompt: Prompt
    ) -> some View {
        return searchable(text: text, isPresented: isPresented, placement: placement, prompt: Text(prompt))
    }

    nonisolated public func searchable<Suggestions: View>(
        text: Binding<String>,
        placement: SearchFieldPlacement = .automatic,
        prompt: Text? = nil,
        @ViewBuilder suggestions: () -> Suggestions
    ) -> some View {
        return searchSuggestions(suggestions)
            .searchField(SearchRequest(text: text, placement: placement, prompt: prompt))
    }

    nonisolated public func searchable<Suggestions: View>(
        text: Binding<String>,
        placement: SearchFieldPlacement = .automatic,
        prompt: LocalizedStringKey,
        @ViewBuilder suggestions: () -> Suggestions
    ) -> some View {
        return searchable(text: text, placement: placement, prompt: Text(prompt), suggestions: suggestions)
    }

    @_disfavoredOverload
    nonisolated public func searchable<Suggestions: View, Prompt: StringProtocol>(
        text: Binding<String>,
        placement: SearchFieldPlacement = .automatic,
        prompt: Prompt,
        @ViewBuilder suggestions: () -> Suggestions
    ) -> some View {
        return searchable(text: text, placement: placement, prompt: Text(prompt), suggestions: suggestions)
    }

}

extension View {
    nonisolated public func searchable<Tokens, Token: View>(
        text: Binding<String>, tokens: Binding<Tokens>,
        placement: SearchFieldPlacement = .automatic, prompt: Text? = nil,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        let bindings = searchTokenBindings(tokens, nil, token)
        return searchField(SearchRequest(text: text, placement: placement,
                                         prompt: prompt, tokens: bindings))
    }

    nonisolated public func searchable<Tokens, Token: View>(
        text: Binding<String>, tokens: Binding<Tokens>,
        placement: SearchFieldPlacement = .automatic, prompt: LocalizedStringKey,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        return searchable(text: text, tokens: tokens,
                          placement: placement, prompt: Text(prompt), token: token)
    }

    @_disfavoredOverload
    nonisolated public func searchable<Tokens, Token: View, Prompt: StringProtocol>(
        text: Binding<String>, tokens: Binding<Tokens>,
        placement: SearchFieldPlacement = .automatic, prompt: Prompt,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        return searchable(text: text, tokens: tokens,
                          placement: placement, prompt: Text(prompt), token: token)
    }

    nonisolated public func searchable<Tokens, Token: View>(
        text: Binding<String>, tokens: Binding<Tokens>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic, prompt: Text? = nil,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        let bindings = searchTokenBindings(tokens, nil, token)
        return searchField(SearchRequest(text: text, presented: isPresented, placement: placement,
                                         prompt: prompt, tokens: bindings))
    }

    nonisolated public func searchable<Tokens, Token: View>(
        text: Binding<String>, tokens: Binding<Tokens>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic, prompt: LocalizedStringKey,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        return searchable(text: text, tokens: tokens, isPresented: isPresented,
                          placement: placement, prompt: Text(prompt), token: token)
    }

    @_disfavoredOverload
    nonisolated public func searchable<Tokens, Token: View, Prompt: StringProtocol>(
        text: Binding<String>, tokens: Binding<Tokens>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic, prompt: Prompt,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        return searchable(text: text, tokens: tokens, isPresented: isPresented,
                          placement: placement, prompt: Text(prompt), token: token)
    }

    nonisolated public func searchable<Tokens, Token: View>(
        text: Binding<String>, tokens: Binding<Tokens>,
        suggestedTokens: Binding<Tokens>,
        placement: SearchFieldPlacement = .automatic, prompt: Text? = nil,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: MutableCollection & RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        let bindings = searchTokenBindings(tokens, suggestedTokens, token)
        return searchField(SearchRequest(text: text, placement: placement,
                                         prompt: prompt, tokens: bindings))
    }

    nonisolated public func searchable<Tokens, Token: View>(
        text: Binding<String>, tokens: Binding<Tokens>,
        suggestedTokens: Binding<Tokens>,
        placement: SearchFieldPlacement = .automatic, prompt: LocalizedStringKey,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: MutableCollection & RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        return searchable(text: text, tokens: tokens, suggestedTokens: suggestedTokens,
                          placement: placement, prompt: Text(prompt), token: token)
    }

    @_disfavoredOverload
    nonisolated public func searchable<Tokens, Token: View, Prompt: StringProtocol>(
        text: Binding<String>, tokens: Binding<Tokens>,
        suggestedTokens: Binding<Tokens>,
        placement: SearchFieldPlacement = .automatic, prompt: Prompt,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: MutableCollection & RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        return searchable(text: text, tokens: tokens, suggestedTokens: suggestedTokens,
                          placement: placement, prompt: Text(prompt), token: token)
    }

    nonisolated public func searchable<Tokens, Token: View>(
        text: Binding<String>, tokens: Binding<Tokens>,
        suggestedTokens: Binding<Tokens>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic, prompt: Text? = nil,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        let bindings = searchTokenBindings(tokens, suggestedTokens, token)
        return searchField(SearchRequest(text: text, presented: isPresented, placement: placement,
                                         prompt: prompt, tokens: bindings))
    }

    nonisolated public func searchable<Tokens, Token: View>(
        text: Binding<String>, tokens: Binding<Tokens>,
        suggestedTokens: Binding<Tokens>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic, prompt: LocalizedStringKey,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        let bindings = searchTokenBindings(tokens, suggestedTokens, token)
        return searchField(SearchRequest(text: text, presented: isPresented, placement: placement,
                                         prompt: Text(prompt), tokens: bindings))
    }

    @_disfavoredOverload
    nonisolated public func searchable<Tokens, Token: View, Prompt: StringProtocol>(
        text: Binding<String>, tokens: Binding<Tokens>,
        suggestedTokens: Binding<Tokens>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic, prompt: Prompt,
        @ViewBuilder token: @escaping (Tokens.Element) -> Token
    ) -> some View where Tokens: MutableCollection & RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        let bindings = searchTokenBindings(tokens, suggestedTokens, token)
        return searchField(SearchRequest(text: text, presented: isPresented, placement: placement,
                                         prompt: Text(prompt), tokens: bindings))
    }

    nonisolated public func searchable<Tokens>(
        text: Binding<String>, editableTokens: Binding<Tokens>,
        placement: SearchFieldPlacement = .automatic, prompt: Text? = nil,
        @ViewBuilder token: @escaping (Binding<Tokens.Element>) -> some View
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        let bindings = searchTokenBindings(editableTokens, nil) { element in
            token(searchTokenBinding(element, in: editableTokens))
        }
        return searchField(SearchRequest(text: text, placement: placement,
                                         prompt: prompt, tokens: bindings))
    }

    nonisolated public func searchable<Tokens>(
        text: Binding<String>, editableTokens: Binding<Tokens>,
        placement: SearchFieldPlacement = .automatic, prompt: LocalizedStringKey,
        @ViewBuilder token: @escaping (Binding<Tokens.Element>) -> some View
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        return searchable(text: text, editableTokens: editableTokens,
                          placement: placement, prompt: Text(prompt), token: token)
    }

    @_disfavoredOverload
    nonisolated public func searchable<Tokens>(
        text: Binding<String>, editableTokens: Binding<Tokens>,
        placement: SearchFieldPlacement = .automatic, prompt: some StringProtocol,
        @ViewBuilder token: @escaping (Binding<Tokens.Element>) -> some View
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        return searchable(text: text, editableTokens: editableTokens,
                          placement: placement, prompt: Text(prompt), token: token)
    }

    nonisolated public func searchable<Tokens>(
        text: Binding<String>, editableTokens: Binding<Tokens>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic, prompt: Text? = nil,
        @ViewBuilder token: @escaping (Binding<Tokens.Element>) -> some View
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        let bindings = searchTokenBindings(editableTokens, nil) { element in
            token(searchTokenBinding(element, in: editableTokens))
        }
        return searchField(SearchRequest(text: text, presented: isPresented, placement: placement,
                                         prompt: prompt, tokens: bindings))
    }

    nonisolated public func searchable<Tokens>(
        text: Binding<String>, editableTokens: Binding<Tokens>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic, prompt: LocalizedStringKey,
        @ViewBuilder token: @escaping (Binding<Tokens.Element>) -> some View
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        return searchable(text: text, editableTokens: editableTokens, isPresented: isPresented,
                          placement: placement, prompt: Text(prompt), token: token)
    }

    @_disfavoredOverload
    nonisolated public func searchable<Tokens>(
        text: Binding<String>, editableTokens: Binding<Tokens>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement = .automatic, prompt: some StringProtocol,
        @ViewBuilder token: @escaping (Binding<Tokens.Element>) -> some View
    ) -> some View where Tokens: RandomAccessCollection & RangeReplaceableCollection,
        Tokens.Element: Identifiable
    {
        return searchable(text: text, editableTokens: editableTokens, isPresented: isPresented,
                          placement: placement, prompt: Text(prompt), token: token)
    }

}

private func searchTokenBindings<Tokens, Token: View>(
    _ tokens: Binding<Tokens>, _ suggested: Binding<Tokens>?, _ label: @escaping (Tokens.Element) -> Token
) -> SearchTokenBindings where Tokens: RandomAccessCollection & RangeReplaceableCollection,
    Tokens.Element: Identifiable
{
    func describe(_ element: Tokens.Element, _ environment: EnvironmentValues) -> SearchOfferedToken {
        let shown = label(element)
        let text = (shown as? Text)?._resolveText(in: environment) ?? String(describing: element)
        return SearchOfferedToken(identity: AnyHashable(element.id), label: text, value: element)
    }
    return SearchTokenBindings(current: { environment in
        tokens.wrappedValue.map { describe($0, environment) }
    }, offered: { environment in
        suggested?.wrappedValue.map { describe($0, environment) } ?? []
    }, remove: { remaining in
        tokens.wrappedValue = Tokens(tokens.wrappedValue.filter { remaining.contains(AnyHashable($0.id)) })
    }, select: { offered in
        guard let chosen = offered as? Tokens.Element else { return }
        if !tokens.wrappedValue.contains(where: { $0.id == chosen.id }) { tokens.wrappedValue.append(chosen) }
        if let suggested { suggested.wrappedValue = Tokens(suggested.wrappedValue.filter { $0.id != chosen.id }) }
    })
}

private func searchTokenBinding<Tokens>(
    _ element: Tokens.Element, in tokens: Binding<Tokens>
) -> Binding<Tokens.Element> where Tokens: RandomAccessCollection & RangeReplaceableCollection,
    Tokens.Element: Identifiable
{
    return Binding(get: {
        tokens.wrappedValue.first(where: { $0.id == element.id }) ?? element
    }, set: { changed in
        var collection = tokens.wrappedValue
        guard let place = collection.firstIndex(where: { $0.id == element.id }) else { return }
        collection.replaceSubrange(place..<collection.index(after: place), with: CollectionOfOne(changed))
        tokens.wrappedValue = collection
    })
}
