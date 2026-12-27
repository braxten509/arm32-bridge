// What a cell or list header shows, its current state, and the calls that update it.
//
// Used by games with cells that take configurations or override state updates.
// Uses the content and background configurations, and UIKit's Objective-C cell settings.
//
// Main parts, in order: showing content, collection cells, table cells, then headers and footers.

import Foundation
import ObjectiveC

private var contentKey: UInt8 = 0
private var contentViewKey: UInt8 = 0
private var backgroundKey: UInt8 = 0
private var updateHandlerKey: UInt8 = 0

/// The usual contents UIKit gives a row or header for its kind and the list it is in.
@MainActor private func usualContents(of view: UIView) -> UIListContentConfiguration? {
    let selector = NSSelectorFromString("defaultContentConfiguration")
    guard view.responds(to: selector) else { return nil }
    return (view.perform(selector)?.takeUnretainedValue() as? NSObject).map { UIListContentConfiguration(object: $0) }
}

/// Shows a content configuration in a cell, reusing its view where the view can take it.
///
/// Table cells draw UIKit's list contents with their own labels; all others get a content view.
@MainActor func showContent(_ configuration: (any UIContentConfiguration)?, in cell: UIView, holder: UIView) {
    associate(configuration, with: cell, &contentKey)
    let setter = NSSelectorFromString("setContentConfiguration:")
    let list = configuration as? UIListContentConfiguration
    let oldView = objc_getAssociatedObject(cell, &contentViewKey) as? UIView
    if cell.responds(to: setter) {
        _ = cell.perform(setter, with: list?.nativeObject())
        if list != nil || configuration == nil {
            oldView?.removeFromSuperview()
            objc_setAssociatedObject(cell, &contentViewKey, nil, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            return
        }
    }
    guard let configuration else {
        oldView?.removeFromSuperview()
        objc_setAssociatedObject(cell, &contentViewKey, nil, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        return
    }
    if let current = oldView as? any UIContentView, current.supports(configuration) {
        current.configuration = configuration
        return
    }
    oldView?.removeFromSuperview()
    let made = configuration.makeContentView()
    made.frame = holder.bounds
    made.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    holder.addSubview(made)
    objc_setAssociatedObject(cell, &contentViewKey, made, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
}

/// Shows the cell's contents as they should look in a new state, keeping the game's own value as it was.
@MainActor private func showContent(of cell: UIView, in state: any UIConfigurationState) {
    let update = NSSelectorFromString("updateConfigurationUsingState:")
    if cell.responds(to: update) { _ = cell.perform(update, with: nativeConfigurationState(state)) }
    let name = "automaticallyUpdatesContentConfiguration"
    if cell.responds(to: NSSelectorFromString(name)), cell.value(forKey: name) as? Bool == false { return }
    // UIKit itself shows its own contents; setting them again here would ask for the next update at once.
    if let original = shownContent(of: cell),
        let view = objc_getAssociatedObject(cell, &contentViewKey) as? any UIContentView
    {
        view.configuration = original.updated(for: state)
    }
}

@MainActor func shownContent(of cell: UIView) -> (any UIContentConfiguration)? {
    associatedValue(cell, &contentKey)
}

@MainActor private func showBackground(_ configuration: UIBackgroundConfiguration?, in cell: UIView) {
    associate(configuration, with: cell, &backgroundKey)
    let setter = NSSelectorFromString("setBackgroundConfiguration:")
    if cell.responds(to: setter) {
        _ = cell.perform(setter, with: configuration?.native.object)
        return
    }
    guard let configuration else { return }
    cell.backgroundColor = configuration.backgroundColor.map { configuration.resolvedBackgroundColor(for: $0) }
    cell.layer.cornerRadius = configuration.cornerRadius
    cell.layer.borderWidth = configuration.strokeWidth
    if let stroke = configuration.strokeColor {
        cell.layer.borderColor = configuration.resolvedStrokeColor(for: stroke).cgColor
    }
}

@MainActor private func flag(_ view: UIView, _ name: String) -> Bool {
    let selector = NSSelectorFromString("is" + name.prefix(1).uppercased() + name.dropFirst())
    guard view.responds(to: selector) else { return false }
    return view.value(forKey: name) as? Bool ?? false
}

@MainActor private func cellState(_ cell: UIView) -> UICellConfigurationState {
    var state = UICellConfigurationState(traitCollection: cell.traitCollection)
    state.isSelected = flag(cell, "selected")
    state.isHighlighted = flag(cell, "highlighted")
    state.isFocused = cell.isFocused
    state.isEditing = flag(cell, "editing")
    return state
}

@MainActor private func requestUpdate(_ view: UIView) {
    let selector = NSSelectorFromString("setNeedsUpdateConfiguration")
    if view.responds(to: selector) { _ = view.perform(selector) }
}

@MainActor private func giveHandler(_ block: AnyObject?, to view: UIView) {
    let selector = NSSelectorFromString("setConfigurationUpdateHandler:")
    if view.responds(to: selector) { _ = view.perform(selector, with: block) }
    requestUpdate(view)
}

extension UICollectionViewCell {
    @MainActor @preconcurrency public var contentConfiguration: (any UIContentConfiguration)? {
        get { shownContent(of: self) }
        set(config) { showContent(config, in: self, holder: contentView) }
    }

    @MainActor @preconcurrency public var backgroundConfiguration: UIBackgroundConfiguration? {
        get { associatedValue(self, &backgroundKey) }
        set(backgroundConfiguration) { showBackground(backgroundConfiguration, in: self) }
    }

    @MainActor @preconcurrency public func defaultBackgroundConfiguration() -> UIBackgroundConfiguration {
        .listCell()
    }

    @objc(_bridgedConfigurationState) @MainActor @preconcurrency dynamic open var configurationState:
        UICellConfigurationState
    {
        var state = cellState(self)
        var parent = superview
        while let view = parent, !(view is UICollectionView) { parent = view.superview }
        state.isEditing = parent.map { flag($0, "editing") } ?? false
        return state
    }

    @objc(_bridgedUpdateConfigurationUsingState:) @MainActor @preconcurrency dynamic open func updateConfiguration(
        using state: UICellConfigurationState
    ) {
        showContent(of: self, in: state)
    }

    public typealias ConfigurationUpdateHandler = (_ cell: UICollectionViewCell, _ state: UICellConfigurationState)
        -> Void

    @MainActor @preconcurrency public var configurationUpdateHandler: ConfigurationUpdateHandler? {
        get { associatedValue(self, &updateHandlerKey) }
        set {
            associate(newValue, with: self, &updateHandlerKey)
            let block: (@convention(block) (UICollectionViewCell, __UICellConfigurationState) -> Void)? =
                newValue.map { handler in
                    { cell, state in
                        MainActor.assumeIsolated {
                            handler(cell, UICellConfigurationState._unconditionallyBridgeFromObjectiveC(state))
                        }
                    }
                }
            giveHandler(block.map { $0 as AnyObject }, to: self)
        }
    }
}

extension UICollectionViewListCell {
    @MainActor @preconcurrency public func defaultContentConfiguration() -> UIListContentConfiguration {
        usualContents(of: self) ?? .cell()
    }
}

extension UITableViewCell {
    @MainActor @preconcurrency public var contentConfiguration: (any UIContentConfiguration)? {
        get { shownContent(of: self) }
        set(config) { showContent(config, in: self, holder: contentView) }
    }

    @MainActor @preconcurrency public func defaultContentConfiguration() -> UIListContentConfiguration {
        usualContents(of: self) ?? .cell()
    }

    @MainActor @preconcurrency public var backgroundConfiguration: UIBackgroundConfiguration? {
        get { associatedValue(self, &backgroundKey) }
        set(backgroundConfiguration) { showBackground(backgroundConfiguration, in: self) }
    }

    @MainActor @preconcurrency public func defaultBackgroundConfiguration() -> UIBackgroundConfiguration {
        .listCell()
    }

    @objc(_bridgedConfigurationState) @MainActor @preconcurrency dynamic open var configurationState:
        UICellConfigurationState
    { cellState(self) }

    @objc(_bridgedUpdateConfigurationUsingState:) @MainActor @preconcurrency dynamic open func updateConfiguration(
        using state: UICellConfigurationState
    ) { showContent(of: self, in: state) }

    public typealias ConfigurationUpdateHandler = (_ cell: UITableViewCell, _ state: UICellConfigurationState)
        -> Void

    @MainActor @preconcurrency public var configurationUpdateHandler: ConfigurationUpdateHandler? {
        get { associatedValue(self, &updateHandlerKey) }
        set {
            associate(newValue, with: self, &updateHandlerKey)
            let block: (@convention(block) (UITableViewCell, __UICellConfigurationState) -> Void)? =
                newValue.map { handler in
                    { cell, state in
                        MainActor.assumeIsolated {
                            handler(cell, UICellConfigurationState._unconditionallyBridgeFromObjectiveC(state))
                        }
                    }
                }
            giveHandler(block.map { $0 as AnyObject }, to: self)
        }
    }
}

extension UITableViewHeaderFooterView {
    @MainActor @preconcurrency public var contentConfiguration: (any UIContentConfiguration)? {
        get { shownContent(of: self) }
        set(config) { showContent(config, in: self, holder: contentView) }
    }

    @MainActor @preconcurrency public func defaultContentConfiguration() -> UIListContentConfiguration {
        usualContents(of: self) ?? .header()
    }

    @MainActor @preconcurrency public var backgroundConfiguration: UIBackgroundConfiguration? {
        get { associatedValue(self, &backgroundKey) }
        set(backgroundConfiguration) { showBackground(backgroundConfiguration, in: self) }
    }

    @MainActor @preconcurrency public func defaultBackgroundConfiguration() -> UIBackgroundConfiguration {
        .listHeader()
    }

    @objc(_bridgedConfigurationState) @MainActor @preconcurrency dynamic open var configurationState:
        UIViewConfigurationState
    { UIViewConfigurationState(traitCollection: traitCollection) }

    @objc(_bridgedUpdateConfigurationUsingState:) @MainActor @preconcurrency dynamic open func updateConfiguration(
        using state: UIViewConfigurationState
    ) { showContent(of: self, in: state) }

    public typealias ConfigurationUpdateHandler = (
        _ headerFooterView: UITableViewHeaderFooterView, _ state: UIViewConfigurationState
    ) -> Void

    @MainActor @preconcurrency public var configurationUpdateHandler: ConfigurationUpdateHandler? {
        get { associatedValue(self, &updateHandlerKey) }
        set {
            associate(newValue, with: self, &updateHandlerKey)
            let block: (@convention(block) (UITableViewHeaderFooterView, __UIViewConfigurationState) -> Void)? =
                newValue.map { handler in
                    { view, state in
                        MainActor.assumeIsolated {
                            handler(view, UIViewConfigurationState._unconditionallyBridgeFromObjectiveC(state))
                        }
                    }
                }
            giveHandler(block.map { $0 as AnyObject }, to: self)
        }
    }
}
