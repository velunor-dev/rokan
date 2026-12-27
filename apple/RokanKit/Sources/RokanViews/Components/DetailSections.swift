// Reorderable detail sections. Hidden sections retain their positions. Serialize edits with dock changes
// through WindowState.editLayout.
import RokanCore
import RokanKit
import SwiftUI

struct DetailGroup<Trailing: View, Content: View>: View {
    let title: String
    var meta: String?
    var monitor = true
    var expansionRows: Int?
    @ViewBuilder let trailing: () -> Trailing
    @ViewBuilder let content: Content
    @State private var expanded = true

    var body: some View {
        PanelShell(title: title, meta: meta, monitor: monitor, embedded: !monitor, expanded: $expanded, expansionRows: expansionRows, trailing: trailing) {
            content
        }
    }
}

extension DetailGroup where Trailing == EmptyView {
    init(title: String, meta: String? = nil, monitor: Bool = true, expansionRows: Int? = nil, @ViewBuilder content: () -> Content) {
        self.init(title: title, meta: meta, monitor: monitor, expansionRows: expansionRows, trailing: { EmptyView() }, content: content)
    }
}

struct DetailOrder {
    let ids: [String]
    var closed: Set<String> = []
    var roles: [String: DragRole] = [:]

    func slots(_ rows: [DetailSection]) -> DragSlots {
        var slots = DragSlots()
        for (index, row) in rows.enumerated() { slots.roles[index] = roles[row.id] }
        return slots
    }

    var defaults: [DetailSection] {
        ids.map { DetailSection(id: $0, collapsed: closed.contains($0)) }
    }
}

extension EnvironmentValues {
    @Entry var lastOpenDetail = false
    @Entry var lineInset: CGFloat = 0
}

struct DetailSections<Content: View, Footer: View>: View {
    let page: String
    let order: DetailOrder
    let hidden: Set<String>
    let enabled: Bool
    let reorder: ((String, String) -> Void)?
    let footer: Footer
    let section: (String, Binding<Bool>) -> Content
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window

    init(
        page: String, order: DetailOrder, hidden: Set<String> = [], enabled: Bool = true, reorder: ((String, String) -> Void)? = nil,
        @ViewBuilder footer: () -> Footer = { EmptyView() }, @ViewBuilder section: @escaping (String, Binding<Bool>) -> Content
    ) {
        self.page = page
        self.order = order
        self.hidden = hidden
        self.enabled = enabled
        self.reorder = reorder
        self.footer = footer()
        self.section = section
    }

    var body: some View {
        let saved = detailSections(stored: settings.layout(page: page)?.sections ?? [], defaults: order.defaults)
        let ordered = reorder == nil ? saved : order.ids.compactMap { id in saved.first { $0.id == id } }
        let rows = ordered.filter { !hidden.contains($0.id) }
        let last = rows.last { !$0.collapsed }?.id
        GeometryReader { bounds in
            ScrollView {
                VStack(spacing: 0) {
                    DragRows(items: rows, id: \.id, enabled: enabled, slots: order.slots(rows), move: { from, to in
                        let id = rows[from].id
                        let target = rows[to].id
                        if let reorder { reorder(id, target) }
                        else { edit(.moveDetail(defaults: order.defaults, hidden: Array(hidden), id: id, target: target)) }
                    }) { _, row in
                        VStack(spacing: 0) {
                            section(row.id, binding(row))
                            if reorder == nil && row.id == last { Spacer(minLength: 0) }
                        }
                        .environment(\.lastOpenDetail, row.id == last && reorder != nil)
                        .background(settings.theme.color(.panel))
                    }
                    footer
                }
                .frame(minHeight: bounds.size.height, alignment: .top)
                .overlayScrollers(fade: .panel)
            }
        }
    }

    private func binding(_ row: DetailSection) -> Binding<Bool> {
        Binding { !row.collapsed } set: { open in
            edit(.collapseDetail(defaults: order.defaults, id: row.id, on: !open))
        }
    }

    private func edit(_ change: LayoutEdit) {
        Task {
            await window.editLayout(page: page, panels: [], settings: settings, change)
        }
    }
}
