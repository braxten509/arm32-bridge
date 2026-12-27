// The photo picker screen as Swift sees it: its results, its delegate and its setup.
//
// Used by games that let the player pick photos.
// Uses the picker's Objective-C screen; this phone has no photos, so it closes with no results.
//
// Main parts, in order: a result, the delegate protocol, the bridge, and the screen's members.

import Foundation
import ObjectiveC
import UIKit

@objc private protocol ThumbnailRequesting {
    @objc(requestThumbnailImageURLForPreferredSize:resultHandler:)
    func requestThumbnail(_ size: PHPickerThumbnailSize, _ handler: @escaping (NSURL?, NSError?) -> Void)
}

public struct PHPickerResult: Equatable, Hashable {
    let object: __PHPickerResult
    public let itemProvider: NSItemProvider

    init(_ object: __PHPickerResult) {
        self.object = object
        itemProvider = object.itemProvider
    }

    public var assetIdentifier: String? {
        object.assetIdentifier
    }

    public func requestThumbnailImageURL(
        preferredSize: PHPickerThumbnailSize, resultHandler: @escaping (Result<URL, any Error>) -> Void
    ) {
        unsafeBitCast(object, to: ThumbnailRequesting.self).requestThumbnail(preferredSize) { url, error in
            if let url {
                resultHandler(.success(url as URL))
            } else {
                resultHandler(.failure(error ?? NSError(domain: "PHPhotosErrorDomain", code: 3311)))
            }
        }
    }
}

@preconcurrency @MainActor public protocol PHPickerViewControllerDelegate: AnyObject {
    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult])
    func pickerDidPerformPrimaryAction(_ picker: PHPickerViewController)
    func pickerDidPerformSecondaryAction(_ picker: PHPickerViewController)
}

extension PHPickerViewControllerDelegate {
    @MainActor @preconcurrency public func pickerDidPerformPrimaryAction(_ picker: PHPickerViewController) {}

    @MainActor @preconcurrency public func pickerDidPerformSecondaryAction(_ picker: PHPickerViewController) {}
}

@MainActor private final class PickerDelegateBridge: NSObject, __PHPickerViewControllerDelegate {
    weak var delegate: (any PHPickerViewControllerDelegate)?

    func picker(_ picker: PHPickerViewController, didFinishPicking results: [__PHPickerResult]) {
        delegate?.picker(picker, didFinishPicking: results.map { PHPickerResult($0) })
    }

    func pickerDidPerformPrimaryAction(_ picker: PHPickerViewController) {
        delegate?.pickerDidPerformPrimaryAction(picker)
    }

    func pickerDidPerformSecondaryAction(_ picker: PHPickerViewController) {
        delegate?.pickerDidPerformSecondaryAction(picker)
    }
}

@MainActor private var configurationKey: UInt8 = 0
@MainActor private var delegateKey: UInt8 = 0

extension PHPickerViewController {
    @MainActor @preconcurrency public var configuration: PHPickerConfiguration {
        objc_getAssociatedObject(self, &configurationKey) as? PHPickerConfiguration ?? PHPickerConfiguration()
    }

    @MainActor @preconcurrency public weak var delegate: (any PHPickerViewControllerDelegate)? {
        get { (objc_getAssociatedObject(self, &delegateKey) as? PickerDelegateBridge)?.delegate }
        set {
            let bridge = PickerDelegateBridge()
            bridge.delegate = newValue
            objc_setAssociatedObject(self, &delegateKey, bridge, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            __delegate = bridge
        }
    }

    @MainActor @preconcurrency public convenience init(configuration: PHPickerConfiguration) {
        self.init(__configuration: configuration.makeObject())
        objc_setAssociatedObject(self, &configurationKey, configuration, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
    }

    @MainActor @preconcurrency public func updatePicker(using configuration: PHPickerConfiguration.Update) {
        let selector = NSSelectorFromString("updatePickerUsingConfiguration:")
        guard let object = configuration.makeObject(), responds(to: selector) else { return }
        _ = perform(selector, with: object)
    }
}
