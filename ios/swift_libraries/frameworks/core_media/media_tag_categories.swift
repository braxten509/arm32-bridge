// The tag kinds that say how two-eye and all-around video is laid out.
//
// Used by games that play or make stereo video.
// Uses only Swift values; the category codes match the ones media files carry.
//
// Main parts, in order: making the categories, the known categories, the tag makers.

@_exported import CoreMedia

private func codeKind<T: RawRepresentable>(_ rawCategory: FourCharCode) -> CMTypedTag<T>.Category
where T.RawValue == UInt64 {
    CMTypedTag<T>.Category(rawCategory: rawCategory, valueForTagValue: { tagValue in
        guard case .osType(let code) = tagValue else { return nil }
        return T(rawValue: UInt64(code))
    }, tagValueForValue: { .osType(OSType(truncatingIfNeeded: $0.rawValue)) })
}

private func flagKind<T: OptionSet>(_ rawCategory: FourCharCode) -> CMTypedTag<T>.Category
where T.RawValue == UInt64 {
    CMTypedTag<T>.Category(rawCategory: rawCategory, valueForTagValue: { tagValue in
        guard case .flags(let flags) = tagValue else { return nil }
        return T(rawValue: flags)
    }, tagValueForValue: { .flags($0.rawValue) })
}

extension CMTypedTag.Category {
    public static var packingType: CMTypedTag<CMPackingType>.Category { codeKind(0x7061636B) }

    public static var projectionType: CMTypedTag<CMProjectionType>.Category { codeKind(0x70726F6A) }

    public static var stereoView: CMTypedTag<CMStereoViewComponents>.Category { flagKind(0x65796573) }

    public static var stereoViewInterpretation: CMTypedTag<CMStereoViewInterpretationOptions>.Category {
        flagKind(0x65796569)
    }
}

extension CMTag {
    public static func packingType(_ value: CMPackingType) -> CMTypedTag<CMPackingType> {
        CMTypedTag(category: CMTypedTag<CMPackingType>.Category.packingType, value: value)
    }

    public static func projectionType(_ value: CMProjectionType) -> CMTypedTag<CMProjectionType> {
        CMTypedTag(category: CMTypedTag<CMProjectionType>.Category.projectionType, value: value)
    }

    public static func stereoView(_ value: CMStereoViewComponents) -> CMTypedTag<CMStereoViewComponents> {
        CMTypedTag(category: CMTypedTag<CMStereoViewComponents>.Category.stereoView, value: value)
    }

    public static func stereoViewInterpretation(
        _ value: CMStereoViewInterpretationOptions
    ) -> CMTypedTag<CMStereoViewInterpretationOptions> {
        CMTypedTag(category: CMTypedTag<CMStereoViewInterpretationOptions>.Category.stereoViewInterpretation,
            value: value)
    }
}
