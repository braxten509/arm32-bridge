// How a collection view list looks and behaves, and the layouts made from that.
//
// Used by games that show lists in collection views.
// Uses the separator configuration and UIKit's Objective-C list layout.
//
// Main parts, in order: the values, the Objective-C twin, then the layout makers.

import Foundation
import ObjectiveC

public struct UICollectionLayoutListConfiguration {
    public enum Appearance {
        case plain
        case grouped
        case insetGrouped
        case sidebar
        case sidebarPlain

        var ordinal: Int {
            switch self {
            case .plain: return 0
            case .grouped: return 1
            case .insetGrouped: return 2
            case .sidebar: return 3
            case .sidebarPlain: return 4
            }
        }
    }

    public enum HeaderMode {
        case none, supplementary, firstItemInSection

        var ordinal: Int {
            switch self {
            case .none: return 0
            case .supplementary: return 1
            case .firstItemInSection: return 2
            }
        }
    }

    public enum FooterMode {
        case none, supplementary

        var ordinal: Int {
            switch self {
            case .none: return 0
            case .supplementary: return 1
            }
        }
    }

    public typealias SwipeActionsConfigurationProvider = (_ indexPath: IndexPath) -> UISwipeActionsConfiguration?
    public typealias ItemSeparatorHandler = (
        _ itemIndexPath: IndexPath, _ sectionSeparatorConfiguration: UIListSeparatorConfiguration
    ) -> UIListSeparatorConfiguration

    private let ownAppearance: Appearance
    public var appearance: Appearance { ownAppearance }
    public var showsSeparators: Bool = true
    public var separatorConfiguration: UIListSeparatorConfiguration
    public var itemSeparatorHandler: ItemSeparatorHandler?
    public var backgroundColor: UIColor?
    public var leadingSwipeActionsConfigurationProvider: SwipeActionsConfigurationProvider?
    public var trailingSwipeActionsConfigurationProvider: SwipeActionsConfigurationProvider?
    public var headerMode: HeaderMode = .none
    public var footerMode: FooterMode = .none
    public var headerTopPadding: CGFloat?
    private var hugging = 0

    public init(appearance: Appearance) {
        ownAppearance = appearance
        separatorConfiguration = UIListSeparatorConfiguration(listAppearance: appearance)
    }

    func nativeObject() -> NSObject {
        let object = makeNative("UICollectionLayoutListConfiguration", "initWithAppearance:", appearance.ordinal)
        setIfTaken(object, "showsSeparators", showsSeparators)
        setIfTaken(object, "separatorConfiguration", separatorConfiguration._bridgeToObjectiveC())
        setIfTaken(object, "backgroundColor", backgroundColor)
        setIfTaken(object, "headerMode", headerMode.ordinal)
        setIfTaken(object, "footerMode", footerMode.ordinal)
        setIfTaken(object, "contentHuggingElements", hugging)
        if let headerTopPadding { setIfTaken(object, "headerTopPadding", headerTopPadding) }
        giveSwipes(leadingSwipeActionsConfigurationProvider, to: object, "leadingSwipeActionsConfigurationProvider")
        giveSwipes(trailingSwipeActionsConfigurationProvider, to: object, "trailingSwipeActionsConfigurationProvider")
        if let handler = itemSeparatorHandler {
            let block: @convention(block) (NSIndexPath, __UIListSeparatorConfiguration)
                -> __UIListSeparatorConfiguration = { path, usual in
                    let own = UIListSeparatorConfiguration._unconditionallyBridgeFromObjectiveC(usual)
                    return handler(path as IndexPath, own)._bridgeToObjectiveC()
                }
            setIfTaken(object, "itemSeparatorHandler", block)
        }
        return object
    }

    private func giveSwipes(_ provider: SwipeActionsConfigurationProvider?, to object: NSObject, _ key: String) {
        guard let provider else { return }
        let block: @convention(block) (NSIndexPath) -> UISwipeActionsConfiguration? = { path in
            provider(path as IndexPath)
        }
        setIfTaken(object, key, block)
    }
}

extension UICollectionLayoutListConfiguration {
    public struct ContentHuggingElements: OptionSet {
        public let rawValue: Int
        public init(rawValue: Int) { self.rawValue = rawValue }
        public static let supplementaryHeader = ContentHuggingElements(rawValue: 1)
    }

    public var contentHuggingElements: ContentHuggingElements {
        get { ContentHuggingElements(rawValue: hugging) }
        set { hugging = newValue.rawValue }
    }
}

extension UICollectionViewCompositionalLayout {
    @MainActor @preconcurrency public static func list(using configuration: UICollectionLayoutListConfiguration)
        -> UICollectionViewCompositionalLayout
    {
        let (objectClass, selector, code) = nativeMaker(
            "UICollectionViewCompositionalLayout", "layoutWithListConfiguration:")
        typealias Call = @convention(c) (AnyClass, Selector, NSObject) -> Unmanaged<NSObject>
        let made = unsafeBitCast(code, to: Call.self)(objectClass, selector, configuration.nativeObject())
        return made.takeUnretainedValue() as! UICollectionViewCompositionalLayout
    }
}

extension NSCollectionLayoutSection {
    @MainActor @preconcurrency public static func list(
        using configuration: UICollectionLayoutListConfiguration,
        layoutEnvironment: any NSCollectionLayoutEnvironment
    ) -> NSCollectionLayoutSection {
        let (objectClass, selector, code) = nativeMaker(
            "NSCollectionLayoutSection", "sectionWithListConfiguration:layoutEnvironment:")
        typealias Call = @convention(c) (AnyClass, Selector, NSObject, AnyObject) -> Unmanaged<NSObject>
        let made = unsafeBitCast(code, to: Call.self)(
            objectClass, selector, configuration.nativeObject(), layoutEnvironment as AnyObject)
        return made.takeUnretainedValue() as! NSCollectionLayoutSection
    }
}

extension NSCollectionLayoutGroup {
    @MainActor @preconcurrency public class func horizontalGroup(
        with size: NSCollectionLayoutSize, repeatingSubitem subitem: NSCollectionLayoutItem, count: Int
    ) -> NSCollectionLayoutGroup {
        .horizontal(layoutSize: size, repeatingSubitem: subitem, count: count)
    }

    @MainActor @preconcurrency public class func verticalGroup(
        with size: NSCollectionLayoutSize, repeatingSubitem subitem: NSCollectionLayoutItem, count: Int
    ) -> NSCollectionLayoutGroup {
        .vertical(layoutSize: size, repeatingSubitem: subitem, count: count)
    }
}
