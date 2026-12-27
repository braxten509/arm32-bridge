// The message a view controller lays over its view while it has nothing else to show.
//
// Used by view controllers that set or update an unavailable content configuration.
// Uses the unavailable content configuration and its state.
//
// Main parts, in order: the stored values, then the view controller's calls.

import Foundation
import ObjectiveC

private var unavailableConfigurationKey: UInt8 = 0
private var unavailableContentKey: UInt8 = 0

extension UIViewController {
    @MainActor @preconcurrency public var contentUnavailableConfiguration: (any UIContentConfiguration)? {
        get { associatedValue(self, &unavailableConfigurationKey) }
        set(config) {
            associate(config, with: self, &unavailableConfigurationKey)
            let old = objc_getAssociatedObject(self, &unavailableContentKey) as? UIView
            guard let config else {
                old?.removeFromSuperview()
                objc_setAssociatedObject(self, &unavailableContentKey, nil, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
                return
            }
            if let current = old as? any UIContentView, current.supports(config) {
                current.configuration = config
                return
            }
            old?.removeFromSuperview()
            let made = config.makeContentView()
            made.frame = view.bounds
            made.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            view.addSubview(made)
            objc_setAssociatedObject(self, &unavailableContentKey, made, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        }
    }

    @objc(_bridgedContentUnavailableConfigurationState) @MainActor @preconcurrency dynamic open
        var contentUnavailableConfigurationState: UIContentUnavailableConfigurationState
    {
        var state = UIContentUnavailableConfigurationState(traitCollection: traitCollection)
        state.searchText = navigationItem.searchController?.searchBar.text
        return state
    }

    @objc(_bridgedUpdateContentUnavailableConfigurationUsingState:) @MainActor @preconcurrency dynamic open
        func updateContentUnavailableConfiguration(using state: UIContentUnavailableConfigurationState)
    {}
}
