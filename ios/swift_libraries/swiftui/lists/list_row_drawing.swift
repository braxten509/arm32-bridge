// Gives visible list rows their size, background, separators and touch area.
//
// Used by lists and compact tables.
// Uses row traits and UIKit views.
//
// Main parts, in order: row layout, background and separators, and row accessories.

import CoreGraphics
import UIKit

final class ListRowDrawing {
    private final class Surfaces {
        let background = UIView(frame: .zero)
        let topLine = UIView(frame: .zero)
        let bottomLine = UIView(frame: .zero)
    }

    private var surfaces: [PartKey: Surfaces] = [:]

    func row(
        _ source: Item, _ key: PartKey, _ style: ListAppearance, _ inputs: _ViewInputs,
        selected: Bool, action: (() -> Void)?, editing: Bool
    ) -> Item {
        let environment = inputs.environment
        let margins = source.section?.mark.containerValues.listMargins ?? [:]
        let leading = margins[.leading] ?? style.outerInset
        let trailing = margins[.trailing] ?? style.outerInset
        let role = source.section?.role ?? .content
        let isRow = role == .content
        let horizontal: CGFloat = style == .sidebar ? 10 : 16
        var padding = source.trait(ListRowInsetsTraitKey.self)
            ?? EdgeInsets(top: isRow ? 6 : 4, leading: horizontal, bottom: isRow ? 6 : 4, trailing: horizontal)
        for (side, amount) in source.trait(PartialListRowInsets.self) {
            switch side {
            case .top: padding.top = amount
            case .bottom: padding.bottom = amount
            case .leading: padding.leading = amount
            case .trailing: padding.trailing = amount
            }
        }
        padding.leading += 16 * CGFloat(source.trait(DepthTraitKey.self))
        let minimum = isRow ? environment.defaultMinListRowHeight : environment.defaultMinListHeaderHeight ?? 0
        let spacing = isRow ? max(environment.listRowSpacing ?? 0, 0) : 0
        let gap = role == .header
            ? source.trait(ListSectionSpacingTraitKey.self)?.length
                ?? environment.listSectionSpacing?.length
                ?? environment._plainListSectionSpacing
                ?? style.sectionGap : 0
        let background = source.trait(ListRowBackgroundTraitKey.self)
        let badge = source.trait(ListBadgeKey.self)
        let sectionToggle = role == .header && style == .sidebar ? source.section?.mark.isExpanded : nil
        let rowAction = sectionToggle.map { expansion in { expansion.wrappedValue.toggle() } } ?? action
        let decoration = listRowDecoration(source, badge, sectionToggle, editing, inputs, key)

        func face(_ whole: CGRect) -> CGRect {
            return whole.inset(by: EdgeInsets(top: gap, leading: leading, bottom: spacing, trailing: trailing))
        }

        let shown = source.changed(
            size: { offer, item in
                let size = decoration?.size(.unspecified) ?? .zero
                let reserved = size.width > 0 ? size.width + 8 : 0
                let insets = padding.width + leading + trailing + reserved
                let child = item.size(ProposedViewSize(width: offer.width.map { max(0, $0 - insets) }, height: nil))
                let height = max(minimum, max(child.height, size.height) + padding.height) + spacing + gap
                return CGSize(width: offer.width ?? child.width + insets, height: height)
            }, place: { whole, item in
                let size = decoration?.size(.unspecified) ?? .zero
                let reserved = size.width > 0 ? size.width + 8 : 0
                var content = face(whole.rectangle).inset(by: padding)
                content.size.width = max(content.size.width - reserved, 0)
                return aligned(item, ProposedViewSize(width: content.size.width, height: nil), in: content, .leading)
            })

        return shown.placed { [self] whole, look, host, place in
            let face = face(whole.rectangle)
            guard face.size.width > 0, face.size.height > 0 else { return }
            let views = surfaces[key] ?? Surfaces()
            surfaces[key] = views
            views.background.backgroundColor = selected ? .systemFill
                : (isRow && style.isGrouped ? .secondarySystemGroupedBackground : .systemBackground)
            if background == nil && (isRow || style == .plain) {
                host.show(views.background, face, look, inputs)
            }
            if let background {
                listAccessory(background, "background", key, inputs)?.place(Place(face), look, host)
            }
            if let rowAction, look.isTouchable {
                let hit = look.real(face)
                host.touchAreas.append(TouchArea(node: inputs.node, contains: { hit.holds($0) }) {
                    .press(down: {}, up: rowAction, cancel: {})
                })
            }
            place(whole, look, host)
            if let decoration {
                let size = decoration.size(.unspecified)
                let bounds = CGRect(face.right - padding.trailing - size.width, face.middle.y - size.height / 2,
                                    size.width, size.height)
                decoration.place(Place(bounds), look, host)
            }
            guard isRow else { return }
            let height = 1 / max(environment.displayScale, 1)
            let rules = source.trait(RowSeparators.self) + source.trait(SectionSeparators.self)
            for (side, line, show) in [(VerticalEdge.top, views.topLine, false), (.bottom, views.bottomLine, true)] {
                let settings = rules.filter { $0.edges.contains(VerticalEdge.Set(side)) }
                let visible = settings.compactMap(\.visibility).last ?? .automatic
                guard visible == .visible || visible == .automatic && show else { continue }
                line.backgroundColor = settings.compactMap(\.tint).last?.resolve(in: environment).uiColor ?? .separator
                let top = side == .top ? face.top : face.bottom - height
                host.show(line, CGRect(face.left + padding.leading, top, max(face.size.width - padding.leading, 0),
                                      height), look, inputs)
            }
        }
    }
}

private func listRowDecoration(
    _ source: Item, _ badge: Text?, _ expansion: Binding<Bool>?, _ editing: Bool,
    _ inputs: _ViewInputs, _ key: PartKey
) -> Item? {
    let edits = source.trait(RowEditsKey.self)
    if editing, let delete = edits.delete, !source.trait(IsDeleteDisabledTraitKey.self) {
        return listAccessory(AnyView(Button(action: delete) {
            Image(systemName: "minus.circle.fill").foregroundStyle(Color.red)
        }), "delete", key, inputs)
    }
    if let expansion {
        return listAccessory(AnyView(Image(systemName: expansion.wrappedValue ? "chevron.down" : "chevron.right")
            .font(.footnote).foregroundStyle(Color.secondary)), "section indicator", key, inputs)
    }
    if editing, edits.move != nil, !source.trait(IsMoveDisabledTraitKey.self) {
        let icon = Image(systemName: "line.3.horizontal").font(.body).foregroundStyle(Color.secondary)
        if let handle = listAccessory(AnyView(icon), "move handle", key, inputs) {
            return onMain { listMoving(handle, key, inputs, edits: edits, handle: true) }
        }
    }
    guard let badge else { return nil }
    let prominence = inputs.environment.badgeProminence
    let font: Font = prominence == .decreased ? .footnote : .body
    let color: Color = prominence == .increased ? .accentColor : .secondary
    return listAccessory(AnyView(badge.font(font).foregroundStyle(color)), "badge", key, inputs)
}

private struct ListAccessoryKey: Hashable {
    let kind: String
    let row: PartKey
}

func listAccessory(_ view: AnyView, _ kind: String, _ row: PartKey, _ inputs: _ViewInputs) -> Item? {
    return listAccessories(view, kind, row, inputs).first
}

func listAccessories(_ view: AnyView, _ kind: String, _ row: PartKey, _ inputs: _ViewInputs) -> [Item] {
    let parent = inputs.node
    let key = ListAccessoryKey(kind: kind, row: row)
    let child = parent.child(at: key) ?? parent.child(key, AnyView.self)
    return child.remaking {
        child.environment = inputs.environment
        return make(view, "content", inputs.at(child)).items()
    }
}
