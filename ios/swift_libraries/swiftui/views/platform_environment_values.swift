// Gives compiled programs the environment values used by views.
//
// Used by drawing, layout, and scene code.
// Uses the existing style storage where several APIs read the same setting.
//
// Main parts, in order: object access, appearance, and device settings.

import Foundation
import Observation
import UIKit

private struct AccentColorSetting: EnvironmentKey { static let defaultValue: Color? = nil }
private struct ActiveAppearanceSetting: EnvironmentKey { static let defaultValue = true }
private struct ReducedLuminanceSetting: EnvironmentKey { static let defaultValue = false }
private struct ReducedResourceSetting: EnvironmentKey { static let defaultValue = false }
private struct MaterialAppearanceSetting: EnvironmentKey {
    static let defaultValue = MaterialActiveAppearance.automatic
}
private struct DynamicRangeSetting: EnvironmentKey { static let defaultValue: Image.DynamicRange? = nil }

extension EnvironmentObject {
    @MainActor @preconcurrency
    public var optionalWrappedValue: ObjectType? { return _store }
}

extension EnvironmentValues {
    public subscript<Model: AnyObject & Observable>(objectType: Model.Type) -> Model? {
        get { return self[model: ModelKind<Model>()] }
        set { self[model: ModelKind<Model>()] = newValue }
    }

    public var accentColor: Color? {
        get { return self[AccentColorSetting.self] }
        set { self[AccentColorSetting.self] = newValue }
    }

    public var foregroundColor: Color? {
        get { return drawingForeground.first?.storage.box.value as? Color }
        set { drawingForeground = newValue.map { [AnyShapeStyle($0)] } ?? [] }
    }

    public var tint: AnyShapeStyle? {
        get { return drawingTint }
        set { drawingTint = newValue }
    }

    public var tintColor: Color? {
        get { return drawingTint?.storage.box.value as? Color }
        set { drawingTint = newValue.map { AnyShapeStyle($0) } }
    }

    public var backgroundMaterial: Material? {
        get { return drawingBackground?.storage.box.value as? Material }
        set { drawingBackground = newValue.map { AnyShapeStyle($0) } }
    }

    public var materialActiveAppearance: MaterialActiveAppearance {
        get { return self[MaterialAppearanceSetting.self] }
        set { self[MaterialAppearanceSetting.self] = newValue }
    }

    public var appearsActive: Bool {
        get { return self[ActiveAppearanceSetting.self] }
        set { self[ActiveAppearanceSetting.self] = newValue }
    }

    public var realHorizontalSizeClass: UserInterfaceSizeClass? {
        get { return horizontalSizeClass }
        set { horizontalSizeClass = newValue }
    }

    public var realVerticalSizeClass: UserInterfaceSizeClass? {
        get { return verticalSizeClass }
        set { verticalSizeClass = newValue }
    }

    public var isLuminanceReduced: Bool {
        get { return self[ReducedLuminanceSetting.self] }
        set { self[ReducedLuminanceSetting.self] = newValue }
    }

    public var systemPrefersReducedResourceUsage: Bool {
        get { return self[ReducedResourceSetting.self] }
        set { self[ReducedResourceSetting.self] = newValue }
    }

    public var allowedDynamicRange: Image.DynamicRange? {
        get { return self[DynamicRangeSetting.self] }
        set { self[DynamicRangeSetting.self] = newValue }
    }
}
