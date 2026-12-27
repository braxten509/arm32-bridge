// Content that a program may hand to a printer.
//
// Used by the either-or choice between two such contents.
// Uses the same views as the screen does.
//
// Main parts, in order: what goes in and out, the protocol, and the choice.

public struct _PrintingInputs {
    var environment: EnvironmentValues
}

public struct _PrintingOutputs {
    var pages: [AnyView]
}

public protocol PrintContent {
    static func _makePrintContent(content: _GraphValue<Self>, inputs: _PrintingInputs) -> _PrintingOutputs
}

extension _ConditionalContent: PrintContent where TrueContent: PrintContent, FalseContent: PrintContent {
    @usableFromInline
    internal init(storage: Storage) { self.storage = storage }

    public static func _makePrintContent(
        content: _GraphValue<_ConditionalContent<TrueContent, FalseContent>>, inputs: _PrintingInputs
    ) -> _PrintingOutputs {
        switch content.value.storage {
        case let .trueContent(value):
            return TrueContent._makePrintContent(content: _GraphValue(value), inputs: inputs)
        case let .falseContent(value):
            return FalseContent._makePrintContent(content: _GraphValue(value), inputs: inputs)
        }
    }
}
