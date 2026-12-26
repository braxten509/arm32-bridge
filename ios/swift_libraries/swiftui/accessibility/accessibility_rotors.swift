// Lets assistive tools move through the entries of a view that a program names.
//
// Used by programs through `accessibilityRotor`. Uses `rotor_entries.swift` for the entries and their views.
//
// Main parts, in order: rotor types, the modifier, how a rotor finds the next view, and the view modifiers.

import UIKit

public struct AccessibilitySystemRotor {
    let name: String
    var text: Text { return Text(verbatim: name) }
    public static var boldText: Self { return Self(name: "Bold Text") }
    public static var headings: Self { return Self(name: "Headings") }
    public static var images: Self { return Self(name: "Images") }
    public static var italicText: Self { return Self(name: "Italic Text") }
    public static var landmarks: Self { return Self(name: "Landmarks") }
    public static var links: Self { return Self(name: "Links") }
    public static var lists: Self { return Self(name: "Lists") }
    public static var misspelledWords: Self { return Self(name: "Misspelled Words") }
    public static var tables: Self { return Self(name: "Tables") }
    public static var textFields: Self { return Self(name: "Text Fields") }
    public static var underlineText: Self { return Self(name: "Underline Text") }

    public static func headings(level: AccessibilityHeadingLevel) -> Self {
        return level == .unspecified ? headings : Self(name: "Heading " + String(level.rawValue))
    }

    public static func links(visited: Bool) -> Self {
        return Self(name: visited ? "Visited Links" : "Unvisited Links")
    }
}

private nonisolated struct AppliesRotor: ViewModifier {
    let name: Text
    /// Asked anew each time somebody moves through them.
    let entries: () -> [RotorDestination]
    typealias Body = Never

    static func _makeView(
        modifier: _GraphValue<Self>, inputs: _ViewInputs,
        body: @escaping (_Graph, _ViewInputs) -> _ViewOutputs
    ) -> _ViewOutputs {
        guard NSClassFromString("UIAccessibilityCustomRotor") != nil else { return body(_Graph(), inputs) }
        let targets =
            inputs.environment[RotorTargetsKey.self]
            ?? inputs.node.kept["rotor targets"] as? RotorTargets ?? RotorTargets()
        inputs.node.kept["rotor targets"] = targets
        var inside = inputs
        inside.environment[RotorTargetsKey.self] = targets
        let value = modifier.value
        let name = value.name._resolveText(in: inputs.environment)
        return body(_Graph(), inside).gathering { items in
            guard !items.isEmpty else { return [] }
            let content = items.count == 1 ? items[0] : layered(items, .center)
            return [
                grouped(content, inputs, "accessibility rotors") { view in
                    onMain {
                        let others = (view.accessibilityCustomRotors ?? []).filter { $0.name != name }
                        view.accessibilityCustomRotors = others + [produceRotor(name, value.entries, targets, view)]
                    }
                }
            ]
        }
    }
}

@MainActor
private func produceRotor(
    _ name: String, _ all: @escaping () -> [RotorDestination], _ targets: RotorTargets, _ view: UIView
) -> UIAccessibilityCustomRotor {
    return UIAccessibilityCustomRotor(name: name) { [weak view] request in
        let entries = all()
        let current = request.currentItem
        let index = entries.firstIndex {
            guard rotorTarget($0, targets, view) === current.targetElement else { return false }
            guard let range = $0.textRange, let target = current.targetElement as? UIView else { return true }
            return current.targetRange.map { $0 == textPart(range, of: target) } ?? true
        }
        let next = request.searchDirection == .next
        let start = index.map { $0 + (next ? 1 : -1) } ?? (next ? 0 : entries.count - 1)
        let positions = stride(from: start, to: next ? entries.count : -1, by: next ? 1 : -1)
        for position in positions {
            let entry = entries[position]
            entry.prepare()
            if let target = rotorTarget(entry, targets, view) {
                let range = entry.textRange.flatMap { textPart($0, of: target) }
                return UIAccessibilityCustomRotorItemResult(targetElement: target, targetRange: range)
            }
        }
        return nil
    }
}

@MainActor
private func rotorTarget(_ entry: RotorDestination, _ targets: RotorTargets, _ view: UIView?) -> UIView? {
    // One without a name is a part of the view's own text.
    guard let id = entry.id else { return view.flatMap { firstAccessibleSubview($0) ?? $0 } }
    let group: PartsView?
    if let namespace = entry.namespace {
        group = targets.views[MatchedPlaceKey(namespace: namespace, id: id)]?.view
    } else {
        group = targets.views.first { $0.key.id == id }?.value.view
    }
    guard let group, group.window != nil else { return nil }
    return firstAccessibleSubview(group) ?? group
}

@MainActor
private func firstAccessibleSubview(_ view: UIView) -> UIView? {
    if view.isAccessibilityElement { return view }
    for child in view.subviews {
        if let found = firstAccessibleSubview(child) { return found }
    }
    return nil
}

/// A part of the text that `view` shows, as text views count it.
@MainActor
private func textPart(_ range: Range<String.Index>, of view: UIView) -> UITextRange? {
    guard let source = view as? UITextInput, let text = view.accessibilityLabel ?? view.accessibilityValue,
        range.lowerBound >= text.startIndex, range.upperBound <= text.endIndex,
        let low = source.position(
            from: source.beginningOfDocument, offset: range.lowerBound.utf16Offset(in: text)),
        let high = source.position(from: source.beginningOfDocument, offset: range.upperBound.utf16Offset(in: text))
    else { return nil }
    return source.textRange(from: low, to: high)
}

private func destinations<Model, ID: Hashable>(
    _ models: [Model], _ id: KeyPath<Model, ID>, _ label: KeyPath<Model, String>
) -> [RotorDestination] {
    return models.map {
        RotorDestination(
            id: AnyHashable($0[keyPath: id]), namespace: nil, label: $0[keyPath: label], textRange: nil, prepare: {})
    }
}

private func destinations(_ ranges: [Range<String.Index>]) -> [RotorDestination] {
    return ranges.map { RotorDestination(id: nil, namespace: nil, label: nil, textRange: $0, prepare: {}) }
}

extension View {
    nonisolated private func rotor(_ name: Text, _ entries: @escaping () -> [RotorDestination]) -> some View {
        return modifier(AppliesRotor(name: name, entries: entries))
    }

    nonisolated public func accessibilityRotor<Content: AccessibilityRotorContent>(
        _ systemRotor: AccessibilitySystemRotor, @AccessibilityRotorContentBuilder entries: @escaping () -> Content
    ) -> some View { return rotor(systemRotor.text) { rotorEntries(entries()) } }
    nonisolated public func accessibilityRotor<EntryModel, ID: Hashable>(
        _ systemRotor: AccessibilitySystemRotor, entries: [EntryModel], entryID: KeyPath<EntryModel, ID>,
        entryLabel: KeyPath<EntryModel, String>
    ) -> some View { return rotor(systemRotor.text) { destinations(entries, entryID, entryLabel) } }
    nonisolated public func accessibilityRotor<EntryModel: Identifiable>(
        _ systemRotor: AccessibilitySystemRotor, entries: [EntryModel], entryLabel: KeyPath<EntryModel, String>
    ) -> some View { return rotor(systemRotor.text) { destinations(entries, \.id, entryLabel) } }
    nonisolated public func accessibilityRotor(
        _ systemRotor: AccessibilitySystemRotor, textRanges: [Range<String.Index>]
    ) -> some View { return rotor(systemRotor.text) { destinations(textRanges) } }

    nonisolated public func accessibilityRotor<Content: AccessibilityRotorContent>(
        _ label: Text, @AccessibilityRotorContentBuilder entries: @escaping () -> Content
    ) -> some View { return rotor(label) { rotorEntries(entries()) } }
    nonisolated public func accessibilityRotor<EntryModel, ID: Hashable>(
        _ label: Text, entries: [EntryModel], entryID: KeyPath<EntryModel, ID>,
        entryLabel: KeyPath<EntryModel, String>
    ) -> some View { return rotor(label) { destinations(entries, entryID, entryLabel) } }
    nonisolated public func accessibilityRotor<EntryModel: Identifiable>(
        _ label: Text, entries: [EntryModel], entryLabel: KeyPath<EntryModel, String>
    ) -> some View { return rotor(label) { destinations(entries, \.id, entryLabel) } }
    nonisolated public func accessibilityRotor(
        _ label: Text, textRanges: [Range<String.Index>]
    ) -> some View { return rotor(label) { destinations(textRanges) } }

    nonisolated public func accessibilityRotor<Content: AccessibilityRotorContent>(
        _ labelKey: LocalizedStringKey, @AccessibilityRotorContentBuilder entries: @escaping () -> Content
    ) -> some View { return rotor(Text(labelKey)) { rotorEntries(entries()) } }
    nonisolated public func accessibilityRotor<EntryModel, ID: Hashable>(
        _ labelKey: LocalizedStringKey, entries: [EntryModel], entryID: KeyPath<EntryModel, ID>,
        entryLabel: KeyPath<EntryModel, String>
    ) -> some View { return rotor(Text(labelKey)) { destinations(entries, entryID, entryLabel) } }
    nonisolated public func accessibilityRotor<EntryModel: Identifiable>(
        _ labelKey: LocalizedStringKey, entries: [EntryModel], entryLabel: KeyPath<EntryModel, String>
    ) -> some View { return rotor(Text(labelKey)) { destinations(entries, \.id, entryLabel) } }
    nonisolated public func accessibilityRotor(
        _ labelKey: LocalizedStringKey, textRanges: [Range<String.Index>]
    ) -> some View { return rotor(Text(labelKey)) { destinations(textRanges) } }

    @_disfavoredOverload
    nonisolated public func accessibilityRotor<Label: StringProtocol, Content: AccessibilityRotorContent>(
        _ label: Label, @AccessibilityRotorContentBuilder entries: @escaping () -> Content
    ) -> some View { return rotor(Text(label)) { rotorEntries(entries()) } }
    @_disfavoredOverload
    nonisolated public func accessibilityRotor<Label: StringProtocol, EntryModel, ID: Hashable>(
        _ label: Label, entries: [EntryModel], entryID: KeyPath<EntryModel, ID>,
        entryLabel: KeyPath<EntryModel, String>
    ) -> some View { return rotor(Text(label)) { destinations(entries, entryID, entryLabel) } }
    @_disfavoredOverload
    nonisolated public func accessibilityRotor<Label: StringProtocol, EntryModel: Identifiable>(
        _ label: Label, entries: [EntryModel], entryLabel: KeyPath<EntryModel, String>
    ) -> some View { return rotor(Text(label)) { destinations(entries, \.id, entryLabel) } }
    @_disfavoredOverload
    nonisolated public func accessibilityRotor<Label: StringProtocol>(
        _ label: Label, textRanges: [Range<String.Index>]
    ) -> some View { return rotor(Text(label)) { destinations(textRanges) } }
}
