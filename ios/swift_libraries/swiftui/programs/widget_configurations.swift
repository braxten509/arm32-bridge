// Keeps widget declarations together for the system that hosts them.
//
// Used by widget bundles and widget configuration builders.
// Uses scene background tasks and the graph values passed to builders.
//
// Main parts, in order: protocols, bundle builder, and configuration storage; controls are in `control_widgets`.

@MainActor @preconcurrency
public protocol Widget {
    associatedtype Body: WidgetConfiguration
    init()
    var body: Body { get }
}

@MainActor @preconcurrency
public protocol WidgetBundle {
    associatedtype Body: Widget
    init()
    @WidgetBundleBuilder var body: Body { get }
}

@MainActor @preconcurrency
public protocol WidgetConfiguration {
    associatedtype Body: WidgetConfiguration
    var body: Body { get }
    nonisolated static func _makeWidgetConfiguration(widget: _GraphValue<Self>, inputs: _WidgetInputs) -> _WidgetOutputs
}

public struct _WidgetInputs {}
public struct _WidgetOutputs {
    var configurations: [Any] = []
}

extension WidgetConfiguration {
    nonisolated public static func _makeWidgetConfiguration(
        widget: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return onMain { Body._makeWidgetConfiguration(widget: _GraphValue(widget.value.body), inputs: inputs) }
    }

    nonisolated public func backgroundTask<D: Sendable, R: Sendable>(
        _ task: BackgroundTask<D, R>, action: @escaping @Sendable (D) async -> R
    ) -> some WidgetConfiguration {
        return WidgetTaskConfiguration(content: self, task: task, action: action)
    }
}

private nonisolated struct WidgetTaskConfiguration<Content: WidgetConfiguration, Request: Sendable, Response: Sendable>:
    WidgetConfiguration
{
    let content: Content
    let task: BackgroundTask<Request, Response>
    let action: @Sendable (Request) async -> Response
    typealias Body = Never

    static func _makeWidgetConfiguration(widget: _GraphValue<Self>, inputs: _WidgetInputs) -> _WidgetOutputs {
        var output = Content._makeWidgetConfiguration(widget: _GraphValue(widget.value.content), inputs: inputs)
        output.configurations.append(widget.value)
        return output
    }
}

extension WidgetConfiguration where Body == Never {
    public var body: Never { fatalError("This widget configuration has no body") }
}

extension Never: WidgetConfiguration {
    nonisolated public static func _makeWidgetConfiguration(
        widget: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return _WidgetOutputs()
    }
}

@frozen nonisolated public struct EmptyWidgetConfiguration: WidgetConfiguration {
    public typealias Body = Never
    public init() {}

    public static func _makeWidgetConfiguration(
        widget: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return _WidgetOutputs()
    }
}

@resultBuilder
public struct WidgetBundleBuilder {
    public static func buildExpression<Content: Widget>(_ content: Content) -> Content { return content }
    public static func buildBlock() -> some Widget { return onMain { TupleWidget(()) } }
    public static func buildBlock<Content: Widget>(_ content: Content) -> some Widget { return content }

    @_disfavoredOverload
    public static func buildBlock<each Content: Widget>(_ content: repeat each Content) -> some Widget {
        return onMain { TupleWidget((repeat each content)) }
    }

    public static func buildLimitedAvailability<Content: Widget>(_ content: Content) -> some Widget {
        return onMain { LimitedAvailabilityWidget(content) }
    }
}

extension WidgetBundleBuilder {
    public static func buildOptional(_ widget: (any Widget & _LimitedAvailabilityWidgetMarker)?) -> some Widget {
        return onMain { (widget as? LimitedAvailabilityWidget) ?? LimitedAvailabilityWidget() }
    }
}

@usableFromInline @MainActor @preconcurrency
internal struct TupleWidget<T>: Widget {
    let value: T?
    @usableFromInline init() { value = nil }
    @usableFromInline init(_ value: T) { self.value = value }
    @usableFromInline var body: some WidgetConfiguration { return TupleWidgetConfiguration(value: value) }
}

@usableFromInline @MainActor @preconcurrency
internal struct TupleWidgetConfiguration<T>: WidgetConfiguration {
    let value: T?
    @usableFromInline var body: Never { return fatalError("A widget tuple has no body") }

    @usableFromInline nonisolated static func _makeWidgetConfiguration(
        widget: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return onMain {
            guard let value = widget.value.value else { return _WidgetOutputs() }
            var output = _WidgetOutputs()
            if let element = value as? any Widget {
                output.configurations += madeConfigurations(of: element)
            } else {
                for case let (_, element as any Widget) in Mirror(reflecting: value).children {
                    output.configurations += madeConfigurations(of: element)
                }
            }
            return output
        }
    }
}

/// What one widget of a bundle describes.
@MainActor private func madeConfigurations<Element: Widget>(of widget: Element) -> [Any] {
    return _gamebridgeMakeWidget(widget.body).configurations
}

@usableFromInline internal class LimitedAvailabilityConfigurationBase {
    let make: (_WidgetInputs) -> _WidgetOutputs

    init<Content: WidgetConfiguration>(_ content: Content) {
        make = { Content._makeWidgetConfiguration(widget: _GraphValue(content), inputs: $0) }
    }
}

@frozen @MainActor @preconcurrency
public struct LimitedAvailabilityConfiguration: WidgetConfiguration {
    @usableFromInline var storage: LimitedAvailabilityConfigurationBase
    public typealias Body = Never

    @usableFromInline init<Content: WidgetConfiguration>(_ configuration: Content) {
        storage = LimitedAvailabilityConfigurationBase(configuration)
    }

    nonisolated public static func _makeWidgetConfiguration(
        widget: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return onMain { widget.value.storage.make(inputs) }
    }
}

public protocol _LimitedAvailabilityWidgetMarker {}

@frozen @usableFromInline @MainActor @preconcurrency
internal struct LimitedAvailabilityWidget: Widget, _LimitedAvailabilityWidgetMarker {
    @usableFromInline var configuration: LimitedAvailabilityConfiguration

    @usableFromInline init() { configuration = LimitedAvailabilityConfiguration(EmptyWidgetConfiguration()) }

    @usableFromInline init<Content: Widget>(_ widget: Content) {
        configuration = LimitedAvailabilityConfiguration(widget.body)
    }

    @usableFromInline var body: some WidgetConfiguration { return configuration }
}
