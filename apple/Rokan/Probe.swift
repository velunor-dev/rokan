// Mock-build smoke, performance and screenshot probes. Keep output in sync with scripts/perf.sh and smoke.sh.
// For launch timing, use the first display-link tick after flushing the first non-starting screen. Compare
// gettimeofday with the process start on the same clock. Performance runs require the shell.
// Occlusion can suppress drawing, so visible-window samples are invalid if the window becomes fully covered.
// Terminal frame times end at commit and exclude WindowServer composition. Slow phase means use frames at or
// above p95. Keystrokes measure committed input through the first frame showing it, excluding input methods.
// hosts-usage counts refreshes that changed a realized cell, which can include rows prepared just offscreen.
// group-hosts allows idle prefetch before timing expansion. Each cold sample must fetch exactly one block.
// Dock commits count main-thread plot transactions or process table commits, excluding compositor frames.
// Use the fresh mock's default widgets and collapsed GPU. Seed a full live window before warm-up.
// For external heap tools, ROKAN_PERF_PROFILE=1 keeps the measured session alive after sampling.
// Pinned updates and redraws are per-item minima. Hidden apps can coalesce timers, so bound end-sample lateness.
// Drain sessions and tray activity before quitting to avoid an interactive confirmation.
#if ROKAN_MOCK
import AppKit
import Darwin
import os
import RokanCore
import RokanKit
import RokanTerminal
import RokanViews
import SwiftUI

@MainActor final class Probe: NSObject {
    enum Mode: Equatable {
        case shot(page: ShotPage, path: String)
        case smoke, idle, transitions, spinner, terminalGrid, terminalFull, keystroke, terminalIdle, monitorIdle, monitorUnfocused, processesIdle
        case terminalMemory, historyDefault, historyMax
        case hostsScroll, hostsFilter, hostsPush, hostsUsage, overviewIdle, pinnedIdle, groupHosts
    }

    struct Visibility {
        private(set) var valid = true

        mutating func begin() {
            valid = true
        }

        mutating func update(visible: Bool) {
            if !visible { valid = false }
        }
    }

    private let mode: Mode
    let model: AppModel
    let controller: MainWindowController
    let app: RokanCore.App
    unowned let delegate: AppDelegate
    let stores: Stores
    let sessions: SessionsStore
    let hosts: HostsStore
    let monitor: MonitorStore
    private var screen: String?
    private var visibility = Visibility()
    private var lines: [String] = []
    private var notices = 0

    init(mode: Mode, model: AppModel, delegate: AppDelegate, app: RokanCore.App, stores: Stores) {
        self.mode = mode
        self.model = model
        self.delegate = delegate
        controller = delegate.windowController!
        self.stores = stores
        self.app = app
        sessions = stores.sessions
        hosts = stores.hosts
        monitor = stores.monitor
        super.init()
    }

    static func name(_ screen: BootScreen) -> String? {
        switch screen {
        case .starting: nil
        case .keyStoreWaiting: "keystore-waiting"
        case .shell: "shell"
        case .welcome: "welcome"
        case .setPassword: "set-password"
        case .locked: "locked"
        case .needsRestart: "needs-restart"
        case .restorePending: "restore-pending"
        case .problem(.rootMissing): "root-missing"
        case .problem(.keyStoreDenied): "keystore-denied"
        case .problem(.keyStoreUnavailable): "keystore-unavailable"
        case .problem: "problem"
        }
    }

    func start() {
        guard screen == nil else { return }
        if case .shot = mode {
            startRun(firstFrame: 0)
            return
        }
        let name = withObservationTracking {
            Self.name(model.screen)
        } onChange: { [weak self] in
            Task { @MainActor in self?.start() }
        }
        guard let name, let window = controller.window, let view = window.contentView else { return }
        if mode != .smoke, name != "shell" { Self.fail("PERF needs the shell screen, reached \(name)") }
        screen = name
        window.displayIfNeeded()
        CATransaction.flush()
        view.displayLink(target: self, selector: #selector(frame(_:))).add(to: .main, forMode: .common)
    }

    @objc private func frame(_ link: CADisplayLink) {
        link.invalidate()
        var now = timeval()
        gettimeofday(&now, nil)
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        guard proc_pidinfo(getpid(), PROC_PIDTBSDINFO, 0, &info, size) == size else {
            Self.fail("proc_pidinfo failed")
        }
        let micros = (Int64(now.tv_sec) - Int64(info.pbi_start_tvsec)) * 1_000_000 + Int64(now.tv_usec) - Int64(info.pbi_start_tvusec)
        startRun(firstFrame: micros / 1000)
    }

    private func startRun(firstFrame: Int64) {
        Task {
            do { try await run(firstFrame: firstFrame) }
            catch {
                if case .shot(let page, _) = mode { Self.fail("SHOT \(page.rawValue) failed: \(error)") }
                Self.fail("PERF \(mode): \(error)")
            }
        }
    }

    func run(
        firstFrame ms: Int64, now: @escaping @Sendable () -> TimeInterval = Sample.monotonicTime,
        sleep: @MainActor (Duration) async -> Void = { try? await Task.sleep(for: $0) },
        emit: @MainActor (String) -> Void = Probe.emit, terminate: @MainActor () -> Void = { NSApp.terminate(nil) }
    ) async throws {
        switch mode {
        case .shot, .smoke, .pinnedIdle: break
        default:
            NotificationCenter.default.addObserver(
                forName: NSWindow.didChangeOcclusionStateNotification, object: controller.window, queue: .main
            ) { [weak self] _ in
                MainActor.assumeIsolated { self?.occluded() }
            }
            await beginVisible()
        }
        switch mode {
        case .shot(let page, let path):
            try await shoot(page, path: path)
            return
        case .smoke:
            Self.emit("SMOKE ready \(screen ?? "") \(ms)")
            try? await Task.sleep(for: .seconds(1))
        case .idle:
            try? await Task.sleep(for: .seconds(10))
            lines.append("PERF footprint \(Self.metricField(Self.footprint() / 1_048_576, digits: 1))")
            let start = Sample()
            try? await Task.sleep(for: .seconds(60))
            lines.append("PERF idle cpu \(Sample().percent(since: start))")
        case .transitions:
            let pages: [AppPage] = [.overview, .terminal, .transfers, .forwards, .settings]
            let start = Sample()
            for step in 1...20 {
                try? await Task.sleep(for: .milliseconds(500))
                model.navigate(to: pages[step % pages.count])
            }
            lines.append("PERF transitions cpu \(Sample().percent(since: start))")
        case .spinner:
            let spinner = showSpinner()
            let start = Sample()
            try? await Task.sleep(for: .seconds(10))
            lines.append("PERF spinner cpu \(Sample().percent(since: start))")
            spinner.removeFromSuperview()
        case .terminalGrid:
            let view = await openTerminal()
            await bareTerminalPage()
            await fit(view, cols: 120, rows: 40)
            lines.append("PERF terminal-grid \(await frameTimes(view))")
        case .terminalFull:
            let view = await openTerminal()
            await bareTerminalPage()
            await enterFullScreen()
            lines.append("PERF terminal-full \(await frameTimes(view))")
        case .keystroke:
            let view = await openTerminal()
            let samples = await keystrokes(view, count: 200)
            lines.append("PERF keystroke samples=\(samples.count) commit_p50=\(Self.ms(samples, 0.5)) commit_p99=\(Self.ms(samples, 0.99))")
        case .terminalMemory, .historyDefault, .historyMax:
            lines.append(try await terminalMemory())
            try await profile()
        case .terminalIdle:
            let view = await openTerminal()
            let window = controller.window!
            NSApp.activate()
            window.makeKeyAndOrderFront(nil)
            window.makeFirstResponder(view)
            try? await Task.sleep(for: .seconds(10))
            var active = true
            let start = Sample()
            for _ in 0..<60 {
                try? await Task.sleep(for: .seconds(1))
                active = active && window.isKeyWindow && window.firstResponder === view
            }
            lines.append("PERF terminal-idle cpu=\(Sample().percent(since: start)) active=\(active ? 1 : 0)")
        case .monitorIdle, .monitorUnfocused, .processesIdle:
            lines.append(try await dockIdle())
            try await profile()
        case .hostsScroll:
            let table = await showHosts()
            let rows = controller.state.hostTable.displayRowCount
            let (scroller, elapsed) = await scroll(table, rows: rows, end: rows - 1)
            let frames = scroller.recorder.frames
            let (refresh, dropped) = Self.cadence(scroller.recorder)
            lines.append("PERF hosts-scroll frames=\(frames.count) p50=\(Self.ms(frames, 0.5)) p95=\(Self.ms(frames, 0.95))"
                + " p99=\(Self.ms(frames, 0.99)) max=\(Self.ms(frames, 1)) dropped=\(dropped) refresh=\(String(format: "%.2f", refresh * 1000))"
                + " rows=\(hosts.snapshot.shown) bottom=\(scroller.bottom ? 1 : 0) top=\(scroller.top ? 1 : 0)"
                + " elapsed=\(String(format: "%.2f", elapsed))")
        case .hostsFilter:
            let table = await showHosts()
            let recorder = Recorder()
            let link = table.displayLink(target: recorder, selector: #selector(Recorder.step(_:)))
            link.add(to: .main, forMode: .common)
            recorder.window = CACurrentMediaTime()..<Double.infinity
            let queries = ["1", "12", "123", "w", "we", "web", ""]
            var samples: [TimeInterval] = []
            let start = CACurrentMediaTime()
            for index in 0..<100 {
                let (what, deadline) = ("hosts-filter write \(index)", start + Double(index) * 0.1)
                if let missed = await Self.slot(what, at: deadline, period: 0.1) { Self.fail(missed) }
                samples.append(await filter(queries[index % queries.count], slot: what, at: deadline))
            }
            link.invalidate()
            lines.append("PERF hosts-filter samples=\(samples.count) p50=\(Self.ms(samples, 0.5)) p99=\(Self.ms(samples, 0.99))"
                + " max=\(Self.ms(samples, 1)) refresh=\(String(format: "%.2f", Self.cadence(recorder).refresh * 1000))")
        case .hostsPush:
            let table = await showHosts()
            let start = CACurrentMediaTime() + 2
            let window = start..<(start + 20)
            var committed = Set<UInt64>()
            controller.state.hostTable.onCommit = { if window.contains(CACurrentMediaTime()) { committed.insert($0) } }
            let app = app
            let pushes = Task { @MainActor in
                var revisions: [UInt64] = []
                for index in 0..<10 {
                    let (what, deadline) = ("hosts-push \(index)", start + Double(index + 1))
                    if let missed = await Self.slot(what, at: deadline, period: 1) { Self.fail(missed) }
                    revisions.append(
                        await Task.detached {
                            if let missed = Self.missed(what, at: deadline, period: 1) { Self.fail(missed) }
                            return app.mockTouchHosts(count: 100)
                        }.value
                    )
                }
                return revisions
            }
            let rows = controller.state.hostTable.displayRowCount
            let (scroller, _) = await scroll(table, rows: rows, end: rows - 1, start: start)
            let revisions = await pushes.value
            controller.state.hostTable.onCommit = nil
            let frames = scroller.recorder.frames
            lines.append("PERF hosts-push frames=\(frames.count) p99=\(Self.ms(frames, 0.99))"
                + " refresh=\(String(format: "%.2f", Self.cadence(scroller.recorder).refresh * 1000)) pushes=\(revisions.count)"
                + " applied=\(revisions.filter(committed.contains).count)")
        case .hostsUsage:
            do {
                try await model.settings.setUiScale(100)
            } catch {
                Self.fail("setUiScale failed: \(error)")
            }
            let table = await showHosts()
            _ = await Self.until("the cpu, memory, disk and load columns shown") {
                ["cpu", "memory", "disk", "load"].allSatisfy { id in table.tableColumns.contains { $0.identifier.rawValue == id && !$0.isHidden } }
                    ? true : nil
            }
            let seeded = Int(app.mockMonitorHosts(count: 100))
            if seeded != 100 { Self.fail("PERF hosts-usage seeded \(seeded) hosts, not 100") }
            let monitor = monitor
            let measured = { monitor.usage.values.filter { !$0.cpuText.isEmpty }.count }
            _ = await Self.until("CPU on the 100 monitored hosts", seconds: 10) {
                monitor.usage.count == seeded && measured() == seeded ? true : nil
            }
            guard let last = (0..<hosts.displayCount).first(where: { hosts.item(at: $0) == .host(index: seeded - 1) }) else {
                Self.fail("PERF hosts-usage: the last monitored host has no display row")
            }
            let start = CACurrentMediaTime() + 2
            let window = start..<(start + 20)
            var applied = 0
            countNotices(in: window)
            controller.state.hostTable.onUsage = { if $0 > 0, window.contains(CACurrentMediaTime()) { applied += 1 } }
            let rows = max(0, last + 1 - table.rows(in: table.visibleRect).length) + 1
            let (scroller, _) = await scroll(table, rows: rows, end: last, start: start)
            controller.state.hostTable.onUsage = nil
            let frames = scroller.recorder.frames
            let (refresh, dropped) = Self.cadence(scroller.recorder)
            lines.append("PERF hosts-usage frames=\(frames.count) p99=\(Self.ms(frames, 0.99)) dropped=\(dropped)"
                + " refresh=\(String(format: "%.2f", refresh * 1000)) notices=\(notices) applied=\(applied) hosts=\(measured())"
                + " bottom=\(scroller.bottom ? 1 : 0) top=\(scroller.top ? 1 : 0)")
        case .pinnedIdle:
            lines.append(try await pinnedIdle(now: now, sleep: sleep))
        case .overviewIdle:
            model.page = .overview
            if model.settings.layout(page: "overview")?.leading.collapsed == true {
                Self.fail("PERF overview-idle needs the sidebar expanded")
            }
            try? await Task.sleep(for: .seconds(10))
            let start = Sample()
            try? await Task.sleep(for: .seconds(60))
            lines.append("PERF overview-idle cpu=\(Sample().percent(since: start))")
        case .groupHosts:
            let groups = await Self.until("the group-hosts scenario's groups", seconds: 10) {
                let groups = hosts.snapshot.groups
                return groups.isEmpty ? nil : groups
            }
            guard groups.count == 1 else { Self.fail("PERF group-hosts needs one group, the scenario has \(groups.count)") }
            let group = groups[0]
            model.page = .overview
            if model.settings.layout(page: "overview")?.leading.collapsed == true {
                Self.fail("PERF group-hosts needs the sidebar expanded")
            }
            try? await Task.sleep(for: .seconds(1))
            let window = controller.window!
            guard let table = Self.find(in: window.contentView!, { (view: NSTableView) in view.accessibilityIdentifier() == "sidebar-table" }) else {
                Self.fail("PERF group-hosts: no sidebar table")
            }
            let rows = table.numberOfRows + Int(group.members)
            let start = CACurrentMediaTime()
            controller.state.expandedGroups.insert(group.id)
            let expand = await Self.until("the group's hosts in the sidebar") { () -> TimeInterval? in
                window.displayIfNeeded()
                CATransaction.flush()
                let shown = table.rows(in: table.visibleRect)
                let host = (shown.lowerBound..<shown.upperBound).contains { row in
                    table.view(atColumn: 0, row: row, makeIfNecessary: false).map { !$0.isHidden && $0.accessibilityIdentifier().hasPrefix("sidebar-host-") } == true
                }
                return table.numberOfRows == rows && host ? CACurrentMediaTime() - start : nil
            }
            var samples: [TimeInterval] = []
            for block in 1...20 {
                let calls = hosts.groupHostsCalls
                let start = CACurrentMediaTime()
                let host = hosts.groupHost(group.id, at: block * 200)
                samples.append(CACurrentMediaTime() - start)
                if host == nil || hosts.groupHostsCalls != calls + 1 { Self.fail("PERF group-hosts: block \(block) was not one cold fetch") }
                try? await Task.sleep(for: .milliseconds(50))
            }
            lines.append("PERF group-hosts samples=\(samples.count) rows=\(group.members) p50=\(Self.ms(samples, 0.5))"
                + " p99=\(Self.ms(samples, 0.99)) max=\(Self.ms(samples, 1)) expand=\(Self.ms([expand], 1))")
        }
        if mode != .smoke, !visibility.valid { Self.fail("FAIL: window hidden during measurement") }
        sessions.snapshot.sessions.forEach { sessions.closeSession(session: $0.id) }
        _ = await Self.until("closed sessions and an idle tray") {
            stores.tray.refresh()
            return sessions.snapshot.sessions.isEmpty && !stores.tray.snapshot.busy ? true : nil
        }
        lines.forEach(emit)
        terminate()
    }

    private func windowServerCPU() throws -> Double {
        let ps = Process()
        ps.executableURL = URL(fileURLWithPath: "/bin/ps")
        ps.arguments = ["-ax", "-o", "ucomm=,time="]
        let output = Pipe()
        ps.standardOutput = output
        try ps.run()
        let rows = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        ps.waitUntilExit()
        guard ps.terminationStatus == 0,
              let row = rows.split(separator: "\n").first(where: { $0.hasPrefix("WindowServer ") }),
              let time = row.split(separator: " ").last else { Self.fail("PERF missing WindowServer CPU time") }
        var seconds = 0.0
        for part in time.split(separator: ":") {
            guard let value = Double(part) else { Self.fail("PERF invalid WindowServer CPU time") }
            seconds = seconds * 60 + value
        }
        return seconds
    }

    private func profile() async throws {
        if ProcessInfo.processInfo.environment["ROKAN_PERF_PROFILE"] == "1" {
            Self.emit("PROFILE \(getpid())")
            try await Task.sleep(for: .seconds(30))
        }
    }

    private func terminalMemory() async throws -> String {
        let limit: UInt32 = mode == .historyMax ? 100_000 : 10_000
        let view = await openTerminal(scrollback: limit)
        await bareTerminalPage()
        await fit(view, cols: 120, rows: 40)
        let window = controller.window!
        NSApp.activate()
        window.makeKeyAndOrderFront(nil)
        func sample(_ terminal: TerminalView, count: Int) async throws -> String {
            try await Task.sleep(for: .seconds(10))
            guard window.isKeyWindow, terminal.window === window, !terminal.isHiddenOrHasHiddenAncestor,
                  terminal.grid == (120, 40), sessions.snapshot.sessions.filter({ $0.status == .connected }).count == count
            else { Self.fail("PERF expected \(count) connected terminals and a visible 120x40 grid") }
            return Self.metricField(Self.footprint() / 1_048_576, digits: 1)
        }
        let empty = try await sample(view, count: 1)
        if mode == .terminalMemory {
            var last = view
            for _ in 1..<4 { last = await openTerminal() }
            return "PERF terminal-memory empty=\(empty) footprint=\(try await sample(last, count: 4))"
        }
        let handle = TerminalHandle(sessions: app.sessions(), session: view.sessionID)
        let batch = Data((0..<1000).map { "GET /items/\($0) HTTP/1.1 200 OK\r\n" }.joined().utf8)
        for _ in 0..<300 {
            guard app.mockFeed(session: view.sessionID, bytes: batch) else { Self.fail("mockFeed failed") }
            await Task.yield()
        }
        let full = try await sample(view, count: 1)
        guard handle?.withFrame({ $0.pointee.history_size == limit && $0.pointee.generation == view.drawnGeneration }) == true else {
            Self.fail("PERF expected \(limit) history lines and a committed frame")
        }
        let name = mode == .historyMax ? "history-max" : "history-default"
        return "PERF \(name) empty=\(empty) footprint=\(full) history=\(limit)"
    }

    private func dockIdle() async throws -> String {
        let plot = mode != .processesIdle
        let unfocused = mode == .monitorUnfocused
        let panel = plot ? "monitor" : "processes"
        var layout = settled(stored: nil, panels: [PanelSlot(id: panel, dock: .trailing)])
        layout.trailing.active = panel
        layout.bottom.collapsed = true
        try await model.settings.editLayout(page: "terminal", panels: [], edit: .replace(layout: layout)).get()
        let view = await openTerminal()
        let window = controller.window!
        if controller.state.dockAuto["terminal"]?.contains(.trailing) == true {
            await controller.state.toggleDock(.trailing, page: .terminal, settings: model.settings)
        }
        NSApp.activate()
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(view)
        let processes = stores.processes
        _ = await Self.until("local \(panel) panel", seconds: 15) { () -> Bool? in
            guard window.isKeyWindow, processes.snapshot.connection == monitor.localId,
                  processes.rows.row(at: 0)?.cpu.isEmpty == false else { return nil }
            if plot {
                return monitor.connection == monitor.localId && monitor.tier == .live && monitor.points.count > 1 ? true : nil
            }
            let table = Self.find(in: window.contentView!) { (table: NSTableView) in
                table.accessibilityIdentifier() == "processes-table"
            }
            return table?.visibleRect.isEmpty == false ? true : nil
        }
        if plot {
            try await model.settings.setReduceMotion(.off)
            monitor.seedChartHistory()
        }
        let anchor: NSWindow
        if unfocused {
            let rect = NSRect(x: window.frame.minX, y: window.frame.minY, width: 180, height: 52)
            anchor = NSWindow(contentRect: rect, styleMask: .titled, backing: .buffered, defer: false)
            anchor.title = "Rokan Perf"
            anchor.makeKeyAndOrderFront(nil)
        } else {
            anchor = window
        }
        defer { if unfocused { anchor.orderOut(nil) } }
        try await Task.sleep(for: .seconds(10), tolerance: .zero)
        let lostFocus = NotificationCenter.default.addObserver(
            forName: NSWindow.didResignKeyNotification, object: anchor, queue: .main
        ) { _ in Self.fail("PERF foreground window lost focus") }
        defer { NotificationCenter.default.removeObserver(lostFocus) }
        guard anchor.isKeyWindow, window.isKeyWindow != unfocused else { Self.fail("PERF needs the foreground window") }
        let target = await Self.until("active \(panel) view") {
            Self.find(in: window.contentView!) { (view: NSView) in
                if plot { return WindowState.isSliding(view, unfocused: unfocused) }
                return view is NSTableView && view.accessibilityIdentifier() == "processes-table" && !view.visibleRect.isEmpty
            }
        }
        func commits() -> Int {
            plot ? WindowState.plotCommits : WindowState.processCommits
        }
        let initial = commits()
        var last = initial
        var revision = processes.snapshot.revision
        var sample = monitor.points.last?.at
        let before = try windowServerCPU()
        let start = Sample()
        for second in 1...60 {
            try await Task.sleep(for: .seconds(max(0, start.time + Double(second) - Sample.monotonicTime())), tolerance: .zero)
            guard NSApp.isActive, anchor.isKeyWindow, window.isKeyWindow != unfocused, window.occlusionState.contains(.visible),
                  model.page == .terminal, target.window === window, !target.isHiddenOrHasHiddenAncestor,
                  !target.visibleRect.isEmpty, model.settings.layout(page: "terminal")?.trailing.active == panel,
                  processes.snapshot.connection == monitor.localId, processes.rows.row(at: 0)?.cpu.isEmpty == false,
                  !plot || (monitor.connection == monitor.localId && monitor.tier == .live && monitor.points.last != nil)
            else { Self.fail("PERF lost live \(panel) panel") }
            if second.isMultiple(of: 15) {
                guard commits() > last, processes.snapshot.revision != revision,
                      !plot || monitor.points.last?.at != sample
                else { Self.fail("PERF stalled \(panel) updates") }
                revision = processes.snapshot.revision
                sample = monitor.points.last?.at
                last = commits()
            }
        }
        let end = Sample()
        let server = try windowServerCPU() - before
        guard end.time - start.time < 61 else { Self.fail("PERF late \(panel) sample after \(end.time - start.time)s") }
        let footprint = Self.metricField(Self.footprint() / 1_048_576, digits: 1)
        let cpu = Self.cpuField(server / (end.time - start.time) * 100)
        let name = unfocused ? "monitor-unfocused" : "\(panel)-idle"
        return "PERF \(name) cpu=\(end.percent(since: start)) footprint=\(footprint) commits=\(last - initial)"
            + "\nPERF \(name) windowserver cpu=\(cpu)"
    }

    private func pinnedIdle(now: @escaping @Sendable () -> TimeInterval, sleep: @MainActor (Duration) async -> Void) async throws -> String {
        guard let items = delegate.pinnedController else { Self.fail("PERF pinned-idle needs a Perf build") }
        let pins = stores.pins
        let connections = [0, 1, 8, 9].map { "5c020000-0000-4000-8000-" + String(format: "%012x", $0) }
        let redraws = OSAllocatedUnfairLock(initialState: (window: Optional<ClosedRange<TimeInterval>>.none, counts: [ObjectIdentifier: Int]()))
        items.onImageDraw = { id in
            let at = now()
            redraws.withLock { state in
                if state.window?.contains(at) == true { state.counts[id, default: 0] += 1 }
            }
        }
        var lastReading: [ObjectIdentifier: HostUsage] = [:]
        var updates: [ObjectIdentifier: Int] = [:]
        var readingWindow: ClosedRange<TimeInterval>?
        items.onReading = { id, usage in
            guard lastReading[id] != usage else { return }
            lastReading[id] = usage
            if readingWindow?.contains(now()) == true { updates[id, default: 0] += 1 }
        }
        defer {
            items.onImageDraw = nil
            items.onReading = nil
        }
        try await pins.setStyle(.bars).get()
        try await pins.setShowNames(true).get()
        for id in connections { try await pins.pin(id).get() }
        _ = await Self.until("live readings and four pinned status items", seconds: 15) {
            let rows = pins.snapshot.rows
            return rows.count == 4 && rows.allSatisfy { $0.state == .live && monitor.usage[$0.connection]?.cpu != nil }
                && items.itemIDs.count == 4 && items.itemIDs.allSatisfy { lastReading[$0] != nil } && stores.tray.snapshot.busy ? true : nil
        }

        let window = controller.window!
        window.performClose(nil)
        let closing = CACurrentMediaTime()
        while window.isVisible || !delegate.mainWindowHidden {
            if CACurrentMediaTime() - closing > 5 {
                let texts = window.attachedSheet.map { Self.texts(in: $0.contentView) } ?? []
                Self.fail("FAIL: main window not hidden after close; attached sheet: \(texts.joined(separator: " | "))")
            }
            try? await Task.sleep(for: .milliseconds(10))
        }
        var hidden = true
        let visibility = window.publisher(for: \.isVisible)
            .combineLatest(delegate.publisher(for: \.mainWindowHidden))
            .sink { visible, markedHidden in
                if visible || !markedHidden { hidden = false }
            }
        let sampled = items.itemIDs
        let (start, deadline) = redraws.withLock { state in
            let start = Sample(now: now)
            let deadline = start.time + 60
            state.window = start.time...deadline
            return (start, deadline)
        }
        readingWindow = start.time...deadline
        await sleep(.seconds(max(0, deadline - now())))
        readingWindow = nil
        let (end, counts) = redraws.withLock { state in
            state.window = nil
            return (Sample(now: now), state.counts)
        }
        let finalItems = items.itemIDs
        func minimum(_ counts: [ObjectIdentifier: Int]) -> Int {
            guard sampled == finalItems else { return 0 }
            return sampled.map { counts[$0, default: 0] }.min() ?? 0
        }
        visibility.cancel()
        hidden = hidden && delegate.mainWindowHidden && !window.isVisible

        for id in connections { try await pins.unpin(id).get() }
        _ = await Self.until("pinned item removal and an idle tray") {
            pins.snapshot.rows.isEmpty && items.itemIDs.isEmpty && !stores.tray.snapshot.busy ? true : nil
        }
        guard (deadline...(deadline + 1)).contains(end.time) else {
            throw PinnedSampleTimingError(offset: end.time - deadline)
        }
        return "PERF pinned-idle cpu=\(end.percent(since: start)) items=\(finalItems.count)"
            + " updates=\(minimum(updates)) redraws=\(minimum(counts)) hidden=\(hidden ? 1 : 0)"
    }

    private func occluded() {
        visibility.update(visible: controller.window!.occlusionState.contains(.visible))
    }

    private func beginVisible() async {
        let window = controller.window!
        let deadline = CACurrentMediaTime() + 10
        while !window.occlusionState.contains(.visible) {
            if CACurrentMediaTime() > deadline { Self.fail("FAIL: window not visible") }
            try? await Task.sleep(for: .milliseconds(10))
        }
        visibility.begin()
    }

    private func openTerminal(scrollback: UInt32 = 10_000) async -> TerminalView {
        do {
            try await model.settings.setScrollback(scrollback)
        } catch {
            Self.fail("setScrollback failed: \(error)")
        }
        model.page = .terminal
        let id = sessions.openLocal()
        let window = controller.window!
        return await Self.until("the terminal view of \(id)") {
            guard sessions.snapshot.sessions.first(where: { $0.id == id })?.status == .connected,
                  let view = Self.find(in: window.contentView!, { (view: TerminalView) in view.sessionID == id }), view.grid.cols > 0
            else { return nil }
            return view
        }
    }

    static func find<View: NSView>(in view: NSView, _ match: (View) -> Bool) -> View? {
        if let found = view as? View, match(found) { return found }
        for subview in view.subviews {
            if let found = find(in: subview, match) { return found }
        }
        return nil
    }

    func showHosts(size: NSSize? = MainWindowController.designSize) async -> NSTableView {
        model.page = .overview
        let window = controller.window!
        if let size { window.setContentSize(size) }
        if !hosts.snapshot.grouped { await hosts.setGrouped(true) }
        let probe = controller.state.hostTable
        return await Self.until("the hosts table", seconds: 10) {
            guard hosts.snapshot.shown > 0, probe.displayRowCount == hosts.displayCount,
                  let table = Self.find(in: window.contentView!, { (view: NSTableView) in view.accessibilityIdentifier() == "hosts-table" })
            else { return nil }
            return table
        }
    }

    private func scroll(
        _ table: NSTableView, rows: Int, end: Int, start: TimeInterval = CACurrentMediaTime() + 2
    ) async -> (Scroller, elapsed: TimeInterval) {
        let scroller = Scroller(table: table, probe: controller.state.hostTable, rows: rows, end: end, start: start)
        let link = table.displayLink(target: scroller, selector: #selector(Scroller.step(_:)))
        link.add(to: .main, forMode: .common)
        try? await Task.sleep(for: .seconds(max(0, scroller.recorder.window.upperBound - CACurrentMediaTime())))
        let elapsed = min(CACurrentMediaTime(), scroller.recorder.window.upperBound) - start
        try? await Task.sleep(for: .milliseconds(100))
        link.invalidate()
        return (scroller, elapsed)
    }

    private func countNotices(in window: Range<TimeInterval>) {
        withObservationTracking {
            _ = monitor.usage
        } onChange: { [weak self] in
            let at = CACurrentMediaTime()
            Task { @MainActor in
                guard let self else { return }
                if window.contains(at) { self.notices += 1 }
                self.countNotices(in: window)
            }
        }
    }

    private func filter(_ query: String, slot what: String, at deadline: TimeInterval) async -> TimeInterval {
        let probe = controller.state.hostTable
        let timeout = Task { @MainActor in
            try await Task.sleep(for: .seconds(2))
            Self.fail("PERF hosts-filter: no commit for \(query.debugDescription) within 2 s")
        }
        defer { timeout.cancel() }
        return await withCheckedContinuation { continuation in
            let revision = hosts.snapshot.revision
            let sent = CACurrentMediaTime()
            probe.onCommit = { [unowned probe] committed in
                guard committed > revision else { return }
                probe.onCommit = nil
                continuation.resume(returning: CACurrentMediaTime() - sent)
            }
            if let missed = Self.missed(what, at: deadline, period: 0.1) { Self.fail(missed) }
            hosts.setQuery(query)
        }
    }

    private func bareTerminalPage() async {
        let settings = model.settings
        if settings.snapshot.commandBar { await settings.setCommandBar(false) }
        let state = controller.state
        let layout = settings.layout(page: "terminal")
        if layout?.bottom.collapsed != true { await state.toggleDock(.bottom, page: .terminal, settings: settings) }
        if layout?.trailing.collapsed != true { await state.toggleDock(.trailing, page: .terminal, settings: settings) }
    }

    private func fit(_ view: TerminalView, cols: UInt16, rows: UInt16) async {
        let window = controller.window!
        for _ in 0..<5 where view.grid != (cols, rows) {
            let font = view.font
            var size = window.contentRect(forFrameRect: window.frame).size
            size.width += (CGFloat(cols) + 0.5) * font.cellWidth + 2 * view.padding - view.bounds.width
            size.height += (CGFloat(rows) + 0.5) * font.cellHeight + 2 * view.padding - view.bounds.height
            window.setContentSize(size)
            window.layoutIfNeeded()
            try? await Task.sleep(for: .milliseconds(200))
        }
        if view.grid != (cols, rows) { Self.fail("terminal is \(view.grid.cols)x\(view.grid.rows), not \(cols)x\(rows)") }
    }

    private func enterFullScreen() async {
        let window = controller.window!
        window.toggleFullScreen(nil)
        _ = await Self.until("full screen", seconds: 10) { () -> Bool? in
            guard window.styleMask.contains(.fullScreen), let screen = window.screen else { return nil }
            let frame = window.frame, full = screen.frame
            return frame.origin == full.origin && frame.width == full.width
                && abs(frame.height - (full.height - screen.safeAreaInsets.top)) < 1 ? true : nil
        }
        try? await Task.sleep(for: .seconds(1))
        await beginVisible()
    }

    private func frameTimes(_ view: TerminalView) async -> String {
        guard app.mockFlood(session: view.sessionID, seconds: 0) else { Self.fail("mockFlood failed") }
        let recorder = Recorder()
        let link = view.displayLink(target: recorder, selector: #selector(Recorder.step(_:)))
        link.add(to: .main, forMode: .common)
        view.onDrawn = { recorder.drawn($0) }
        try? await Task.sleep(for: .seconds(2))
        let fed = app.mockFlooded()
        let start = CACurrentMediaTime()
        recorder.window = start..<(start + 10)
        try? await Task.sleep(for: .seconds(10))
        let elapsed = min(CACurrentMediaTime(), recorder.window.upperBound) - start
        let rate = Double(app.mockFlooded() - fed) / (CACurrentMediaTime() - start) / 1_048_576
        link.invalidate()
        view.onDrawn = nil
        let (refresh, dropped) = Self.cadence(recorder)
        let frames = recorder.frames
        let slow = Self.slow(recorder.phases).map {
            " slow_acquire=\(Self.ms([$0.acquire], 1)) slow_layout=\(Self.ms([$0.layout], 1)) slow_raster=\(Self.ms([$0.raster], 1))"
                + " slow_commit=\(Self.ms([$0.commit], 1))"
        }
        return "frames=\(frames.count) elapsed=\(String(format: "%.2f", elapsed)) p50=\(Self.ms(frames, 0.5)) p95=\(Self.ms(frames, 0.95)) p99=\(Self.ms(frames, 0.99))"
            + " max=\(Self.ms(frames, 1)) dropped=\(dropped) refresh=\(String(format: "%.2f", refresh * 1000))"
            + " cols=\(view.grid.cols) rows=\(view.grid.rows) fed=\(String(format: "%.1f", rate))" + (slow ?? "")
    }

    nonisolated static func slow(_ frames: [FramePhases]) -> (acquire: Double, layout: Double, raster: Double, commit: Double)? {
        guard !frames.isEmpty else { return nil }
        let threshold = percentile(frames.map { $0.committed - $0.start }, 0.95)
        let tail = frames.filter { $0.committed - $0.start >= threshold }
        let mean = { (part: (FramePhases) -> Double) in tail.map(part).reduce(0, +) / Double(tail.count) }
        return (
            mean { $0.acquired - $0.start }, mean { $0.laidOut - $0.acquired }, mean { $0.rasterized - $0.laidOut },
            mean { $0.committed - $0.rasterized }
        )
    }

    private func keystrokes(_ view: TerminalView, count: Int) async -> [TimeInterval] {
        let letters = Array("abcdefghijklmnopqrstuvwxyz").map(String.init)
        var samples: [TimeInterval] = []
        for index in 0..<count {
            let start = CACurrentMediaTime()
            if view.cursorCell.col + 1 >= Int(view.grid.cols) {
                let row = view.cursorCell.row
                _ = await Self.commit(view, sending: "\r") { view.cursorCell.col == 0 }
                _ = await Self.commit(view, sending: "\n") {
                    view.cursorCell.col == 0 && view.cursorCell.row == min(row + 1, Int(view.grid.rows) - 1)
                        && Self.blank(view, row: view.cursorCell.row)
                }
            }
            let cell = view.cursorCell
            let letter = letters[index % letters.count]
            if Self.character(of: view, at: cell) == letter { Self.fail("PERF keystroke: the cell already shows \(letter)") }
            samples.append(await Self.commit(view, sending: letter) { Self.character(of: view, at: cell) == letter })
            try? await Task.sleep(for: .seconds(max(0, start + 0.05 - CACurrentMediaTime())))
        }
        return samples
    }

    private static func commit(_ view: TerminalView, sending text: String, until shown: @escaping @MainActor () -> Bool) async -> TimeInterval {
        let timeout = Task { @MainActor in
            try await Task.sleep(for: .seconds(2))
            fail("PERF keystroke: no frame showed \(text.debugDescription) within 2 s")
        }
        defer { timeout.cancel() }
        return await withCheckedContinuation { continuation in
            let sent = CACurrentMediaTime()
            let generation = view.drawnGeneration
            view.onDrawn = { [unowned view] _ in
                let now = CACurrentMediaTime()
                guard view.drawnGeneration > generation, shown() else { return }
                view.onDrawn = nil
                continuation.resume(returning: now - sent)
            }
            view.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0))
        }
    }

    private static func character(of view: TerminalView, at cell: (col: Int, row: Int)) -> String? {
        let rows = (view.accessibilityValue() as? String ?? "").split(separator: "\n", omittingEmptySubsequences: false)
        guard cell.row < rows.count else { return nil }
        let row = Array(rows[cell.row])
        return cell.col < row.count ? String(row[cell.col]) : nil
    }

    private static func blank(_ view: TerminalView, row: Int) -> Bool {
        let rows = (view.accessibilityValue() as? String ?? "").split(separator: "\n", omittingEmptySubsequences: false)
        return row < rows.count && rows[row].allSatisfy { $0 == " " }
    }

    static func slot(_ what: String, at deadline: TimeInterval, period: TimeInterval) async -> String? {
        try? await Task.sleep(for: .seconds(max(0, deadline - CACurrentMediaTime())))
        return missed(what, at: deadline, period: period)
    }

    nonisolated private static func missed(_ what: String, at deadline: TimeInterval, period: TimeInterval) -> String? {
        let late = CACurrentMediaTime() - deadline - period
        return late >= 0 ? "PERF \(what) missed its window by \(ms([late], 1)) ms" : nil
    }

    static func until<T>(_ what: @autoclosure () -> String, seconds: Double = 5, _ value: () -> T?) async -> T {
        let deadline = CACurrentMediaTime() + seconds
        while true {
            if let value = value() { return value }
            if CACurrentMediaTime() > deadline { fail("timed out waiting for \(what())") }
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    private static func cadence(_ recorder: Recorder) -> (refresh: TimeInterval, dropped: Int) {
        let refresh = percentile(recorder.periods, 0.5)
        return (refresh, zip(recorder.stamps, recorder.stamps.dropFirst()).filter { $1 - $0 > 1.5 * refresh }.count)
    }

    nonisolated private static func percentile(_ values: [Double], _ p: Double) -> Double {
        guard !values.isEmpty else { return 0 }
        let sorted = values.sorted()
        return sorted[min(sorted.count - 1, max(0, Int((p * Double(sorted.count)).rounded(.up)) - 1))]
    }

    nonisolated private static func ms(_ seconds: [Double], _ p: Double) -> String {
        String(format: "%.2f", percentile(seconds, p) * 1000)
    }

    private func showSpinner() -> NSView {
        let container = controller.window!.contentView!
        let side = CGFloat(model.settings.theme.metrics.icon)
        let view = NSHostingView(rootView: Spinner().environment(model.settings).environment(controller.state))
        view.sizingOptions = []
        view.frame = NSRect(x: container.bounds.midX - side / 2, y: container.bounds.midY - side / 2, width: side, height: side)
        view.autoresizingMask = [.minXMargin, .maxXMargin, .minYMargin, .maxYMargin]
        container.addSubview(view)
        return view
    }

    private static func footprint() -> Double {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let result = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        guard result == KERN_SUCCESS else { fail("task_info failed: \(result)") }
        return Double(info.phys_footprint)
    }

    static func emit(_ line: String) {
        FileHandle.standardOutput.write(Data("\(line)\n".utf8))
    }

    private static func texts(in view: NSView?) -> [String] {
        guard let view else { return [] }
        let own = (view as? NSTextField).map { [$0.stringValue] } ?? (view as? NSButton).map { [$0.title] } ?? []
        return own.filter { !$0.isEmpty } + view.subviews.flatMap { texts(in: $0) }
    }

    nonisolated static func fail(_ message: String) -> Never {
        FileHandle.standardError.write(Data("\(message)\n".utf8))
        exit(1)
    }
}

#endif
