// Names pictures and colors that a program keeps in its catalogs.
//
// Used by SwiftUI and UIKit for named assets.
// Uses Foundation to locate the asset bundle.
//
// Main parts, in order: `ImageResource` and `ColorResource`.

import Foundation

public struct ImageResource: Hashable, @unchecked Sendable {
    public let name: String
    public let bundle: Bundle
    public init(name: String, bundle: Bundle) { (self.name, self.bundle) = (name, bundle) }
}

public struct ColorResource: Hashable, @unchecked Sendable {
    public let name: String
    public let bundle: Bundle
    public init(name: String, bundle: Bundle) { (self.name, self.bundle) = (name, bundle) }
}
