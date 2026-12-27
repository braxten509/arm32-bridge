// Keeps window accessories declared by a view together.
//
// Used by scene accessory builders and views that attach accessories.
// Uses graph values and environment settings to retain declared content.
//
// Main parts, in order: accessory protocol, builder pieces, and view attachment.

@MainActor
public protocol SceneAccessoryContent {
    associatedtype Body: SceneAccessoryContent
    @ViewBuilder var body: Body { get }
    nonisolated static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs
}

public struct _SceneAccessoryInputs {}

public struct _SceneAccessoryOutputs {
    var contents: [Any] = []
}

extension SceneAccessoryContent {
    nonisolated public static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs {
        return onMain { Body._makeSceneAccessory(content: _GraphValue(content.value.body), inputs: inputs) }
    }
}

extension SceneAccessoryContent where Body == Never {
    public var body: Never { return fatalError("This accessory has no body") }
}

extension Never: SceneAccessoryContent {
    nonisolated public static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs {
        return _SceneAccessoryOutputs()
    }
}

extension EmptyView: SceneAccessoryContent {
    nonisolated public static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs {
        return _SceneAccessoryOutputs()
    }
}

@usableFromInline internal class LimitedAvailabilitySceneAccessoryContentStorageBase {
    let make: (_SceneAccessoryInputs) -> _SceneAccessoryOutputs

    init<Content: SceneAccessoryContent>(_ content: Content) {
        make = { Content._makeSceneAccessory(content: _GraphValue(content), inputs: $0) }
    }
}

@frozen @usableFromInline
nonisolated internal struct LimitedAvailabilitySceneAccessoryContent: SceneAccessoryContent {
    @usableFromInline let storage: LimitedAvailabilitySceneAccessoryContentStorageBase
    public typealias Body = Never
    public var body: Never { return fatalError("This accessory has no body") }

    @usableFromInline init(erasing content: some SceneAccessoryContent) {
        storage = LimitedAvailabilitySceneAccessoryContentStorageBase(content)
    }

    public static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs {
        return content.value.storage.make(inputs)
    }
}

extension SceneAccessoryContent {
    nonisolated public func onAvailabilityChange(perform action: @escaping (_ isAvailable: Bool) -> Void)
        -> some SceneAccessoryContent
    {
        return WatchedSceneAccessory(content: self, action: action)
    }
}

/// An accessory that asked to hear when it can be shown. A phone has no place for one, so that never changes.
private nonisolated struct WatchedSceneAccessory<Content: SceneAccessoryContent>: SceneAccessoryContent {
    let content: Content
    let action: (Bool) -> Void
    typealias Body = Never

    nonisolated static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs {
        return Content._makeSceneAccessory(content: _GraphValue(content.value.content), inputs: inputs)
    }
}

private struct SceneAccessorySetting: EnvironmentKey {
    static let defaultValue: [Any] = []
}

extension View {
    nonisolated public func sceneAccessory<C: SceneAccessoryContent>(@ViewBuilder content: () -> C) -> some View {
        let accessory = content()
        return transformEnvironment(\.[setting: SettingKind<SceneAccessorySetting>()]) { $0.append(accessory) }
    }
}

extension Group: SceneAccessoryContent where Content: SceneAccessoryContent {
    @_implements(SceneAccessoryContent, Body) public typealias AccessoryBody = Never

    nonisolated public static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs {
        return Content._makeSceneAccessory(content: _GraphValue(content.value.content), inputs: inputs)
    }
}

extension TupleContent: SceneAccessoryContent where repeat each Content: SceneAccessoryContent {
    @_implements(SceneAccessoryContent, Body) public typealias AccessoryBody = Never

    nonisolated public static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs {
        var output = _SceneAccessoryOutputs()
        for part in repeat each content.value.content {
            output.contents.append(contentsOf: makeAccessory(part, inputs).contents)
        }
        return output
    }
}

private func makeAccessory<Content: SceneAccessoryContent>(
    _ content: Content, _ inputs: _SceneAccessoryInputs
) -> _SceneAccessoryOutputs {
    return Content._makeSceneAccessory(content: _GraphValue(content), inputs: inputs)
}

extension Optional: SceneAccessoryContent where Wrapped: SceneAccessoryContent {
    @_implements(SceneAccessoryContent, Body) public typealias AccessoryBody = Never

    nonisolated public static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs {
        guard let wrapped = content.value else { return _SceneAccessoryOutputs() }
        return makeAccessory(wrapped, inputs)
    }
}

extension _ConditionalContent: SceneAccessoryContent
where TrueContent: SceneAccessoryContent, FalseContent: SceneAccessoryContent {
    @_implements(SceneAccessoryContent, Body) public typealias AccessoryBody = Never

    nonisolated public init(storage: Storage) { self.init(storage) }

    nonisolated public static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs {
        switch content.value.storage {
        case let .trueContent(value): return makeAccessory(value, inputs)
        case let .falseContent(value): return makeAccessory(value, inputs)
        }
    }
}

extension ForEach: SceneAccessoryContent where Content: SceneAccessoryContent {
    @_implements(SceneAccessoryContent, Body) public typealias AccessoryBody = Never

    nonisolated public static func _makeSceneAccessory(
        content: _GraphValue<Self>, inputs: _SceneAccessoryInputs
    ) -> _SceneAccessoryOutputs {
        return onMain {
            let list = content.value
            var output = _SceneAccessoryOutputs()
            for element in list.data {
                output.contents.append(contentsOf: makeAccessory(list.content(element), inputs).contents)
            }
            return output
        }
    }
}
