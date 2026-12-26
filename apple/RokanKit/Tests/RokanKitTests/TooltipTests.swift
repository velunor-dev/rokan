// Send tracking events directly so the tests do not move the system pointer or take keyboard focus.
import AppKit
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct TooltipTests {
    private func target(in view: NSView) -> TooltipTarget? {
        if let target = view as? TooltipTarget { return target }
        for child in view.subviews {
            if let found = target(in: child) { return found }
        }
        return nil
    }

    @Test func truncationModeTracksResizing() async throws {
        try await checkTruncation(lines: 1, fittingWidth: 500)
    }

    @Test(arguments: [0.8, 1.5] as [CGFloat])
    func wrappedTextOnlyShowsHelpWhenLinesAreLost(scale: CGFloat) async throws {
        try await checkTruncation(lines: 2, fittingWidth: 185, scale: scale)
        try await checkTruncation(lines: 3, fittingWidth: 185, scale: scale, message: "a\nb\nc\nd")
    }

    private func checkTruncation(
        lines: Int, fittingWidth: CGFloat, scale: CGFloat = 1, message: String = "First column second column third column"
    ) async throws {
        let fixture = try await Fixture.make(.showcase)
        defer { fixture.model.shutdown() }
        let hosted = NSHostingView(rootView: Text(verbatim: message).lineLimit(lines)
            .rokanTooltip(message, when: lines == 1 ? .truncated : .multiline)
            .font(.system(size: 13 * scale)).environment(fixture.model.settings))
        hosted.sizingOptions = []
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 600, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView?.addSubview(hosted)
        for width: CGFloat in [64, fittingWidth, 0.5] {
            hosted.frame.size = CGSize(width: width * scale, height: 120)
            try await fixture.waitUntil(laying: hosted) {
                self.target(in: hosted)?.text == (width != fittingWidth || lines == 3 ? message : nil)
            }
        }
    }

    @Test func clippedLabelsDropTheirTipWhenTheyFit() async throws {
        let fixture = try await Fixture.make(.showcase)
        defer { fixture.model.shutdown() }
        let theme = fixture.model.settings.theme
        let cell = TextCell(identifier: TextCell.text)
        cell.frame = NSRect(x: 0, y: 0, width: 50, height: 30)
        cell.show("A long value", font: theme.font(.body), color: theme.nsColor(.text), theme: theme)
        cell.layoutSubtreeIfNeeded()
        #expect(cell.label.accessibilityHelp() == "A long value")
        #expect(!cell.label.allowsExpansionToolTips)
        cell.frame.size.width = 300
        cell.layoutSubtreeIfNeeded()
        #expect(cell.label.accessibilityHelp() == nil)
    }

    @Test(arguments: [(true, 0.3), (true, 0.5), (false, 0.3)])
    func hoverDelayPlacementHandoffAndDismissal(swiftUI: Bool, delay: TimeInterval) async throws {
        let fixture = try await Fixture.make(.showcase)
        let settings = fixture.model.settings
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 540, height: 280), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        AX.enable(true)
        defer {
            window.close()
            AX.enable(false)
            fixture.model.shutdown()
        }
        let root = try #require(window.contentView)
        let message = "First line\nSecond line"
        let text = swiftUI ? message : "Next"
        let button = NSButton(title: "Native", target: nil, action: nil)
        button.setRokanTooltip(swiftUI ? "Next" : message, theme: settings.theme)
        let hosted = NSHostingView(rootView: Button("Swift") {}
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityIdentifier("swift").rokanTooltip(text).environment(\.tooltipDelay, delay).environment(settings))
        hosted.sizingOptions = []
        let first = swiftUI ? hosted as NSView : button
        let second = swiftUI ? button as NSView : hosted
        first.frame = CGRect(x: 480, y: 2, width: 60, height: 32)
        second.frame = CGRect(x: 20, y: 210, width: 60, height: 32)
        root.addSubview(first)
        root.addSubview(second)
        window.setFrameOrigin(NSPoint(x: -20000, y: -20000))
        window.orderFrontRegardless()
        try await fixture.waitUntil(laying: root) { self.target(in: hosted) != nil && AX.find("swift", in: window) != nil }
        let a = try #require(target(in: first))
        let b = try #require(target(in: second))
        func event(_ type: NSEvent.EventType, x: CGFloat, y: CGFloat) -> NSEvent {
            NSEvent.enterExitEvent(with: type, location: NSPoint(x: x, y: y), modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                   windowNumber: window.windowNumber, context: nil, eventNumber: 0, trackingNumber: 0, userData: nil)!
        }
        func bubbles() -> [TooltipHost] { root.subviews.compactMap { $0 as? TooltipHost }.filter { !$0.isHidden } }
        let start = Date.now
        a.mouseEntered(with: event(.mouseEntered, x: 536, y: 16))
        #expect(bubbles().isEmpty)
        let entered = Date.now
        let fire = try #require(TooltipHost.inView(root)?.pending?.fireDate)
        #expect(fire.timeIntervalSince(start) >= delay - 0.001 && fire.timeIntervalSince(entered) <= delay + 0.001)
        try await fixture.waitUntil { !bubbles().isEmpty }
        let bubble = try #require(bubbles().first)
        let lift = settings.theme.elevation.tooltip
        #expect(bubble.layer?.shadowOpacity == Float(lift.contact.opacity) && (bubble.layer?.borderWidth ?? 0) > 0)
        #expect(bubble.layer?.animation(forKey: "fade") == nil)
        #expect(bubble.frame.maxX == root.bounds.maxX)
        #expect(bubble.frame.minY == first.frame.maxY + 6)
        #expect(bubble.frame.height == 40)
        #expect(root.bounds.contains(bubble.frame))
        #expect(!AX.texts(in: window).contains(message))
        #expect(button.toolTip == nil)
        #expect(button.accessibilityHelp() == (swiftUI ? "Next" : message))
        let element = try #require(AX.find("swift", in: window))
        #expect(AX.get(element, "accessibilityHelp", legacy: "AXHelp") as? String == text)
        a.mouseExited(with: event(.mouseExited, x: 470, y: 16))
        #expect(bubbles().isEmpty)
        b.mouseEntered(with: event(.mouseEntered, x: 42, y: 225))
        #expect(bubbles().count == 1)
        #expect(bubble.frame.minX == 42 && bubble.frame.maxY == second.frame.minY - 6)
        #expect(bubble.frame.height == 24)
        let click = try #require(NSEvent.mouseEvent(with: .leftMouseDown, location: CGPoint(x: 200, y: 100), modifierFlags: [],
                                                   timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                                                   context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        NSApp.sendEvent(click)
        #expect(bubbles().isEmpty)
        a.mouseEntered(with: event(.mouseEntered, x: 536, y: 16))
        #expect(!bubbles().isEmpty)
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: window)
        #expect(bubbles().isEmpty)
        if swiftUI {
            button.setRokanTooltip(String(repeating: "Wrap this text ", count: 30), theme: settings.theme)
            b.mouseEntered(with: event(.mouseEntered, x: 42, y: 225))
            #expect(bubble.frame.width <= 480 && bubble.frame.height > 40)
            #expect(bubble.frame.minX == 42)
        }
        button.setRokanTooltip("", theme: settings.theme)
        #expect(bubbles().isEmpty)
        #expect(button.accessibilityHelp() == nil)
        #expect(target(in: button) == nil)
    }

    @Test func aSheetDrawsItsTooltips() async throws {
        let fixture = try await Fixture.make(.showcase)
        defer { fixture.model.shutdown() }
        let hosted = NSHostingView(rootView: Button("Swift") {}.frame(width: 300, height: 200).rokanTooltip("Tip").dropdownHost()
            .environment(fixture.model.settings))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = hosted
        window.setFrameOrigin(NSPoint(x: -20000, y: -20000))
        window.orderFrontRegardless()
        try await fixture.waitUntil(laying: hosted) { self.target(in: hosted) != nil }
        let target = try #require(target(in: hosted))
        let event = try #require(NSEvent.enterExitEvent(with: .mouseEntered, location: NSPoint(x: 40, y: 30), modifierFlags: [],
                                                        timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                                                        trackingNumber: 0, userData: nil))
        target.mouseEntered(with: event)
        let host = try #require(target.host)
        host.pending?.fire()
        hosted.layoutSubtreeIfNeeded()
        CATransaction.flush()
        #expect(!host.isHidden)
        var top = host.layer
        while let above = top?.superlayer { top = above }
        var root = hosted.layer
        while let above = root?.superlayer { root = above }
        #expect(top === root, "SwiftUI arranges the layers of a hosting view and leaves out views it does not know")
        #expect(host.convert(host.bounds, to: hosted).minX == 40)
    }

    @Test(arguments: [MotionPolicy.focused, .unfocused])
    func aTooltipFadesInOnceAndOnlyInAFocusedWindow(policy: MotionPolicy) async throws {
        let fixture = try await Fixture.make(.showcase)
        let theme = fixture.model.settings.theme
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer {
            window.close()
            fixture.model.shutdown()
        }
        let root = try #require(window.contentView)
        let button = NSButton(title: "Native", target: nil, action: nil)
        button.frame = CGRect(x: 20, y: 20, width: 60, height: 32)
        button.setRokanTooltip("Tip", theme: theme)
        root.addSubview(button)
        let host = TooltipHost.attached(to: root)
        host.motion = Motion(tokens: theme.motion, policy: policy, reduceMotion: false)
        let event = try #require(NSEvent.enterExitEvent(with: .mouseEntered, location: NSPoint(x: 40, y: 30), modifierFlags: [],
                                                        timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                                                        trackingNumber: 0, userData: nil))
        let start = Date.now
        try #require(target(in: button)).mouseEntered(with: event)
        let entered = Date.now
        let fire = try #require(host.pending?.fireDate)
        let delay = theme.motion.tooltipDelay
        #expect(fire.timeIntervalSince(start) >= delay - 0.001 && fire.timeIntervalSince(entered) <= delay + 0.001)
        host.pending?.fire()
        #expect(!host.isHidden)
        let fade = host.layer?.animation(forKey: "fade") as? CABasicAnimation
        #expect((fade != nil) == (policy == .focused))
        #expect(fade.map { $0.duration == theme.motion.tooltipFade } ?? true)
        host.motion = Motion(tokens: theme.motion, policy: .unfocused, reduceMotion: false)
        #expect(host.layer?.animation(forKey: "fade") == nil, "a fade still running stops with the motion")
        host.motion = Motion(tokens: theme.motion, policy: .focused, reduceMotion: false)
        button.setRokanTooltip("Tip, updated", theme: theme)
        #expect(!host.isHidden)
        #expect(host.layer?.animation(forKey: "fade") == nil, "a visible tooltip whose text changes does not fade in again")
    }
}
