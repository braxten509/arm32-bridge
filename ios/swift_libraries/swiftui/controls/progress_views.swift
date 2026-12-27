// Shows determinate, indeterminate, or time-based progress.
//
// Used by ProgressView and program-defined progress styles.
// Uses UIKit progress controls and SwiftUI timelines for elapsed time.
//
// Main parts, in order: progress values, style configuration, and built-in styles.

import CoreGraphics
import Dispatch
import Foundation
import UIKit

nonisolated public struct ProgressView<Label: View, CurrentValueLabel: View>: View {
    private let label: Label?
    private let current: CurrentValueLabel?
    private let source: ProgressSource

    private init(label: Label?, current: CurrentValueLabel?, source: ProgressSource) {
        (self.label, self.current, self.source) = (label, current, source)
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Value?, total: Value = 1, @ViewBuilder label: () -> Label,
        @ViewBuilder currentValueLabel: () -> CurrentValueLabel
    ) {
        self.init(label: label(), current: currentValueLabel(), source: .fixed(fraction(value, total: total)))
    }

    nonisolated public init(
        timerInterval: ClosedRange<Date>, countsDown: Bool = true,
        @ViewBuilder label: () -> Label, @ViewBuilder currentValueLabel: () -> CurrentValueLabel
    ) {
        self.init(label: label(), current: currentValueLabel(), source: .dates(timerInterval, countsDown))
    }

    nonisolated public var body: some View {
        return ProgressContents(label: label, current: current, source: source)
    }
}

extension ProgressView where CurrentValueLabel == EmptyView {
    nonisolated public init() where Label == EmptyView {
        self.init(label: nil, current: nil, source: .fixed(nil))
    }

    nonisolated public init(@ViewBuilder label: () -> Label) {
        self.init(label: label(), current: nil, source: .fixed(nil))
    }

    nonisolated public init(_ title: LocalizedStringKey) where Label == Text {
        self.init { Text(title) }
    }

    @_disfavoredOverload nonisolated public init<Title: StringProtocol>(_ title: Title) where Label == Text {
        self.init { Text(title) }
    }
}

extension ProgressView {
    nonisolated public init(_ progress: Progress) where Label == EmptyView, CurrentValueLabel == EmptyView {
        self.init(label: nil, current: nil, source: .observed(progress))
    }

    nonisolated public init<Value: BinaryFloatingPoint>(value: Value?, total: Value = 1)
    where Label == EmptyView, CurrentValueLabel == EmptyView {
        self.init(label: nil, current: nil, source: .fixed(fraction(value, total: total)))
    }

    nonisolated public init<Value: BinaryFloatingPoint>(
        value: Value?, total: Value = 1, @ViewBuilder label: () -> Label
    ) where CurrentValueLabel == EmptyView {
        self.init(label: label(), current: nil, source: .fixed(fraction(value, total: total)))
    }

    nonisolated public init<Value: BinaryFloatingPoint>(_ title: LocalizedStringKey, value: Value?, total: Value = 1)
    where Label == Text, CurrentValueLabel == EmptyView {
        self.init(value: value, total: total) { Text(title) }
    }

    @_disfavoredOverload nonisolated public init<Title: StringProtocol, Value: BinaryFloatingPoint>(
        _ title: Title, value: Value?, total: Value = 1
    ) where Label == Text, CurrentValueLabel == EmptyView {
        self.init(value: value, total: total) { Text(title) }
    }
}

extension ProgressView where CurrentValueLabel == DefaultDateProgressLabel {
    nonisolated public init(
        timerInterval: ClosedRange<Date>, countsDown: Bool = true, @ViewBuilder label: () -> Label
    ) {
        self.init(label: label(), current: DefaultDateProgressLabel(range: timerInterval, countsDown: countsDown),
                  source: .dates(timerInterval, countsDown))
    }
}

extension ProgressView where Label == EmptyView, CurrentValueLabel == DefaultDateProgressLabel {
    nonisolated public init(timerInterval: ClosedRange<Date>, countsDown: Bool = true) {
        self.init(label: nil, current: DefaultDateProgressLabel(range: timerInterval, countsDown: countsDown),
                  source: .dates(timerInterval, countsDown))
    }
}

extension ProgressView {
    nonisolated public init(_ configuration: ProgressViewStyleConfiguration)
    where Label == ProgressViewStyleConfiguration.Label,
          CurrentValueLabel == ProgressViewStyleConfiguration.CurrentValueLabel {
        self.init(label: configuration.label, current: configuration.currentValueLabel,
                  source: .fixed(configuration.fractionCompleted))
    }
}

nonisolated public struct DefaultDateProgressLabel: View {
    let range: ClosedRange<Date>
    let countsDown: Bool
    nonisolated public var body: some View { return Text(timerInterval: range, countsDown: countsDown) }
}

private enum ProgressSource {
    case fixed(Double?)
    case observed(Progress)
    case dates(ClosedRange<Date>, Bool)
}

private func fraction<Value: BinaryFloatingPoint>(_ value: Value?, total: Value) -> Double? {
    guard let value else { return nil }
    guard total > 0 else { return 0 }
    let ratio = Double(value / total)
    return ratio.isNaN ? 0 : min(1, max(0, ratio))
}

@preconcurrency @MainActor public protocol ProgressViewStyle {
    associatedtype Body: View
    typealias Configuration = ProgressViewStyleConfiguration
    @ViewBuilder func makeBody(configuration: Configuration) -> Body
}

public struct ProgressViewStyleConfiguration {
    @MainActor @preconcurrency public struct Label: View {
        let content: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "progress label", inputs) }
        }
    }

    @MainActor @preconcurrency public struct CurrentValueLabel: View {
        let content: AnyView
        public typealias Body = Never
        nonisolated public static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
            return onMain { make(view.value.content, "progress value", inputs) }
        }
    }

    public var label: Label?
    public var currentValueLabel: CurrentValueLabel?
    public let fractionCompleted: Double?
}

private struct ProgressStyleSetting: EnvironmentKey {
    static let defaultValue: (@MainActor (ProgressViewStyleConfiguration) -> AnyView)? = nil
}

private extension EnvironmentValues {
    var installedProgressStyle: (@MainActor (ProgressViewStyleConfiguration) -> AnyView)? {
        get { self[ProgressStyleSetting.self] }
        set { self[ProgressStyleSetting.self] = newValue }
    }
}

extension View {
    nonisolated public func progressViewStyle<Style: ProgressViewStyle>(_ style: Style) -> some View {
        return environment(\.installedProgressStyle, { AnyView(style.makeBody(configuration: $0)) })
    }
}

private struct ProgressContents<Label: View, Current: View>: View {
    let label: Label?
    let current: Current?
    let source: ProgressSource
    @Environment(\.installedProgressStyle) private var style

    @ViewBuilder func contents(_ value: Double?) -> some View {
        let configuration = ProgressViewStyleConfiguration(
            label: label.map { .init(content: AnyView($0)) },
            currentValueLabel: current.map { .init(content: AnyView($0)) }, fractionCompleted: value)
        if let style {
            style(configuration).environment(\.installedProgressStyle, nil)
        } else {
            DefaultProgressViewStyle().makeBody(configuration: configuration)
        }
    }

    var body: some View {
        switch source {
        case let .fixed(value):
            contents(value)
        case let .observed(progress):
            ProgressObserver(progress: progress, content: contents)
        case let .dates(range, countsDown):
            TimelineView(.animation) { context in
                let duration = range.upperBound.timeIntervalSince(range.lowerBound)
                let elapsed = context.date.timeIntervalSince(range.lowerBound)
                let value = duration > 0 ? min(1, max(0, elapsed / duration)) : 1
                contents(countsDown ? 1 - value : value)
            }
        }
    }
}

private struct ProgressObserver<Content: View>: View {
    let progress: Progress
    let content: @MainActor (Double?) -> Content
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let model = view.value
            let node = inputs.node
            if node.kept["observed progress"] as? Progress !== model.progress {
                node.kept["observed progress"] = model.progress
                node.kept["progress observation"] = model.progress.observe(\.fractionCompleted) { [weak node] _, _ in
                    DispatchQueue.main.async { node?.becomeStale() }
                }
            }
            let value = model.progress.isIndeterminate ? nil : model.progress.fractionCompleted
            return make(node.reading { model.content(value) }, "observed progress contents", inputs)
        }
    }
}

nonisolated public struct DefaultProgressViewStyle: ProgressViewStyle {
    nonisolated public init() {}

    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ProgressAppearance(configuration: configuration,
                                  circular: configuration.fractionCompleted == nil, tint: nil)
    }
}

nonisolated public struct CircularProgressViewStyle: ProgressViewStyle {
    private let tint: Color?
    nonisolated public init() { tint = nil }
    nonisolated public init(tint: Color) { self.tint = tint }

    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ProgressAppearance(configuration: configuration, circular: true, tint: tint)
    }
}

extension ProgressViewStyle where Self == CircularProgressViewStyle {
    nonisolated public static var circular: Self { return Self() }
}

nonisolated public struct LinearProgressViewStyle: ProgressViewStyle {
    private let tint: Color?
    nonisolated public init() { tint = nil }
    nonisolated public init(tint: Color) { self.tint = tint }

    nonisolated public func makeBody(configuration: Configuration) -> some View {
        return ProgressAppearance(configuration: configuration, circular: false, tint: tint)
    }
}

extension ProgressViewStyle where Self == LinearProgressViewStyle {
    nonisolated public static var linear: Self { return Self() }
}

extension ProgressViewStyle where Self == DefaultProgressViewStyle {
    nonisolated public static var automatic: Self { return Self() }
}

private struct ProgressAppearance: View {
    let configuration: ProgressViewStyleConfiguration
    let circular: Bool
    let tint: Color?

    var body: some View {
        VStack(alignment: circular ? .center : .leading, spacing: 4) {
            if circular {
                ProgressIndicator(fraction: configuration.fractionCompleted, circular: true, tint: tint)
                configuration.label
            } else {
                configuration.label
                ProgressIndicator(fraction: configuration.fractionCompleted, circular: false, tint: tint)
            }
            configuration.currentValueLabel
        }
    }
}

private struct ProgressIndicator: View {
    let fraction: Double?
    let circular: Bool
    let tint: Color?
    typealias Body = Never

    nonisolated static func _makeView(view: _GraphValue<Self>, inputs: _ViewInputs) -> _ViewOutputs {
        return onMain {
            let model = view.value
            let node = inputs.node
            let tint = model.tint?.resolve(in: inputs.environment).uiColor ?? inputs.environment.controlTint
            if model.circular || model.fraction == nil {
                let spinner = node.kept["activity indicator"] as? UIActivityIndicatorView
                    ?? UIActivityIndicatorView(style: .medium)
                node.kept["activity indicator"] = spinner
                spinner.color = tint ?? UIColor.secondaryLabel
                if !spinner.isAnimating { spinner.startAnimating() }
                let length: CGFloat = inputs.environment.controlSize == .large ? 37 : 20
                return _ViewOutputs(items: {
                    [Item.showing(spinner, inputs) { _ in CGSize(width: length, height: length) }]
                })
            }
            let bar = node.kept["progress bar"] as? UIProgressView ?? UIProgressView(progressViewStyle: .default)
            node.kept["progress bar"] = bar
            bar.progressTintColor = tint
            bar.setProgress(Float(model.fraction ?? 0), animated: inputs.transaction.animation != nil)
            return _ViewOutputs(items: { [Item.showing(bar, inputs) { offer in
                return CGSize(width: offer.width ?? 100, height: max(2, bar.intrinsicContentSize.height))
            }] })
        }
    }
}
