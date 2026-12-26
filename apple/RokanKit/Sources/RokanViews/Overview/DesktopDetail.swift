// The desktop of the selected Windows host in its inspector. Who is signed in and the monitors come with the picture of
// the card, so they are missing while the card is out of sight. What is allowed there is asked from the agent.
//
// The core reads and changes the settings of the host that is named to it, so none is named behind a hidden window or the
// lock. A setting without an answer yet has no switch, which would look and be read out as off. One that the user of the
// host has stopped has a button to allow it again instead. An error of a change stands below them, or in a toast once the
// settings have left the screen, as soon as the window can be seen.
import RokanCore
import RokanKit
import SwiftUI

struct DesktopDetail: View {
    let host: String
    let card: DesktopCard?
    let settable: Bool
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @State private var owner = UUID().uuidString

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            if let picture = card?.picture { HostInspector.lines(theme, desktopLines(picture: picture), identifier: "host-detail-desktop") }
            if settable {
                let current = app.desktops.settings(host)
                let saving = current?.saving == true
                DesktopSetting(
                    title: L("desktop-preview-setting"), identifier: "host-detail-preview",
                    access: current?.preview.map { DesktopAccess(allowed: $0, stoppedAt: nil) }, saving: saving
                ) { app.desktops.allowPreview(host, on: $0) }
                DesktopSetting(
                    title: L("desktop-ai-setting"), note: L("desktop-ai-note"), identifier: "host-detail-ai",
                    access: current?.access, saving: saving
                ) { app.desktops.allowAi(host, on: $0) }
                .padding(.top, theme.spacing(1))
                if let error = current?.error {
                    ErrorText(text: error, role: .small)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("host-detail-desktop-error")
                }
            }
        }
        .padding(theme.spacing(3))
        .onChange(of: window.visible && !app.lock.locked ? host : nil, initial: true) { _, host in
            app.desktops.showSettings(host, by: owner)
        }
        .onDisappear { app.desktops.showSettings(nil, by: owner) }
    }
}

private struct DesktopSetting: View {
    let title: String
    var note: String?
    let identifier: String
    let access: DesktopAccess?
    let saving: Bool
    let allow: @MainActor (Bool) -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let stopped = access?.stoppedAt
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(spacing: theme.spacing(2)) {
                Text(title).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textTertiary))
                    .accessibilityHidden(access != nil && stopped == nil)
                Spacer(minLength: 0)
                if stopped != nil {
                    Button(L("desktop-ai-allow")) { allow(true) }
                        .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                        .disabled(saving)
                        .accessibilityIdentifier(identifier + "-again")
                } else if let access {
                    Toggle(title, isOn: Binding(get: { access.allowed }, set: allow))
                        .toggleStyle(RokanToggle())
                        .disabled(saving)
                        .accessibilityIdentifier(identifier)
                }
            }
            .frame(minHeight: theme.spacing(3))
            if let note = stopped.map({ desktopStopped(at: $0) }) ?? note {
                Text(verbatim: note)
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textTertiary))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier(identifier + "-note")
            }
        }
    }
}

struct DesktopFailures: ViewModifier {
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window

    func body(content: Content) -> some View {
        content.onChange(of: window.visible ? app.desktops.changes : nil, initial: true) { _, changes in
            guard changes != nil, let failure = app.desktops.takeFailure() else { return }
            window.toasts.show(failure, failed: true)
        }
    }
}
