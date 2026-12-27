// Gives an accessible chart its description and a way to refresh it.
//
// Used by app-provided chart descriptions.
// Uses the system's chart descriptor for the data assistive tools read.
//
// Main parts, in order: the description protocol and its update default.

import Accessibility

public protocol AXChartDescriptorRepresentable {
    func makeChartDescriptor() -> AXChartDescriptor
    func updateChartDescriptor(_ descriptor: AXChartDescriptor)
}

extension AXChartDescriptorRepresentable {
    public func updateChartDescriptor(_ descriptor: AXChartDescriptor) {}
}
