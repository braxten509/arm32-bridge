// Records the size and anchor a parent offers to a child.
//
// Used by views that place their own children.
// Uses the same sizes and unit points as layouts.
//
// Main parts, in order: size conversion, a placement, and its starting value.

import CoreGraphics

extension ProposedViewSize {
    public init(_ proposedSize: _ProposedSize) { self = proposedSize.proposal }
}

extension _ProposedSize: Hashable {
    public static func == (first: Self, second: Self) -> Bool {
        return first.proposal == second.proposal
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(proposal.width)
        hasher.combine(proposal.height)
    }
}

extension _ProposedSize {
    public static var _initalizedValue: Self { return Self(proposal: .unspecified) }
}

public struct _Placement: Equatable {
    public var proposedSize: CGSize
    public var anchor: UnitPoint
    public var anchorPosition: CGPoint

    public init(proposedSize: CGSize, anchoring anchor: UnitPoint = .topLeading, at anchorPosition: CGPoint) {
        self.proposedSize = proposedSize
        self.anchor = anchor
        self.anchorPosition = anchorPosition
    }

    public init(proposedSize: CGSize, aligning anchor: UnitPoint, in bounds: CGSize) {
        let position = CGPoint(x: anchor.x * bounds.width, y: anchor.y * bounds.height)
        self.init(proposedSize: proposedSize, anchoring: anchor, at: position)
    }

    public init(proposedSize: _ProposedSize, anchoring anchor: UnitPoint, at anchorPosition: CGPoint) {
        self.init(
            proposedSize: proposedSize.proposal.replacingUnspecifiedDimensions(),
            anchoring: anchor, at: anchorPosition)
    }

    public init(proposedSize: _ProposedSize, aligning anchor: UnitPoint, in bounds: CGSize) {
        self.init(proposedSize: proposedSize.proposal.replacingUnspecifiedDimensions(), aligning: anchor, in: bounds)
    }

    public init(proposedSize: _ProposedSize, at position: CGPoint) {
        self.init(proposedSize: proposedSize, anchoring: .topLeading, at: position)
    }
}

extension _Placement {
    public static var _initalizedValue: Self { return Self(proposedSize: CGSize.zero, at: .zero) }

    private init(proposedSize: CGSize, at position: CGPoint) {
        self.init(proposedSize: proposedSize, anchoring: .topLeading, at: position)
    }
}
