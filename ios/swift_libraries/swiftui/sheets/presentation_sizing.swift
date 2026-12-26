// Lets a presented view choose a size based on its content.
//
// Used by popovers and sheets that take a proposed size.
// Uses the same size offers as layout views.
//
// Main parts, in order: size offers, system sizes, and adjusted sizes.

import CoreGraphics

public protocol PresentationSizing {
    func proposedSize(for root: PresentationSizingRoot, context: PresentationSizingContext) -> ProposedViewSize
}

public struct PresentationSizingRoot {
    let measure: (ProposedViewSize) -> CGSize

    public func sizeThatFits(_ proposal: ProposedViewSize) -> CGSize { return measure(proposal) }
}

public struct PresentationSizingContext {
    var available = ProposedViewSize.unspecified
    var compact = true
    var previous = ProposedViewSize.unspecified
}

public struct AutomaticPresentationSizing: PresentationSizing, Sendable {
    public func proposedSize(for root: PresentationSizingRoot, context: PresentationSizingContext) -> ProposedViewSize {
        return context.compact ? context.available : FormPresentationSizing().proposedSize(for: root, context: context)
    }
}

public struct FormPresentationSizing: PresentationSizing, Sendable {
    public func proposedSize(for root: PresentationSizingRoot, context: PresentationSizingContext) -> ProposedViewSize {
        return ProposedViewSize(width: min(context.available.width ?? 540, 540), height: context.available.height)
    }
}

public struct PagePresentationSizing: PresentationSizing, Sendable {
    public func proposedSize(for root: PresentationSizingRoot, context: PresentationSizingContext) -> ProposedViewSize {
        return context.available
    }
}

public struct FittedPresentationSizing: PresentationSizing, Sendable {
    public func proposedSize(for root: PresentationSizingRoot, context: PresentationSizingContext) -> ProposedViewSize {
        let size = root.sizeThatFits(.unspecified)
        return ProposedViewSize(
            width: min(size.width, context.available.width ?? size.width),
            height: min(size.height, context.available.height ?? size.height))
    }
}

extension PresentationSizing where Self == AutomaticPresentationSizing {
    public static var automatic: Self { return Self() }
}

extension PresentationSizing where Self == FormPresentationSizing {
    public static var form: Self { return Self() }
}

extension PresentationSizing where Self == PagePresentationSizing {
    public static var page: Self { return Self() }
}

extension PresentationSizing where Self == FittedPresentationSizing {
    public static var fitted: Self { return Self() }
}

private struct AdjustedPresentationSizing<Base: PresentationSizing>: PresentationSizing {
    let base: Base
    let horizontal: Bool
    let vertical: Bool
    let sticky: Bool

    func proposedSize(for root: PresentationSizingRoot, context: PresentationSizingContext) -> ProposedViewSize {
        var proposal = base.proposedSize(for: root, context: context)
        if sticky {
            if horizontal, let width = context.previous.width { proposal.width = max(width, proposal.width ?? 0) }
            if vertical, let height = context.previous.height { proposal.height = max(height, proposal.height ?? 0) }
        } else {
            if horizontal { proposal.width = nil }
            if vertical { proposal.height = nil }
            let size = root.sizeThatFits(proposal)
            if horizontal { proposal.width = size.width }
            if vertical { proposal.height = size.height }
        }
        return proposal
    }
}

extension PresentationSizing {
    public func sticky(horizontal: Bool = false, vertical: Bool = false) -> some PresentationSizing {
        return AdjustedPresentationSizing(base: self, horizontal: horizontal, vertical: vertical, sticky: true)
    }

    public func fitted(horizontal: Bool, vertical: Bool) -> some PresentationSizing {
        return AdjustedPresentationSizing(base: self, horizontal: horizontal, vertical: vertical, sticky: false)
    }
}
