// Supplies the older names for MIDI note attributes.
//
// Used by source written before the note attribute enum.
// Uses the note attribute values from the MIDI protocol.
//
// Main parts, in order: no attribute, manufacturer, profile, and pitch.

@_alwaysEmitIntoClient public var kMIDINoteAttributeNone: Int { 0 }
@_alwaysEmitIntoClient public var kMIDINoteAttributeManufacturerSpecific: Int { 1 }
@_alwaysEmitIntoClient public var kMIDINoteAttributeProfileSpecific: Int { 2 }
@_alwaysEmitIntoClient public var kMIDINoteAttributePitch: Int { 3 }
