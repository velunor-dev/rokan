// Ordered authentication methods and jump hosts. Auth drafts use positions, while jump rows must keep their
// host IDs across moves. Include position in the spoken label because a group's value is not read out.
import RokanKit
import SwiftUI

struct OrderedList<ID: Hashable, Row: View>: View {
    let identifier: String
    let ids: [ID]
    let name: (Int) -> String
    var count: Int { ids.count }
    let move: @MainActor (Int, Bool) -> Void
    let remove: @MainActor (Int) -> Void
    @ViewBuilder let row: (Int) -> Row
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let theme = settings.theme
        let line = CGFloat(theme.metrics.separator) / displayScale
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel))
        VStack(spacing: 0) {
            ForEach(Array(ids.enumerated()), id: \.element) { index, _ in
                let title = name(index)
                if index > 0 { Rectangle().fill(theme.color(.hairline)).frame(height: line) }
                HStack(spacing: theme.spacing(2)) {
                    Text("\(index + 1)")
                        .font(Font(theme.font(.mono)))
                        .foregroundStyle(theme.color(.textTertiary))
                        .accessibilityHidden(true)
                    row(index).frame(maxWidth: .infinity, alignment: .leading)
                    HStack(spacing: theme.spacing(1)) {
                        if count > 1 {
                            IconButton(
                                icon: .caretUp, labelID: "ui-move-up", label: L("ui-move-up-named", ["name": title]),
                                identifier: "\(identifier)-\(index)-up"
                            ) {
                                move(index, true)
                            }
                            .disabled(index == 0)
                            .rokanTooltip(L("ui-move-up"))
                            IconButton(
                                icon: .caretDown, labelID: "ui-move-down", label: L("ui-move-down-named", ["name": title]),
                                identifier: "\(identifier)-\(index)-down"
                            ) {
                                move(index, false)
                            }
                            .disabled(index == count - 1)
                            .rokanTooltip(L("ui-move-down"))
                        }
                        IconButton(
                            icon: .x, color: .textSecondary, boxed: true, labelID: "ui-remove", label: L("ui-remove-named", ["name": title]),
                            identifier: "\(identifier)-\(index)-remove"
                        ) {
                            remove(index)
                        }
                        .rokanTooltip(L("ui-remove"))
                    }
                }
                .padding(.leading, theme.spacing(2) + theme.spacing(0))
                .padding(.trailing, theme.spacing(1))
                .padding(.vertical, theme.spacing(1))
                .frame(minHeight: CGFloat(theme.metrics.h36))
                .accessibilityElement(children: .contain)
                .accessibilityLabel("\(title), \(L("ui-list-position", ["index": "\(index + 1)", "count": "\(count)"]))")
                .accessibilityIdentifier("\(identifier)-\(index)")
            }
        }
        .background(shape.fill(theme.color(.panel)))
        .overlay(shape.strokeBorder(theme.color(.separator), lineWidth: line))
    }
}

extension Array {
    func moved(at index: Int, up: Bool) -> [Element] {
        let target = up ? index - 1 : index + 1
        guard indices.contains(index), indices.contains(target) else { return self }
        var items = self
        items.swapAt(index, target)
        return items
    }
}
