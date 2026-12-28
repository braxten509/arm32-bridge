// The controls an app offers to Control Center and the lock screen: what a control is made of.
//
// Used by widget bundles that list controls; WidgetKit's buttons and toggles are its templates.
// Uses the widget configurations, so that a bundle holds controls beside widgets.
//
// Main parts, in order: control widgets and their configurations, templates, their builders, and the adaptor.

@MainActor @preconcurrency
public protocol ControlWidget {
    associatedtype Body: ControlWidgetConfiguration
    init()
    @ControlWidgetConfigurationBuilder var body: Body { get }
}

@MainActor @preconcurrency
public protocol ControlWidgetConfiguration {
    associatedtype Body: ControlWidgetConfiguration
    @ControlWidgetConfigurationBuilder var body: Body { get }
    static func _makeWidgetControlConfiguration(control: _GraphValue<Self>, inputs: _WidgetInputs) -> _WidgetOutputs
}

extension ControlWidgetConfiguration {
    public static func _makeWidgetControlConfiguration(
        control: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return Body._makeWidgetControlConfiguration(control: _GraphValue(control.value.body), inputs: inputs)
    }
}

extension ControlWidgetConfiguration where Body == Never {
    public var body: Never { fatalError("This control configuration has no body") }
}

extension Never: ControlWidgetConfiguration {
    public static func _makeWidgetControlConfiguration(
        control: _GraphValue<Never>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return _WidgetOutputs()
    }
}

@frozen @MainActor @preconcurrency
public struct EmptyControlWidgetConfiguration: ControlWidgetConfiguration {
    public typealias Body = Never
    @inlinable public init() {}

    public static func _makeWidgetControlConfiguration(
        control: _GraphValue<EmptyControlWidgetConfiguration>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return _WidgetOutputs()
    }
}

@MainActor @preconcurrency
public protocol ControlWidgetTemplate {
    associatedtype Body: ControlWidgetTemplate
    @ControlWidgetTemplateBuilder var body: Body { get }
    static var _controlType: any Any.Type { get }
    static func _makeControlWidgetTemplate(control: _GraphValue<Self>, inputs: _WidgetInputs) -> _WidgetOutputs
}

extension ControlWidgetTemplate {
    public static var _controlType: any Any.Type { return Body._controlType }

    public static func _makeControlWidgetTemplate(
        control: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return Body._makeControlWidgetTemplate(control: _GraphValue(control.value.body), inputs: inputs)
    }
}

extension ControlWidgetTemplate where Body == Never {
    public var body: Never { fatalError("This control template has no body") }
}

extension Never: ControlWidgetTemplate {
    public static var _controlType: any Any.Type { return Never.self }

    public static func _makeControlWidgetTemplate(
        control: _GraphValue<Never>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return _WidgetOutputs()
    }
}

@frozen @MainActor @preconcurrency
public struct EmptyControlWidgetTemplate: ControlWidgetTemplate {
    public typealias Body = Never
    @inlinable public init() {}

    public static var _controlType: any Any.Type { return EmptyControlWidgetTemplate.self }

    public static func _makeControlWidgetTemplate(
        control: _GraphValue<EmptyControlWidgetTemplate>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return _WidgetOutputs()
    }
}

@resultBuilder
public struct ControlWidgetConfigurationBuilder {
    public static func buildExpression<Content: ControlWidgetConfiguration>(_ content: Content) -> Content {
        return content
    }

    public static func buildBlock<Content: ControlWidgetConfiguration>(
        _ content: Content
    ) -> some ControlWidgetConfiguration {
        return content
    }
}

@resultBuilder
public struct ControlWidgetTemplateBuilder {
    public static func buildExpression<Content: ControlWidgetTemplate>(_ content: Content) -> Content {
        return content
    }

    public static func buildBlock<Content: ControlWidgetTemplate>(_ content: Content) -> some ControlWidgetTemplate {
        return content
    }
}

/// A control standing in a widget bundle.
public struct _ControlWidgetAdaptor<Base>: Widget where Base: ControlWidget {
    let base: Base?

    nonisolated public init() { base = nil }
    nonisolated public init(_ base: Base) { self.base = base }

    public var body: some WidgetConfiguration { return ControlAdaptorConfiguration(base: base) }
}

private struct ControlAdaptorConfiguration<Base: ControlWidget>: WidgetConfiguration {
    typealias Body = Never
    let base: Base?

    nonisolated static func _makeWidgetConfiguration(
        widget: _GraphValue<Self>, inputs: _WidgetInputs
    ) -> _WidgetOutputs {
        return onMain {
            let control = widget.value.base ?? Base()
            return Base.Body._makeWidgetControlConfiguration(control: _GraphValue(control.body), inputs: inputs)
        }
    }
}

extension WidgetBundleBuilder {
    public static func buildExpression<Content: ControlWidget>(_ content: Content) -> some Widget {
        return onMain { _ControlWidgetAdaptor(content) }
    }

    public static func buildLimitedAvailability(
        _ widget: some ControlWidget
    ) -> any Widget & _LimitedAvailabilityWidgetMarker {
        return onMain { LimitedAvailabilityWidget(_ControlWidgetAdaptor(widget)) }
    }
}
