// The one message at the bottom of the main window, for an action nothing else confirms. A new message replaces the one
// on screen. Copying reports itself: the app's SystemPasteboard and the terminal call `copied` with whether the text was
// written, so no caller asks for it. Only a control that shows its own check mark takes the report instead, through
// `CopyMark`; a menu or a shortcut has none, and a copy that finishes later (a value read from the vault) has left that
// scope, so both get the message. The message never says what was copied. Text a remote program copies goes through a
// SystemPasteboard that reports nowhere and stays quiet.
//
// Sheets are windows of their own, so the message is a child panel of the topmost one, covering the main window's
// content. Its hosting view does not size it: with long text that would grow the panel past the window's bottom edge.
// The panel ignores the mouse and cannot become key, so it takes neither clicks nor focus. It gets no mouse events
// either: while a message shows, `beat` checks the pointer, the topmost sheet and the window's frame. The time left is
// measured, not counted in beats, so sleep and a busy main thread do not prolong a message.
// The panel is created for a message and goes with it. The main window is not key under a sheet and a new panel is not
// yet visible to MotionPolicy, so the motion follows the app being active.
import AppKit
import Observation
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable public final class Toasts {
    private static var caught: Bool?
    private static let beat = 0.1
    private(set) var text: String?
    private(set) var failed = false
    @ObservationIgnored var clock: any RokanKit.Clock = SystemClock()
    @ObservationIgnored var now: () -> ContinuousClock.Instant = { .now }
    @ObservationIgnored var bubble = CGRect.zero
    @ObservationIgnored lazy var pointed: () -> Bool = { [weak self] in
        guard let self, let panel else { return false }
        let point = panel.mouseLocationOutsideOfEventStream
        return bubble.contains(CGPoint(x: point.x, y: panel.frame.height - point.y))
    }
    @ObservationIgnored public private(set) var panel: NSPanel?
    @ObservationIgnored private weak var window: NSWindow?
    @ObservationIgnored private var settings: SettingsStore?
    @ObservationIgnored private var life: Task<Void, Never>?

    fileprivate static func copies(_ action: () -> Void) -> Bool {
        caught = false
        defer { caught = nil }
        action()
        return caught == true
    }

    public func attach(to window: NSWindow, settings: SettingsStore) {
        self.window = window
        self.settings = settings
    }

    public func copied(_ written: Bool) {
        if !written {
            show(L("ui-cloud-copy-failed"), failed: true)
        } else if Self.caught != nil {
            Self.caught = true
        } else {
            show(L("ui-ai-copied"))
        }
    }

    public func clear() {
        life?.cancel()
        text = nil
        close()
    }

    public func show(_ message: String, failed: Bool = false) {
        guard let settings else { return }
        life?.cancel()
        (text, self.failed) = (message, failed)
        place()
        guard text != nil else { return }
        AccessibilityNotification.Announcement(message).post()
        life = Task { [weak self, clock] in
            var left = Duration.seconds(toastSeconds(text: message))
            var last = self?.now() ?? .now
            while left > .zero {
                try? await clock.sleep(for: .seconds(Self.beat))
                guard !Task.isCancelled, let self else { return }
                let now = now()
                left = pointed() ? max(left, .seconds(settings.theme.motion.toastLinger)) : left - (now - last)
                last = now
                place()
            }
            self?.text = nil
            try? await clock.sleep(for: .seconds(settings.theme.motion.disappear))
            if !Task.isCancelled { self?.close() }
        }
    }

    private func place() {
        guard let window, let settings, window.isVisible, !window.isMiniaturized else { return clear() }
        let panel = panel ?? ToastPanel(toasts: self, settings: settings)
        self.panel = panel
        let frame = window.contentRect(forFrameRect: window.frame)
        if panel.frame != frame { panel.setFrame(frame, display: true) }
        let top = window.topmostSheet
        guard panel.parent !== top else { return }
        panel.parent?.removeChildWindow(panel)
        top.addChildWindow(panel, ordered: .above)
    }

    private func close() {
        guard let panel else { return }
        panel.parent?.removeChildWindow(panel)
        panel.orderOut(nil)
        self.panel = nil
    }
}

@MainActor @Observable final class CopyMark {
    private(set) var id: String?
    @ObservationIgnored private var count = 0

    func run(_ id: String, clock: any RokanKit.Clock, _ action: () -> Void) {
        guard Toasts.copies(action) else { return }
        count += 1
        let mark = count
        self.id = id
        AccessibilityNotification.Announcement(L("ui-ai-copied")).post()
        Task {
            try? await clock.sleep(for: .milliseconds(1200))
            if count == mark { self.id = nil }
        }
    }
}

private final class ToastPanel: NSPanel {
    init(toasts: Toasts, settings: SettingsStore) {
        super.init(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        hidesOnDeactivate = false
        ignoresMouseEvents = true
        isReleasedWhenClosed = false
        let hosting = NSHostingView(rootView: ToastView(toasts: toasts).modifier(MotionSetting()).environment(settings))
        hosting.sizingOptions = []
        contentView = hosting
    }

    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

struct ToastView: View {
    let toasts: Toasts
    @Environment(SettingsStore.self) private var settings
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var shown: String?

    static func rise(_ motion: Motion) -> CGFloat {
        motion.enabled ? motion.tokens.offset : 0
    }

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let motion = Motion(
            tokens: theme.motion, policy: MotionPolicy(visible: true, active: NSApp.isActive, key: false, panel: true), reduceMotion: reduceMotion
        )
        ZStack {
            if let shown {
                HStack(spacing: theme.spacing(1)) {
                    Image(icon: toasts.failed ? .warning : .check).glyph(CGFloat(metrics.iconSmall))
                        .foregroundStyle(theme.color(toasts.failed ? .statusAlert : .statusOk))
                        .accessibilityHidden(true)
                    Text(verbatim: shown)
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textEmphasis))
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("toast")
                }
                .padding(.horizontal, theme.spacing(3))
                .padding(.vertical, theme.spacing(2))
                .floating(radius: CGFloat(metrics.radiusPanel))
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { toasts.bubble = $0 }
                .frame(maxWidth: CGFloat(metrics.detailMax))
                .transition(.opacity.combined(with: .offset(y: Self.rise(motion))))
            }
        }
        .padding(.horizontal, theme.spacing(4))
        .padding(.bottom, CGFloat(metrics.h24) + theme.spacing(3))
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
        .animation(shown == nil ? motion.exit(motion.tokens.disappear) : motion.fadeIn(motion.tokens.appearTransform), value: shown)
        .onChange(of: toasts.text, initial: true) { shown = $1 }
    }
}
