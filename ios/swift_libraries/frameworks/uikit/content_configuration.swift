// The two sides of a view's contents: a value that describes them and a view that shows it.
//
// Used by cells, content views and view controllers that take configurations.
// Uses the list and unavailable configurations and the shared content drawing.
//
// Main parts, in order: the protocols, the list content view, then the unavailable content view.

import Foundation
import ObjectiveC

public protocol UIContentConfiguration {
    @MainActor func makeContentView() -> any UIView & UIContentView
    func updated(for state: any UIConfigurationState) -> Self
}

@MainActor public protocol UIContentView: NSObjectProtocol {
    var configuration: any UIContentConfiguration { get set }
    func supports(_ configuration: any UIContentConfiguration) -> Bool
}

extension UIContentView {
    @MainActor public func supports(_ configuration: any UIContentConfiguration) -> Bool {
        type(of: configuration) == type(of: self.configuration)
    }
}

private var listViewKey: UInt8 = 0
private var unavailableViewKey: UInt8 = 0

extension UIListContentView: UIContentView {
    @MainActor public func supports(_ configuration: any UIContentConfiguration) -> Bool {
        configuration is UIListContentConfiguration
    }

    @MainActor public var configuration: any UIContentConfiguration {
        get { (associatedValue(self, &listViewKey) as UIListContentConfiguration?) ?? .cell() }
        set(config) {
            guard let list = config as? UIListContentConfiguration else {
                preconditionFailure("UIListContentView only takes a UIListContentConfiguration.")
            }
            associate(list, with: self, &listViewKey)
            drawContent(list.layout, in: self)
        }
    }

    @MainActor @preconcurrency public convenience init(configuration: UIListContentConfiguration) {
        self.init(__configuration: unsafeDowncast(configuration.nativeObject(), to: __UIListContentConfiguration.self))
        self.configuration = configuration
    }
}

extension UIContentUnavailableView: UIContentView {
    @MainActor public func supports(_ configuration: any UIContentConfiguration) -> Bool {
        configuration is UIContentUnavailableConfiguration
    }

    @MainActor public var configuration: any UIContentConfiguration {
        get { (associatedValue(self, &unavailableViewKey) as UIContentUnavailableConfiguration?) ?? .empty() }
        set(config) {
            guard let unavailable = config as? UIContentUnavailableConfiguration else {
                preconditionFailure("UIContentUnavailableView only takes a UIContentUnavailableConfiguration.")
            }
            associate(unavailable, with: self, &unavailableViewKey)
            backgroundColor = unavailable.background.backgroundColor
            drawContent(unavailable.layout, in: self)
        }
    }

    @MainActor @preconcurrency public convenience init(configuration: UIContentUnavailableConfiguration) {
        let native = unsafeDowncast(configuration.nativeObject(), to: __UIContentUnavailableConfiguration.self)
        self.init(__configuration: native)
        self.configuration = configuration
    }
}
