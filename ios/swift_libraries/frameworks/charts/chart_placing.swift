// Puts the views of a chart at their points: labels, titles, legend, annotations.
//
// Used by the chart view and the scrolled plot.
// Uses the labels of chart_layout.swift and the annotations of mark_record.swift.
//
// Main parts, in order: the placing layout, axis labels, axis titles, annotations.

import Foundation
import SwiftUI

/// Where one view of the chart goes.
struct Placement {
    var point: CGPoint
    var anchor: UnitPoint
    var width: CGFloat?
    var height: CGFloat?
    /// The rectangle the view is to be kept inside.
    var fit: CGRect?
}

private struct PlacementKey: LayoutValueKey {
    static var defaultValue: Placement? { nil }
}

extension View {
    func placed(
        _ point: CGPoint, anchor: UnitPoint = .topLeading, width: CGFloat? = nil, height: CGFloat? = nil,
        fit: CGRect? = nil
    ) -> some View {
        return layoutValue(
            key: PlacementKey.self,
            value: Placement(point: point, anchor: anchor, width: width, height: height, fit: fit))
    }
}

/// Takes the room it is offered and puts each view where its placement says.
struct ChartPlacing: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) -> CGSize {
        return proposal.replacingUnspecifiedDimensions()
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) {
        for view in subviews {
            guard let spot = view[PlacementKey.self] else {
                view.place(at: bounds.origin, proposal: ProposedViewSize(width: bounds.width, height: bounds.height))
                continue
            }
            let offer = ProposedViewSize(width: spot.width, height: spot.height)
            let size = view.sizeThatFits(offer)
            var corner = CGPoint(
                x: spot.point.x - size.width * spot.anchor.x, y: spot.point.y - size.height * spot.anchor.y)
            if let fit = spot.fit {
                corner.x = max(fit.minX, min(corner.x, fit.maxX - size.width))
                corner.y = max(fit.minY, min(corner.y, fit.maxY - size.height))
            }
            view.place(at: CGPoint(x: bounds.minX + corner.x, y: bounds.minY + corner.y), proposal: offer)
        }
    }
}

/// The labels of one axis.
struct AxisLabels: View {
    let labels: [AxisText]
    @Binding var measured: [String: CGSize]

    var body: some View {
        ChartPlacing {
            ForEach(0..<labels.count, id: \.self) { index in
                label(labels[index])
            }
        }
    }

    @ViewBuilder
    private func label(_ label: AxisText) -> some View {
        let text = Group {
            if let content = label.content {
                content
            } else {
                Text(verbatim: label.text ?? "")
            }
        }
        .font(label.font ?? .caption2)
        .foregroundStyle(label.style)
        .lineLimit(label.widest == nil ? nil : 1)

        if label.turn != 0 {
            // A turned label is placed by its middle, found from its size turned on its side.
            let middle = CGPoint(
                x: label.point.x + (0.5 - label.anchor.x) * label.size.height,
                y: label.point.y + (0.5 - label.anchor.y) * label.size.width)
            text.fixedSize().rotationEffect(.degrees(label.turn)).placed(middle, anchor: .center)
        } else if label.content != nil || label.font != nil {
            text.fixedSize()
                .onGeometryChange(for: CGSize.self, of: { $0.size }) { measured[label.key] = $0 }
                .placed(label.point, anchor: label.anchor)
        } else if let widest = label.widest, label.size.width > widest {
            text.truncationMode(.tail).placed(label.point, anchor: label.anchor, width: widest)
        } else {
            text.fixedSize().placed(label.point, anchor: label.anchor)
        }
    }
}

struct AxisTitleView: View {
    let title: AxisTitle
    let frame: CGRect
    let isUpright: Bool
    /// The name the title's measured size is kept under.
    let key: String
    /// Where along its edge the title stands when the program does not say.
    let usual: Alignment
    @Binding var measured: [String: CGSize]

    var body: some View {
        let across = isUpright ? frame.height : frame.width
        title.content
            .font(.caption2)
            .foregroundStyle(.secondary)
            .fixedSize()
            .onGeometryChange(for: CGSize.self, of: { $0.size }) { measured[key] = $0 }
            .frame(width: across, height: isUpright ? frame.width : frame.height,
                   alignment: title.alignment ?? usual)
            .rotationEffect(.degrees(isUpright ? -90 : 0))
            .placed(CGPoint(x: frame.midX, y: frame.midY), anchor: .center)
    }
}

/// The views set on marks.
struct AnnotationViews: View {
    let marks: [DrawnMark]
    let plot: CGRect
    let size: CGSize

    private struct Note: Identifiable {
        var id: Int
        var mark: DrawnMark
        var note: MarkAnnotation
    }

    private var notes: [Note] {
        var all: [Note] = []
        for mark in marks {
            for note in mark.record.annotations { all.append(Note(id: all.count, mark: mark, note: note)) }
        }
        return all
    }

    var body: some View {
        ChartPlacing {
            ForEach(notes) { entry in
                placed(entry)
            }
        }
        .placed(.zero, width: size.width, height: size.height)
    }

    private func placed(_ entry: Note) -> some View {
        let box = entry.mark.bounds.offsetBy(dx: plot.minX, dy: plot.minY)
        let note = entry.note
        let gap = note.spacing ?? 4
        var side = note.position.place
        if side == .automatic {
            side = [.sector, .rectangle].contains(entry.mark.record.kind) ? .overlay : .top
        }
        let across: CGFloat
        switch note.alignment.horizontal {
        case .leading: across = 0
        case .trailing: across = 1
        default: across = 0.5
        }
        let down: CGFloat
        switch note.alignment.vertical {
        case .top: down = 0
        case .bottom: down = 1
        default: down = 0.5
        }
        let x = box.minX + box.width * across, y = box.minY + box.height * down
        var point: CGPoint
        var anchor: UnitPoint
        switch side {
        case .top: (point, anchor) = (CGPoint(x: x, y: box.minY - gap), UnitPoint(x: across, y: 1))
        case .bottom: (point, anchor) = (CGPoint(x: x, y: box.maxY + gap), UnitPoint(x: across, y: 0))
        case .leading: (point, anchor) = (CGPoint(x: box.minX - gap, y: y), UnitPoint(x: 1, y: down))
        case .trailing: (point, anchor) = (CGPoint(x: box.maxX + gap, y: y), UnitPoint(x: 0, y: down))
        case .topLeading: (point, anchor) = (CGPoint(x: box.minX - gap, y: box.minY - gap), .bottomTrailing)
        case .topTrailing: (point, anchor) = (CGPoint(x: box.maxX + gap, y: box.minY - gap), .bottomLeading)
        case .bottomLeading: (point, anchor) = (CGPoint(x: box.minX - gap, y: box.maxY + gap), .topTrailing)
        case .bottomTrailing: (point, anchor) = (CGPoint(x: box.maxX + gap, y: box.maxY + gap), .topLeading)
        default:
            (point, anchor) = (CGPoint(x: x, y: y), UnitPoint(x: across, y: down))
            if let focus = entry.mark.focus { point = CGPoint(x: focus.x + plot.minX, y: focus.y + plot.minY) }
        }
        let fit = keptWithin(note.overflow)
        return note.content(AnnotationContext(targetSize: entry.mark.bounds.size))
            .environment(\.chartSettings, ChartSettings())
            .fixedSize()
            .placed(point, anchor: anchor, fit: fit)
    }

    /// The rectangle an annotation is to be moved inside, for the directions its program asks that of.
    /// Left to itself an annotation stays at its mark, even where that is outside the chart.
    private func keptWithin(_ overflow: AnnotationOverflowResolution) -> CGRect? {
        func fits(_ strategy: AnnotationOverflowResolution.Strategy) -> Bool {
            return strategy.form == .fit || strategy.form == .padScale
        }
        let across = fits(overflow.x), down = fits(overflow.y)
        guard across || down else { return nil }
        let inPlot = overflow.x.boundary.edge == .plot || overflow.y.boundary.edge == .plot
        var bounds = inPlot ? plot : CGRect(origin: .zero, size: size)
        // A direction left alone is given room without end.
        if !across { bounds = CGRect(x: -100_000, y: bounds.minY, width: 200_000, height: bounds.height) }
        if !down { bounds = CGRect(x: bounds.minX, y: -100_000, width: bounds.width, height: 200_000) }
        return bounds
    }
}
