// Limits the font picker to fonts for chosen languages.
//
// Used by apps that show the system font picker.
// Uses Foundation predicates.
//
// Main parts, in order: the stored filter and the property.

import Foundation
import ObjectiveC

private nonisolated(unsafe) var languageFilterKey: UInt8 = 0

extension UIFontPickerViewController.Configuration {
    @MainActor @preconcurrency public var languageFilter: Predicate<[String]>? {
        get { objc_getAssociatedObject(self, &languageFilterKey) as? Predicate<[String]> }
        set {
            objc_setAssociatedObject(self, &languageFilterKey, newValue, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            filteredLanguagesPredicate = newValue.map { filter in
                NSPredicate { languages, _ in
                    guard let languages = languages as? [String] else { return false }
                    return (try? filter.evaluate(languages)) ?? false
                }
            }
        }
    }
}
