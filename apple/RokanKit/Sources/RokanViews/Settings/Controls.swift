// Window-scoped settings rows and controls. Coalesce stepper presses from the pending value while a write
// runs. Serialize saves and return to the store's refreshed value once caught up because Rust may clamp it.
// Use a native stepper as the accessibility representation. An adjustable action alone lacks the role needed
// to expose the value and controls.
import RokanCore
import RokanKit
import SwiftUI

enum TabMark { case busy, alert }

struct Choice<Value: Hashable>: Hashable {
    let value: Value
    let title: String
    let identifier: String
    var enabled = true
    var code: String?
    var dot: DotStyle?
    var detail: String?
    var spoken: String?
    var icon: Icon?
    var leadingIcon: Icon?
    var leadingImage: NSImage?
    var actionIcon: Icon?
    var badge: Int?
    var font: NSFont?
    var help: String?
    var mark: TabMark?
}

@MainActor @Observable final class SettingsRows {
    var writingPinList = false
    @ObservationIgnored private var statuses: [String: PickStatus] = [:]
    @ObservationIgnored private var steppers: [String: StepperModel] = [:]

    func status(_ row: String) -> PickStatus {
        if let status = statuses[row] { return status }
        let status = PickStatus()
        statuses[row] = status
        return status
    }

    func clearErrors(_ prefix: String) {
        for (row, status) in statuses where row.hasPrefix(prefix) { status.clear() }
    }

    func stepper(_ row: String) -> StepperModel {
        if let stepper = steppers[row] { return stepper }
        let stepper = StepperModel()
        steppers[row] = stepper
        return stepper
    }
}

struct SettingsGroup<Content: View>: View {
    let titleID: String
    var hint: String?
    @ViewBuilder let content: Content
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let theme = settings.theme
        let line = CGFloat(theme.metrics.separator) / displayScale
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel))
        VStack(alignment: .leading, spacing: line) {
            HStack(alignment: .firstTextBaseline) {
                Text(L(titleID))
                if let hint {
                    Spacer()
                    Text(hint).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                }
            }
                .groupLabel(theme)
                .padding(.horizontal, theme.spacing(3))
                .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h32), alignment: .leading)
                .background(theme.color(.panel))
                .accessibilityAddTraits(.isHeader)
            content
        }
        .background(theme.color(.separator))
        .clipShape(shape)
        .overlay(shape.strokeBorder(theme.color(.separator), lineWidth: line))
        .id(titleID)
    }
}

struct SettingRow<Control: View>: View {
    let title: String
    let hint: String?
    private var warning = false
    let error: String?
    var anchor: String?
    let control: Control
    @Environment(SettingsStore.self) private var settings

    init(titleID: String, labelID: String? = nil, hintID: String? = nil, warning: Bool = false, error: String?, @ViewBuilder control: () -> Control) {
        self.init(title: L(labelID ?? titleID), hint: hintID.map { L($0) }, error: error, control: control)
        self.warning = warning
        anchor = titleID
    }

    init(titleID: String, hint: String?, error: String?, @ViewBuilder control: () -> Control) {
        self.init(title: L(titleID), hint: hint, error: error, control: control)
        anchor = titleID
    }

    init(title: String, hint: String?, error: String?, @ViewBuilder control: () -> Control) {
        self.title = title
        self.hint = hint
        self.error = error
        self.control = control()
    }

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(4)) {
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                Text(title)
                    .font(Font(theme.font(.body)).weight(.medium))
                    .foregroundStyle(theme.color(.textEmphasis))
                if let hint {
                    HStack(spacing: theme.spacing(1)) {
                        if warning { Image(icon: .warning).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true) }
                        Text(hint)
                    }
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(warning ? .statusWarn : .textTertiary))
                }
                if let error {
                    ErrorText(text: error, role: .small)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            control
                .buttonStyle(RokanButtonStyle(kind: .secondary))
        }
        .padding(.horizontal, theme.spacing(3))
        .padding(.vertical, theme.spacing(hint == nil && error == nil ? 0 : 1))
        .frame(minHeight: CGFloat(hint == nil && error == nil ? theme.metrics.h40 : theme.metrics.h56))
        .background(theme.color(.panel))
        .id(anchor)
    }
}

@MainActor @Observable final class StepperModel {
    let status = PickStatus()
    private(set) var pending: UInt32?
    @ObservationIgnored private var saving = false

    func press(
        up: Bool, saved: UInt32, setting: NumberSetting,
        save: @escaping @MainActor (UInt32) async throws -> Void
    ) {
        guard let value = stepNumber(setting: setting, value: pending ?? saved, up: up) else { return }
        pending = value
        if !saving { write(save) }
    }

    private func write(_ save: @escaping @MainActor (UInt32) async throws -> Void) {
        guard let value = pending else { return }
        saving = true
        let pick = status.start()
        Task {
            var failure: String?
            do {
                try await save(value)
            } catch {
                failure = error.message
            }
            saving = false
            if pending != value {
                write(save)
                return
            }
            pending = nil
            status.finish(pick, error: failure)
        }
    }
}

struct NumberStepper: View {
    let titleID: String
    let identifier: String
    let model: StepperModel
    let saved: UInt32
    let setting: NumberSetting
    var suffix = ""
    let save: @MainActor (UInt32) async throws -> Void
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let theme = settings.theme
        let side = CGFloat(theme.metrics.h32)
        let range = numberRange(setting: setting)
        let value = model.pending ?? saved
        let text = value.formatted(.number.locale(Labels.shared.locale)) + suffix
        HStack(spacing: 0) {
            button(.minus, side: side, enabled: value > range.min) { press(up: false) }
            Text(text)
                .font(Font(theme.font(.body))).numeric()
                .foregroundStyle(theme.color(.textEmphasis))
                .padding(.horizontal, theme.spacing(1))
            button(.plus, side: side, enabled: value < range.max) { press(up: true) }
        }
        .frame(height: side)
        .overlay(
            RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
                .strokeBorder(theme.color(.separator), lineWidth: CGFloat(theme.metrics.separator) / displayScale)
        )
        .focusable(interactions: .activate)
        .onMoveCommand { direction in
            switch direction {
            case .up, .right: press(up: true)
            case .down, .left: press(up: false)
            @unknown default: break
            }
        }
        .accessibilityRepresentation {
            Stepper(L(titleID), onIncrement: { press(up: true) }, onDecrement: { press(up: false) })
                .accessibilityValue(text)
        }
        .accessibilityIdentifier(identifier)
    }

    private func button(_ symbol: Icon, side: CGFloat, enabled: Bool, action: @escaping @MainActor () -> Void) -> some View {
        let theme = settings.theme
        return Button(action: action) {
            Image(icon: symbol).glyph(CGFloat(theme.metrics.iconSmall))
                .frame(width: side, height: side)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(theme.color(enabled ? .text : .textTertiary))
        .disabled(!enabled)
    }

    private func press(up: Bool) {
        model.press(up: up, saved: saved, setting: setting, save: save)
    }
}
