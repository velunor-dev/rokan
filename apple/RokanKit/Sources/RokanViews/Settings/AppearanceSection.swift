// Keep all ten-percent steps supported by the settings store. Narrow rows retain the adjustable slider.
// Unavailable user themes stay listed and disabled. Rust falls back to the built-in theme.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct ThemeItem: Hashable, Sendable {
    let name: String
    let title: String
    let enabled: Bool
    let group: String?
}

struct AppearanceSection: View {
    let rows: SettingsRows
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window

    static func themeItems(_ snapshot: SettingsSnapshot) -> (items: [ThemeItem], selected: String) {
        let items = snapshot.themes.map { option in
            ThemeItem(
                name: option.name,
                title: option.valid ? option.title : "\(option.title) · \(L("ui-theme-invalid"))",
                enabled: option.valid,
                group: option.group
            )
        }
        let selectable = items.contains { $0.name == snapshot.theme && $0.enabled }
        return (items, selectable ? snapshot.theme : items[0].name)
    }

    static func fontChoices(saved: String, families: [String]) -> [Choice<String>] {
        [Choice(value: "", title: L("ui-ui-font-system"), identifier: "settings-ui-font-system")]
            + Set(families.filter { !$0.hasPrefix(".") } + [saved].filter { !$0.isEmpty }).sorted().map {
                Choice(value: $0, title: $0, identifier: "settings-ui-font-\($0)")
            }
    }

    private var scaleHint: String {
        let keys = [ShortcutAction.zoomIn, .zoomOut, .zoomReset].compactMap { settings.shortcut($0).map(ShortcutsSection.keyLabel) }
        return ([L("ui-ui-scale-hint")] + (keys.isEmpty ? [] : [keys.joined(separator: " / ")])).joined(separator: " · ")
    }

    var body: some View {
        let theme = settings.theme
        let snapshot = settings.snapshot
        let (items, selected) = Self.themeItems(snapshot)
        let themeStatus = rows.status("theme")
        let densityStatus = rows.status("density")
        let layoutStatus = rows.status("layouts")
        let fontStatus = rows.status("interface-font")
        let motionStatus = rows.status("reduce-motion")
        let collapseStatus = rows.status("auto-collapse")
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            SettingsGroup(titleID: "ui-settings-interface") {
                SettingRow(titleID: "ui-theme", hintID: "ui-theme-hint", error: themeStatus.error) {
                    Dropdown(
                        titleID: "ui-theme", identifier: "theme",
                        choices: items.map { Choice(value: $0.name, title: $0.title, identifier: "theme-\($0.name)", enabled: $0.enabled, group: $0.group) },
                        selected: selected
                    ) { name in
                        themeStatus.run { try await settings.setTheme(name) }
                    }
                }
                if let message = snapshot.themesError {
                    Text(message)
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.statusWarn))
                        .padding(.horizontal, theme.spacing(3) + theme.spacing(0))
                        .padding(.vertical, theme.spacing(1) + theme.spacing(0))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(theme.color(.panel))
                        .accessibilityIdentifier("themes-error")
                }
                SettingRow(titleID: "ui-ui-scale", hint: scaleHint, error: rows.status("scale").error) {
                    ViewThatFits(in: .horizontal) {
                        SegControl(
                            labelID: "ui-ui-scale",
                            choices: stride(from: ScaleSlider.limits.min, through: ScaleSlider.limits.max, by: Int(ScaleSlider.limits.step)).map { scale in
                                let label = scale == 100 ? L("ui-welcome-scale-default", ["percent": "100%"]) : "\(scale)%"
                                return Choice(value: scale, title: label, identifier: "interface-scale-\(scale)")
                            },
                            selected: rows.status("scale").value(snapshot.uiScale), size: .compact
                        ) { scale in
                            rows.status("scale").run(pending: scale) { try await settings.setUiScale(scale) }
                        }
                        .fixedSize()
                        ScaleSlider(status: rows.status("scale"))
                    }
                }
                SettingRow(titleID: "ui-density", error: densityStatus.error) {
                    SegControl(
                        labelID: "ui-density",
                        choices: [
                            Choice(value: Density.compact, title: L("ui-density-compact"), identifier: "density-compact"),
                            Choice(value: Density.standard, title: L("ui-density-standard"), identifier: "density-standard"),
                        ],
                        selected: densityStatus.value(snapshot.density)
                    ) { density in
                        densityStatus.run(pending: density) { try await settings.setDensity(density) }
                    }
                }
                SettingRow(titleID: "ui-ui-font", error: fontStatus.error) {
                    Dropdown(
                        titleID: "ui-ui-font", identifier: "settings-ui-font",
                        choices: Self.fontChoices(saved: snapshot.uiFont, families: NSFontManager.shared.availableFontFamilies),
                        selected: snapshot.uiFont
                    ) { font in
                        fontStatus.run { try await settings.setUiFont(font) }
                    }
                }
                SettingRow(titleID: "ui-reduce-motion", hintID: "ui-reduce-motion-hint", error: motionStatus.error) {
                    SegControl(
                        labelID: "ui-reduce-motion",
                        choices: [
                            Choice(value: ReduceMotion.system, title: L("ui-reduce-motion-system"), identifier: "settings-reduce-motion-system"),
                            Choice(value: ReduceMotion.on, title: L("ui-reduce-motion-on"), identifier: "settings-reduce-motion-on"),
                            Choice(value: ReduceMotion.off, title: L("ui-reduce-motion-off"), identifier: "settings-reduce-motion-off"),
                        ],
                        selected: motionStatus.value(snapshot.reduceMotion)
                    ) { motion in
                        motionStatus.run(pending: motion) { try await settings.setReduceMotion(motion) }
                    }
                }
            }
            SettingsGroup(titleID: "ui-settings-layout") {
                SettingRow(titleID: "ui-settings-layout-panels", hintID: "ui-settings-layout-hint", error: layoutStatus.error) {
                    Button(L("ui-settings-layout-reset")) {
                        layoutStatus.run { try await window.resetLayouts(settings: settings) }
                    }
                    .accessibilityIdentifier("settings-layout-reset")
                }
                SettingRow(titleID: "ui-auto-collapse", hintID: "ui-auto-collapse-hint", error: collapseStatus.error) {
                    Toggle(L("ui-auto-collapse"), isOn: Binding(get: { collapseStatus.value(snapshot.autoCollapse) }, set: { on in
                        collapseStatus.run(pending: on) { try await settings.setAutoCollapse(on) }
                    }))
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .accessibilityIdentifier("settings-auto-collapse")
                }
            }
        }
    }
}

private struct ScaleSlider: View {
    static let limits = numberRange(setting: .uiScale)
    static let range = Double(limits.min)...Double(limits.max)
    static let step = Double(limits.step)

    let status: PickStatus
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @State private var draft: Double?
    @State private var dragging = false

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let width = CGFloat(metrics.scaleSliderWidth)
        let thumb = theme.spacing(3)
        let track = CGFloat(metrics.accentLine)
        let label = CGFloat(metrics.caption)
        let value = draft ?? Double(settings.snapshot.uiScale)
        let steps = Array(stride(from: Self.range.lowerBound, through: Self.range.upperBound, by: Self.step))
        let x = { (value: Double) in width * (value - Self.range.lowerBound) / (Self.range.upperBound - Self.range.lowerBound) }
        ZStack(alignment: .topLeading) {
            Capsule()
                .fill(theme.color(.track))
                .frame(width: width, height: track)
                .offset(y: (thumb - track) / 2)
            Capsule()
                .fill(theme.color(.buttonPrimary))
                .frame(width: x(value), height: track)
                .offset(y: (thumb - track) / 2)
            ForEach(steps, id: \.self) { step in
                Rectangle()
                    .fill(theme.color(.textTertiary))
                    .frame(width: CGFloat(metrics.separator) / displayScale, height: theme.spacing(2))
                    .offset(x: x(step), y: (thumb - theme.spacing(2)) / 2)
                Text(verbatim: Int(step).formatted(.number.locale(Labels.shared.locale)))
                    .font(.system(size: label, design: .monospaced))
                    .foregroundStyle(theme.color(step == value ? .textEmphasis : .textTertiary))
                    .fixedSize()
                    .position(x: x(step), y: thumb + theme.spacing(1) + label / 2)
            }
            Circle()
                .fill(theme.color(.textEmphasis))
                .frame(width: thumb, height: thumb)
                .offset(x: x(value) - thumb / 2)
        }
        .frame(width: width, height: thumb + theme.spacing(1) + label + theme.spacing(0), alignment: .topLeading)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { drag in
                    dragging = true
                    draft = Self.snap(Self.range.lowerBound + drag.location.x / width * (Self.range.upperBound - Self.range.lowerBound))
                }
                .onEnded { _ in
                    dragging = false
                    if let draft { save(draft) }
                }
        )
        .focusable(interactions: .activate)
        .onMoveCommand { direction in
            switch direction {
            case .right, .up: save(Self.snap(value + Self.step))
            case .left, .down: save(Self.snap(value - Self.step))
            @unknown default: break
            }
        }
        .accessibilityRepresentation {
            Slider(value: Binding(get: { value }, set: { save(Self.snap($0)) }), in: Self.range, step: Self.step) {
                Text(L("ui-ui-scale"))
            }
        }
        .accessibilityIdentifier("interface-scale")
    }

    static func snap(_ value: Double) -> Double {
        min(max((value / step).rounded() * step, range.lowerBound), range.upperBound)
    }

    private func save(_ value: Double) {
        draft = value
        status.run {
            defer { if !dragging, draft == value { draft = nil } }
            try await settings.setUiScale(UInt32(value))
        }
    }
}
