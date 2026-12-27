// Pin rows follow snapshot order. Add reads the full catalog and reuses the host menu's route validation.
// List edits share a window-owned write guard. Moves resolve the adjacent destination at dispatch.
// Metric switches share a write guard across category changes because each edit replaces the ordered list.
// The preview stands for the system menu bar, so its text, height and inset do not follow the interface scale.
import RokanCore
import RokanKit
import SwiftUI

struct MenuBarSection: View {
    let rows: SettingsRows
    @Environment(PinsStore.self) private var pins
    @Environment(HostsStore.self) private var hosts
    @Environment(ForwardsStore.self) private var forwards
    @Environment(AppModel.self) private var model
    @Environment(SettingsStore.self) private var settings
    @State private var candidates: [Choice<String>] = []
    @State private var catalogError: String?

    private struct CatalogInput: Equatable {
        let revision: UInt64
        let pins: PinsSnapshot
    }

    @State private var preview: [PinMetric]?
    @Environment(\.displayScale) private var displayScale

    private var order: [PinMetric] { rows.status("pin-order").value(pins.snapshot.metricOrder) }
    private var atLimit: Bool { pins.snapshot.rows.count >= pins.snapshot.limit }
    private var writingMetrics: Bool { rows.status("pin-order").isWriting || order.contains { rows.status("pin-\($0)").isWriting } }

    var body: some View {
        if !model.lock.locked && !model.lockedNow {
            let enabled = (preview ?? order).filter { rows.status("pin-\($0)").value(pins.snapshot.metrics.contains($0)) }
            VStack(spacing: settings.theme.spacing(4)) {
                SettingsGroup(titleID: "ui-pin-servers", hint: "\(pins.snapshot.rows.count) / \(pins.snapshot.limit)") {
                    ForEach(Array(pins.snapshot.rows.enumerated()), id: \.element.connection) { index, row in
                        pinRow(row, index: index)
                    }
                    addRow
                }
                .disabled(rows.writingPinList)
                SettingsGroup(titleID: "ui-settings-appearance", hint: L("ui-pin-metrics-hint")) {
                    SettingRow(titleID: "ui-pin-preview", hintID: "ui-pin-preview-hint", error: nil) {
                        PinPreview(
                            hosts: pins.snapshot.rows.prefix(2), metrics: enabled, style: rows.status("pin-style").value(pins.snapshot.style),
                            showNames: rows.status("pin-show-names").value(pins.snapshot.showNames)
                        )
                    }
                    styleRow
                    metricList(enabled)
                    toggle("show-names", titleID: "ui-pin-show-names", on: pins.snapshot.showNames) { on in
                        write("show-names", pending: on) { await pins.setShowNames(on) }
                    }
                    toggle("hide-when-locked", titleID: "ui-pin-hide-when-locked", on: pins.snapshot.hideWhenLocked) { on in
                        write("hide-when-locked", pending: on) { await pins.setHideWhenLocked(on) }
                    }
                    toggle("hide-default", titleID: "ui-pin-hide-default", on: pins.snapshot.hideDefault) { on in
                        write("hide-default", pending: on) { await pins.setHideDefault(on) }
                    }
                }
            }
            .task(id: CatalogInput(revision: hosts.snapshot.revision, pins: pins.snapshot)) { await loadCandidates() }
        }
    }

    private func pinRow(_ row: PinRow, index: Int) -> some View {
        let id = row.connection
        let key = "row-\(id)"
        return SettingRow(title: row.name, hint: L(row.state.titleID), error: rows.status("pin-\(key)").error) {
            if index > 0 {
                IconButton(icon: .caretUp, boxed: true, labelID: "ui-move-up", identifier: "settings-pin-up-\(id)") {
                    move(id, by: -1)
                }
                .rokanTooltip(L("ui-move-up"))
            } else {
                Color.clear.frame(width: CGFloat(settings.theme.metrics.h24), height: 1)
            }
            if index + 1 < pins.snapshot.rows.count {
                IconButton(icon: .caretDown, boxed: true, labelID: "ui-move-down", identifier: "settings-pin-down-\(id)") {
                    move(id, by: 1)
                }
                .rokanTooltip(L("ui-move-down"))
            } else {
                Color.clear.frame(width: CGFloat(settings.theme.metrics.h24), height: 1)
            }
            IconButton(boxed: true, labelID: "ui-pin-unpin", identifier: "settings-pin-unpin-\(id)") {
                write(key, editsList: true) { await pins.unpin(id) }
            }
            .rokanTooltip(L("ui-pin-unpin"))
        }
    }

    private func move(_ id: String, by offset: Int) {
        write("row-\(id)", editsList: true) {
            let current = pins.snapshot.rows
            guard let index = current.firstIndex(where: { $0.connection == id }),
                  current.indices.contains(index + offset) else { return .success(()) }
            return await pins.move(id, to: UInt32(index + offset))
        }
    }

    private var addRow: some View {
        SettingRow(titleID: "ui-pin-add", hintID: atLimit ? "ui-pin-limit-hint" : nil,
                   error: rows.status("pin-add").error ?? catalogError) {
            Dropdown(titleID: "ui-pin-add", identifier: "settings-pin-add", choices: candidates,
                     selected: L("ui-pin-add-placeholder"), canOpen: { !model.lockedNow }) { id in
                write("add", editsList: true) { await pins.pin(id) }
            }
            .disabled(atLimit || candidates.isEmpty)
            .id(atLimit || rows.writingPinList)
        }
    }

    private func loadCandidates() async {
        guard !model.lockedNow else { return }
        if atLimit {
            candidates = []
            catalogError = nil
            return
        }
        let generation = model.lockGeneration
        let result = await forwards.hostChoices()
        guard !Task.isCancelled, generation == model.lockGeneration, !model.lockedNow else { return }
        let pinned = Set(pins.snapshot.rows.map(\.connection))
        catalogError = result.message
        candidates = ((try? result.get()) ?? []).compactMap { host in
            guard !pinned.contains(host.id), hosts.menu(ids: [host.id]).contains(where: {
                $0.action == .pinToMenuBar && $0.enabled
            }) else { return nil }
            return Choice(value: host.id, title: host.name, identifier: "settings-pin-choice-\(host.id)")
        }
    }

    private var styleRow: some View {
        SettingRow(titleID: "ui-pin-style", error: rows.status("pin-style").error) {
            SegControl(labelID: "ui-pin-style", choices: [PinStyle.bars, .rings, .number].map { style in
                let title = switch style {
                case .bars: L("ui-pin-bars")
                case .rings: L("ui-pin-rings")
                case .number: L("ui-pin-number")
                }
                return Choice(value: style, title: title, identifier: "settings-pin-\(style)")
            }, selected: rows.status("pin-style").value(pins.snapshot.style)) { style in
                write("style", pending: style) { await pins.setStyle(style) }
            }
        }
    }

    private func metricList(_ enabled: [PinMetric]) -> some View {
        let theme = settings.theme
        let line = CGFloat(theme.metrics.separator) / displayScale
        return VStack(spacing: line) {
            DragRows(items: order, id: \.self, enabled: !writingMetrics, preview: { from, to in
                preview = from == to ? nil : moved(from, to: to)
            }, move: reorder) { index, metric in
                metricRow(metric, index: index, enabled: enabled)
                    .background(theme.color(.panel))
                    .id(metric.titleID)
            }
        }
    }

    private func moved(_ index: Int, to target: Int) -> [PinMetric] {
        var next = order
        let metric = next.remove(at: index)
        next.insert(metric, at: target)
        return next
    }

    private func reorder(_ index: Int, to target: Int) {
        guard !writingMetrics, order.indices.contains(target), index != target else { return }
        let next = moved(index, to: target)
        write("order", pending: next) { await pins.setMetricOrder(next) }
    }

    private func metricRow(_ metric: PinMetric, index: Int, enabled: [PinMetric]) -> some View {
        let theme = settings.theme
        let key = String(describing: metric)
        let status = rows.status("pin-\(key)")
        let on = enabled.contains(metric)
        let last = enabled == [metric]
        let title = L(metric.titleID)
        return HStack(spacing: theme.spacing(2)) {
            DragGrip()
                .frame(width: theme.spacing(3), height: CGFloat(theme.metrics.h32))
                .focusable()
                .modifier(MovableHeading())
                .accessibilityLabel(L("ui-pin-position", ["name": title, "n": String(index + 1)]))
                .accessibilityIdentifier("settings-pin-grip-\(key)")
            Text(title)
                .font(Font(theme.font(.body)).weight(.medium))
                .foregroundStyle(theme.color(on ? .textEmphasis : .textTertiary))
            if let error = status.error ?? (index == 0 ? rows.status("pin-order").error : nil) {
                ErrorText(text: error, role: .small)
            }
            Spacer()
            Toggle(title, isOn: Binding(get: { on }, set: { value in
                guard !writingMetrics, value != on, !last else { return }
                let next = order.filter { $0 == metric ? value : enabled.contains($0) }
                write(key, pending: value) { await pins.setMetrics(next) }
            }))
            .toggleStyle(RokanToggle())
            .labelsHidden()
            .disabled(writingMetrics || last)
            .accessibilityIdentifier("settings-pin-\(key)")
            .rokanTooltip(last ? L("ui-pin-minimum") : "")
        }
        .padding(.horizontal, theme.spacing(3))
        .frame(minHeight: CGFloat(theme.metrics.h40))
    }

    private func toggle(_ key: String, titleID: String, hintID: String? = nil, on: Bool, set: @escaping @MainActor (Bool) -> Void) -> some View {
        SettingRow(titleID: titleID, hintID: hintID, error: rows.status("pin-\(key)").error) {
            Toggle(L(titleID), isOn: Binding(get: { rows.status("pin-\(key)").value(on) }, set: { set($0) }))
                .toggleStyle(RokanToggle())
                .labelsHidden()
                .accessibilityIdentifier("settings-pin-\(key)")
        }
    }

    private func write(_ key: String, pending: Any? = nil, editsList: Bool = false, save: @escaping @MainActor () async -> Result<Void, StoreError>) {
        guard !model.lockedNow else { return }
        if editsList {
            guard !rows.writingPinList else { return }
            rows.writingPinList = true
        }
        let status = rows.status("pin-\(key)")
        let generation = model.lockGeneration
        status.run(pending: pending) {
            defer { if editsList { rows.writingPinList = false } }
            guard generation == model.lockGeneration, !model.lockedNow else { return }
            try await save().get()
        }
    }
}

private struct PinPreview: View {
    let hosts: ArraySlice<PinRow>
    let metrics: [PinMetric]
    let style: PinStyle
    let showNames: Bool
    private static let text: CGFloat = 12
    private static let height: CGFloat = 24
    private static let inset: CGFloat = 8
    @Environment(MonitorStore.self) private var monitor
    @Environment(SettingsStore.self) private var settings
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let theme = settings.theme
        let icon = PinIcon(alert: theme.nsColor(.statusAlert))
        let appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)!
        let images = previews(icon, appearance)
        let first = images[0].image
        return HStack(spacing: theme.spacing(4)) {
            HStack(spacing: 12) {
                if hosts.isEmpty { Text(L("ui-pin-example")).foregroundStyle(theme.color(.textSecondary)) }
                ForEach(images.indices, id: \.self) { index in
                    HStack(spacing: 4) {
                        Image(nsImage: images[index].image).accessibilityLabel(images[index].label)
                        if showNames { Text(verbatim: PinIcon.shortName(images[index].name)).accessibilityHidden(true) }
                    }
                }
                Text(Date.now, format: .dateTime.hour().minute()).numeric()
            }
            .lineLimit(1).font(.system(size: Self.text))
            .padding(.horizontal, Self.inset).frame(minHeight: Self.height)
            .background(theme.color(.panelRaised), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
            Image(nsImage: first).resizable().frame(width: first.size.width * 3, height: first.size.height * 3)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                Text(L("ui-pin-zoom"))
                Text(description)
            }
            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
        }
        .fixedSize()
        .padding(.vertical, theme.spacing(1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("settings-pin-preview")
    }

    private var description: String {
        if style == .number { return L(metrics[0].titleID) }
        let direction = L(style == .bars ? "ui-pin-left-right" : "ui-pin-outer-inner")
        return ([direction] + metrics.map { L($0.titleID) }).joined(separator: " · ")
    }

    private func previews(_ icon: PinIcon, _ appearance: NSAppearance) -> [(name: String, image: NSImage, label: String)] {
        let displayed = metrics.prefix(style == .number ? 1 : metrics.count)
        func preview(_ name: String, _ state: PinState, _ samples: [PinIcon.Sample]) -> (String, NSImage, String) {
            let image = icon.render(state: state, samples: samples, style: style, appearance: appearance)
            return (name, image, PinIcon.label(name: name, state: state, samples: samples))
        }
        if !hosts.isEmpty {
            return hosts.map { row in
                let usage = monitor.reading(row.connection).usage
                return preview(row.name, row.state, displayed.map { PinIcon.Sample(metric: $0, state: row.state, usage: usage) })
            }
        }
        return ["prod-web", "prod-db"].enumerated().map { index, name in
            let samples = displayed.map { metric in
                var sample = PinIcon.Sample(metric: metric, state: .live, usage: nil)
                sample.value = switch metric {
                case .cpu: index == 0 ? 240 : 510
                case .memory: index == 0 ? 650 : 840
                case .disk: index == 0 ? 480 : 320
                }
                return sample
            }
            return preview(name, .live, samples)
        }
    }
}
