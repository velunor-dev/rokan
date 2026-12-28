// Flat AppKit sidebar. Represent a group's members as one run and load host blocks on demand. Reused cells must
// reset visibility and actions even for missing hosts. WindowState syncs expansion directly. Register store
// observation outside SwiftUI updates to avoid subscribing the host view, and sync on registration to cover the gap.
// Warm cells and visible groups in idle passes. Constraint updates on frame-based rows force a window layout.
//
// The selection layer lives in table coordinates behind the row views. Only scope-to-scope changes slide.
// Terminal hosts are paged, so learn their selected row while configuring cells without loading other pages.
// A retargeted vertical spring needs the old velocity normalized to the new signed distance.
//
// The table manages focus independently of selection. Preserve host identity across row moves and match the line,
// host and control at both ends of a click because data can change under the pointer. Keep keyboard stops and
// VoiceOver focus aligned, including when the embedded name field hands Tab back.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct SidebarTable: NSViewRepresentable {
    let sidebar: SidebarModel
    let forwards: ForwardsStore
    let monitor: MonitorStore
    let naming: GroupNaming
    let page: AppPage
    let theme: Theme
    let reduceMotion: Bool
    @Environment(KeysStore.self) private var keys
    @Environment(\.pasteboard) private var pasteboard
    @Environment(\.urlOpener) private var opener

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeNSView(context: Context) -> NSScrollView {
        context.coordinator.make()
    }

    func updateNSView(_ view: NSScrollView, context: Context) {
        context.coordinator.update(self)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: NSScrollView, context: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions()
    }

    static func dismantleNSView(_ view: NSScrollView, coordinator: Coordinator) {
        coordinator.dismantle()
    }

    struct Stop: Equatable {
        let key: SidebarLine.Key
        var offset = 0
        var part: SidebarPart
        var host: String?
    }

    @MainActor final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate {
        private(set) var parent: SidebarTable
        let table = SidebarTableView()
        private let scroll = OverlayScrollView()
        private(set) var lines: [SidebarLine] = [] {
            didSet {
                starts = [0]
                selectedRow = nil
                for line in lines {
                    let row = starts[starts.count - 1]
                    switch line {
                    case .scope(_, _, true), .group(_, _, _, true): selectedRow = row
                    default: break
                    }
                    starts.append(row + line.rows)
                }
            }
        }
        private var starts = [0]
        private var selectedRow: Int?
        private var shown: (page: AppPage, theme: Theme, reduceMotion: Bool)?
        private var usage: [String: HostUsage] = [:]
        private var clock: SpinnerClock?
        var spinning: Bool { clock != nil }
        private var hovered: (row: Int, part: SidebarPart?)?
        private var menuGroup: GroupNode?
        private var warmed: (theme: Theme, scale: CGFloat)?
        private var spareCells: [ItemCell] = []
        private var spareRows: [SidebarRowView] = []
        private var turning = false
        private(set) var focus: Stop?

        init(_ parent: SidebarTable) {
            self.parent = parent
        }

        private var sidebar: SidebarModel {
            parent.sidebar
        }

        private var theme: Theme {
            parent.theme
        }

        func make() -> NSScrollView {
            scroll.hasVerticalScroller = true
            scroll.autohidesScrollers = true
            scroll.drawsBackground = false
            let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("sidebar"))
            column.resizingMask = .autoresizingMask
            table.addTableColumn(column)
            table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
            table.headerView = nil
            table.style = .plain
            table.backgroundColor = .clear
            table.selectionHighlightStyle = .none
            table.wantsLayer = true
            table.selectionLayer.isHidden = true
            table.selectionLayer.cornerCurve = .continuous
            table.gridStyleMask = []
            table.intercellSpacing = .zero
            table.floatsGroupRows = false
            table.allowsEmptySelection = true
            table.allowsTypeSelect = false
            table.focusRingType = .default
            table.dataSource = self
            table.delegate = self
            table.coordinator = self
            table.setAccessibilityIdentifier("sidebar-table")
            scroll.documentView = table
            scroll.contentView.postsBoundsChangedNotifications = true
            NotificationCenter.default.addObserver(
                self, selector: #selector(scrolled), name: NSView.boundsDidChangeNotification, object: scroll.contentView
            )
            NotificationCenter.default.addObserver(self, selector: #selector(warm), name: Self.idle, object: self)
            sidebar.window.sidebarTable = self
            RunLoop.main.perform { [weak self] in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.observe({ coordinator in
                        let parent = coordinator.parent
                        _ = parent.sidebar.hosts.snapshot
                        _ = parent.sidebar.sessions.focusedSession
                        _ = parent.forwards.snapshot.runningRows
                        _ = parent.naming.kind
                        _ = parent.naming.error
                        _ = parent.sidebar.window.visible
                        _ = parent.sidebar.window.motion
                    }, then: { $0.sync() })
                    self.observe({ _ = $0.parent.monitor.usage }, then: { $0.followUsage() })
                    self.usage = self.parent.monitor.usage
                    self.sync()
                }
            }
            return scroll
        }

        func dismantle() {
            clock?.unsubscribe()
            clock = nil
            if sidebar.window.sidebarTable === self { sidebar.window.sidebarTable = nil }
            NotificationCenter.default.removeObserver(self)
        }

        private func observe(
            _ read: @escaping @MainActor @Sendable (Coordinator) -> Void, then act: @escaping @MainActor @Sendable (Coordinator) -> Void
        ) {
            withObservationTracking {
                read(self)
            } onChange: { [weak self] in
                RunLoop.main.perform {
                    MainActor.assumeIsolated {
                        guard let self, self.table.coordinator === self else { return }
                        self.observe(read, then: act)
                        act(self)
                    }
                }
            }
        }

        func update(_ parent: SidebarTable) {
            self.parent = parent
            sidebar.window.sidebarTable = self
            guard shown?.page != parent.page || shown?.theme != parent.theme || shown?.reduceMotion != parent.reduceMotion else { return }
            let restyle = shown?.theme != parent.theme
            shown = (parent.page, parent.theme, parent.reduceMotion)
            if restyle {
                scroll.styleOverlayScrollers(parent.theme, fade: .background)
                lines = sidebar.lines(page: parent.page, forwards: parent.forwards.snapshot.runningRows, naming: parent.naming)
                table.selectionLayer.style(theme.nsColor(.selectionNav), radius: CGFloat(theme.metrics.radiusPanel), theme: theme,
                                           displayScale: table.window?.backingScaleFactor ?? 2)
                table.reloadData()
                placeSelection()
                followTime()
                whenIdle()
            } else {
                sync()
            }
        }

        private var motion: Motion {
            Motion(tokens: theme.motion, policy: sidebar.window.motion, reduceMotion: parent.reduceMotion)
        }

        func placeSelection(slide: Bool = false) {
            let layer = table.selectionLayer
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            defer { CATransaction.commit() }
            if layer.superlayer !== table.layer { table.layer?.insertSublayer(layer, at: 0) }
            guard let row = selectedRow, row < table.numberOfRows else {
                layer.isHidden = true
                layer.removeAllAnimations()
                return
            }
            let frame = table.frameOfCell(atColumn: 0, row: row)
            guard layer.isHidden || layer.frame != frame else { return }
            guard slide, !layer.isHidden, table.visibleRect.intersects(layer.frame), table.visibleRect.intersects(frame),
                  let move = motion.slide(keyPath: "position"), let resize = motion.slide(keyPath: "bounds") else {
                layer.removeAllAnimations()
                layer.isHidden = false
                layer.frame = frame
                return
            }
            let current = layer.presentation() ?? layer
            let position = current.position
            let bounds = current.bounds
            layer.frame = frame
            let now = layer.convertTime(CACurrentMediaTime(), from: nil)
            let distance = layer.position.y - position.y
            if distance != 0, let previous = layer.animation(forKey: "position") as? CASpringAnimation,
               let from = previous.fromValue as? CGPoint, let to = previous.toValue as? CGPoint {
                let spring = Spring(mass: previous.mass, stiffness: previous.stiffness, damping: previous.damping)
                let travel = to.y - from.y
                move.initialVelocity = spring.velocity(target: travel, initialVelocity: previous.initialVelocity * travel,
                                                       time: now - previous.beginTime) / distance
                move.duration = move.settlingDuration
            }
            move.beginTime = now
            move.fromValue = position
            move.toValue = layer.position
            resize.beginTime = now
            resize.fromValue = bounds
            resize.toValue = layer.bounds
            layer.add(move, forKey: "position")
            layer.add(resize, forKey: "bounds")
        }

        func sync(toggled: Bool = false) {
            guard shown != nil else { return }
            let previous = selectedRow
            let old = lines
            let oldStarts = starts
            let new = sidebar.lines(page: parent.page, forwards: parent.forwards.snapshot.runningRows, naming: parent.naming)
            let same = { (a: SidebarLine, b: SidebarLine) in a.key == b.key && a.rows == b.rows }
            let limit = min(old.count, new.count)
            var prefix = 0
            while prefix < limit, same(old[prefix], new[prefix]) { prefix += 1 }
            var suffix = 0
            while suffix < limit - prefix, same(old[old.count - 1 - suffix], new[new.count - 1 - suffix]) { suffix += 1 }
            lines = new
            let removed = oldStarts[prefix]..<oldStarts[old.count - suffix]
            let inserted = starts[prefix]..<starts[new.count - suffix]
            let motion = self.motion
            let animated = toggled && motion.enabled && prefix > 0 && (removed.isEmpty || inserted.isEmpty)
                && old[prefix - 1].expanded != new[prefix - 1].expanded
            let slide = animated && max(removed.count, inserted.count) <= Motion.heightLimit
            if !removed.isEmpty || !inserted.isEmpty {
                table.changeRows(removing: IndexSet(integersIn: removed), inserting: IndexSet(integersIn: inserted), motion: motion, slide: slide) { view in
                    guard let cell = view.view(atColumn: 0) as? SidebarCell else { return }
                    cell.onPress = nil
                    cell.onMenu = nil
                    cell.onAdjust = nil
                }
            }
            let resized = IndexSet((0..<prefix).filter { old[$0] != new[$0] && sized(new[$0]) }.map { starts[$0] })
                .union(IndexSet((0..<suffix).map { new.count - 1 - $0 }.filter { old[$0 - new.count + old.count] != new[$0] && sized(new[$0]) }.map { starts[$0] }))
            if !resized.isEmpty { table.noteHeightOfRows(withIndexesChanged: resized) }
            turning = toggled && motion.enabled
            showAvailableRows()
            turning = false
            if animated && !inserted.isEmpty {
                table.revealRows(IndexSet(integersIn: inserted), motion: motion, fadeOnly: !slide)
            }
            let scopes = SidebarModel.scopes.indices
            if let previous, let selectedRow, previous != selectedRow, scopes.contains(previous), scopes.contains(selectedRow),
               parent.page == .overview, removed.isEmpty, inserted.isEmpty {
                placeSelection(slide: true)
            } else {
                if !motion.enabled || !removed.isEmpty || !inserted.isEmpty || !resized.isEmpty {
                    table.selectionLayer.removeAllAnimations()
                }
                placeSelection()
            }
            let focused = focus
            focus = focus.flatMap(resolve)
            whenIdle()
            table.noteFocusRingMaskChanged()
            if focus != focused { announceFocus() }
            followTime()
            hover(at: table.window?.mouseLocationOutsideOfEventStream)
        }

        private func sized(_ line: SidebarLine) -> Bool {
            switch line {
            case .tags, .groupError: true
            default: false
            }
        }

        private func showAvailableRows() {
            table.enumerateAvailableRowViews { rowView, row in
                if let cell = rowView.view(atColumn: 0) as? NSView { show(cell, row: row) }
            }
        }

        func numberOfRows(in tableView: NSTableView) -> Int {
            starts[starts.count - 1]
        }

        func slot(_ row: Int) -> (index: Int, offset: Int) {
            var (low, high) = (0, lines.count - 1)
            while low < high {
                let middle = (low + high + 1) / 2
                if starts[middle] <= row { low = middle } else { high = middle - 1 }
            }
            return (low, row - starts[low])
        }

        func line(_ row: Int) -> SidebarLine {
            lines[slot(row).index]
        }

        func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
            let metrics = theme.metrics
            switch line(row) {
            case .scope, .group, .session, .forward, .hosts: return CGFloat(metrics.h32)
            case .heading: return CGFloat(metrics.h28)
            case .title: return TitleCell.height(theme)
            case .nameField: return CGFloat(metrics.h40)
            case .groupError(let text): return HostedCell.height(error: text, width: table.bounds.width, settings: sidebar.settings)
            case .tags(let tags, _):
                let widths = ChipsCell.widths(tags, theme: theme, scale: table.window?.backingScaleFactor ?? 2)
                return max(ChipsCell.layout(widths, width: table.bounds.width, theme: theme).height, 1)
            }
        }

        func tableView(_ tableView: NSTableView, isGroupRow row: Int) -> Bool {
            if case .heading = line(row) { return true }
            return false
        }

        func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
            false
        }

        func tableViewColumnDidResize(_ notification: Notification) {
            let rows = IndexSet(lines.indices.filter { sized(lines[$0]) }.map { starts[$0] })
            if !rows.isEmpty { table.noteHeightOfRows(withIndexesChanged: rows) }
        }

        func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
            let cell: NSView = switch line(row) {
            case .scope, .group, .hosts, .session: reuse(ItemCell.reuse) { spareCells.popLast() ?? ItemCell() }
            case .title: reuse(TitleCell.reuse) { TitleCell() }
            case .heading: reuse(HeadingCell.reuse) { HeadingCell() }
            case .forward: reuse(ForwardCell.reuse) { ForwardCell() }
            case .tags: reuse(ChipsCell.reuse) { ChipsCell() }
            case .nameField: reuse(HostedCell.name) { HostedCell(identifier: HostedCell.name) }
            case .groupError: reuse(HostedCell.error) { HostedCell(identifier: HostedCell.error) }
            }
            cell.layer?.removeAnimation(forKey: "collapse")
            show(cell, row: row)
            return cell
        }

        func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
            reuse(SidebarRowView.reuse) { spareRows.popLast() ?? SidebarRowView() }
        }

        func tableView(_ tableView: NSTableView, didRemove rowView: NSTableRowView, forRow row: Int) {
            if let cell = rowView.view(atColumn: 0) as? NSView {
                cell.layer?.removeAnimation(forKey: "expand")
            }
            if hovered?.row == row { hovered = nil }
        }

        private func reuse<View: NSView>(_ identifier: NSUserInterfaceItemIdentifier, make: () -> View) -> View {
            table.makeView(withIdentifier: identifier, owner: nil) as? View ?? make()
        }

        private func show(_ view: NSView, row: Int) {
            let (index, offset) = slot(row)
            let line = lines[index]
            let theme = theme
            let sidebar = sidebar
            if let cell = view as? SidebarCell {
                cell.isHidden = false
                cell.onPress = nil
                cell.onAdjust = nil
                switch line {
                case .group, .hosts, .session, .forward:
                    cell.onMenu = { [weak self, weak cell] in
                        guard let self, let cell, let menu = menu(row: table.row(for: cell)) else { return }
                        cell.showActions(menu)
                    }
                default: cell.onMenu = nil
                }
            }
            switch (line, view) {
            case (.scope(let index, let count, let selected), let cell as ItemCell):
                let entry = SidebarModel.scopes[index]
                cell.show(
                    .init(title: L(entry.labelID), identifier: "sidebar-scope-\(entry.name)", leading: .symbol(entry.icon), selected: selected, count: count),
                    theme: theme
                )
                cell.onPress = { _ in sidebar.select(entry.scope) }
            case (.group(let group, let depth, let expanded, let selected), let cell as ItemCell):
                cell.show(
                    .init(
                        title: group.name, identifier: "sidebar-group-\(group.id)", leading: .symbol(.folder), selected: selected,
                        count: SidebarModel.count(group.count), depth: depth, expanded: expanded
                    ),
                    theme: theme, animated: turning
                )
                cell.onPress = { part in
                    if part == .chevron { sidebar.toggle(group: group.id) } else { sidebar.select(.group(id: group.id)) }
                }
                cell.onAdjust = { expand in
                    if expand != sidebar.window.expandedGroups.contains(group.id) { sidebar.toggle(group: group.id) }
                }
            case (.hosts(let group, _, let depth), let cell as ItemCell):
                showHost(cell, group: group, index: offset, depth: depth)
                if cell.content?.selected == true { selectedRow = row }
            case (.session(let session), let cell as ItemCell):
                cell.show(
                    .init(
                        title: session.title.isEmpty ? session.name : session.title, identifier: SidebarModel.identifier(session: session), leading: .dot(.session(session.dot)),
                        status: SidebarTint(text: session.name, color: .textTertiary), bell: session.notice != nil,
                        detail: [session.name, session.statusText].compactMap { $0 }.joined(separator: " · "),
                        step: session.dot == .busy && animates ? sidebar.window.spinnerClock.step : 0
                    ),
                    theme: theme
                )
                cell.onPress = { _ in sidebar.focus(session: session.id) }
            case (.title(let id, let add), let cell as TitleCell):
                cell.show(.init(title: L(id), add: add, addLabel: add.map { $0 == "sidebar-group-new" ? L("ui-group-new") : L("ui-forward-new") }), theme: theme)
                let (naming, forwards) = (parent.naming, parent.forwards)
                cell.onPress = { _ in
                    if add == "sidebar-group-new" { naming.start(.new, draft: "") } else { forwards.beginNew(origin: .page, connection: nil) }
                }
            case (.heading(let group, let name, let depth, let expanded), let cell as HeadingCell):
                cell.show(.init(name: name, identifier: line.rowID, depth: depth, expanded: expanded), theme: theme, animated: turning)
                cell.onPress = { _ in sidebar.toggleHeading(group) }
                cell.onAdjust = { expand in
                    if expand == sidebar.window.collapsedGroups.contains(group) { sidebar.toggleHeading(group) }
                }
            case (.forward(let row), let cell as ForwardCell):
                let dot = ForwardDetailModel.dot(row.state)
                cell.show(
                    .init(
                        link: row.link, help: row.tip,
                        identifier: "sidebar-forward-\(row.id)", dot: dot, step: dot == .spinner && animates ? sidebar.window.spinnerClock.step : 0
                    ),
                    theme: theme
                )
            case (.tags(let tags, let selected), let cell as ChipsCell):
                cell.show(tags, selected: selected, theme: theme)
                cell.onPress = { part in
                    if case .chip(let tag) = part { sidebar.select(.tag(tag: tag)) }
                }
            case (.nameField(let depth), let cell as HostedCell):
                let naming = parent.naming
                cell.show(
                    AnyView(SidebarNameField(sidebar: sidebar, naming: naming, depth: depth) { [weak self] forward in self?.leaveField(forward) }),
                    settings: sidebar.settings
                )
            case (.groupError(let text), let cell as HostedCell):
                cell.show(AnyView(SidebarNameField.error(text, theme: theme)), settings: sidebar.settings)
            default: break
            }
        }

        private func showHost(_ cell: ItemCell, group: String?, index: Int, depth: Int) {
            let sidebar = sidebar
            guard let host = sidebar.hosts.groupHost(group, at: index) else {
                cell.show(.init(title: "", identifier: "", leading: .dot(.hollow(.textTertiary)), depth: depth), theme: theme)
                cell.isHidden = true
                return
            }
            let dot = DotStyle.host(host.status)
            let step = dot == .spinner && animates ? sidebar.window.spinnerClock.step : 0
            guard parent.page == .terminal else {
                cell.show(.init(title: host.name, identifier: SidebarModel.identifier(host: host), leading: .dot(dot),
                                detail: host.statusText, depth: depth, step: step), theme: theme)
                cell.onPress = { _ in Task { await sidebar.open(host: host.id) } }
                return
            }
            let usage = usage[host.id]
            let selected = sidebar.isFocused(host: host.id)
            let connected = if case .connected = host.status { true } else { false }
            cell.show(
                .init(
                    title: host.name, identifier: SidebarModel.identifier(host: host), leading: .dot(dot), selected: selected,
                    usage: SidebarModel.usage(usage, selected: selected).map { SidebarTint(text: $0.text, color: $0.color) }, dim: !connected,
                    detail: SidebarModel.spoken(host, usage: usage), depth: depth, step: step
                ),
                theme: theme
            )
            cell.onPress = { _ in Task { await sidebar.select(host: host.id) } }
        }

        private func followUsage() {
            usage = parent.monitor.usage
            guard parent.page == .terminal else { return }
            show(where: { if case .hosts = $0 { true } else { false } })
        }

        private func show(where matches: (SidebarLine) -> Bool) {
            table.enumerateAvailableRowViews { rowView, row in
                guard matches(line(row)), let cell = rowView.view(atColumn: 0) as? NSView else { return }
                show(cell, row: row)
            }
        }

        private var animates: Bool {
            Spinner.animates(windowVisible: sidebar.window.visible, reduceMotion: parent.reduceMotion)
        }

        func followTime() {
            let shown = table.rows(in: table.visibleRect)
            let pending = sidebar.sessions.snapshot.sessions.contains { $0.dot == .busy } || (shown.lowerBound..<shown.upperBound).contains { row in
                let (index, offset) = slot(row)
                guard case .hosts(let group, _, _) = lines[index], let host = sidebar.hosts.groupHost(group, at: offset) else { return false }
                return DotStyle.host(host.status) == .spinner
            }
            let spin = animates && table.window != nil && lines.contains { line in
                switch line {
                case .hosts: pending
                case .session(let session): session.dot == .busy
                case .forward(let row): ForwardDetailModel.dot(row.state) == .spinner
                default: false
                }
            }
            let next = spin ? sidebar.window.spinnerClock : nil
            guard next !== clock else { return }
            clock?.unsubscribe()
            clock = next
            clock?.subscribe()
            if let clock { followStep(clock) }
        }

        private func followStep(_ clock: SpinnerClock) {
            withObservationTracking { _ = clock.step } onChange: { [weak self] in
                RunLoop.main.perform {
                    MainActor.assumeIsolated {
                        guard let self, self.clock === clock else { return }
                        self.showTicking()
                        self.followStep(clock)
                    }
                }
            }
        }

        private func showTicking() {
            show(where: { line in
                switch line {
                case .session, .forward, .hosts: true
                default: false
                }
            })
        }

        func row(_ stop: Stop) -> Int? {
            guard let index = lines.firstIndex(where: { $0.key == stop.key }), stop.offset < lines[index].rows else { return nil }
            return starts[index] + stop.offset
        }

        private func stamped(_ stop: Stop) -> Stop {
            guard case .hosts(let group) = stop.key else { return stop }
            var stop = stop
            stop.host = sidebar.hosts.groupHost(group, at: stop.offset)?.id
            return stop
        }

        private func resolve(_ focus: Stop) -> Stop? {
            guard case .hosts(let group) = focus.key, let host = focus.host else { return row(focus) == nil ? nil : focus }
            let hosts = sidebar.hosts
            let count = lines.first { $0.key == focus.key }?.rows ?? 0
            if focus.offset < count, hosts.groupHost(group, at: focus.offset)?.id == host { return focus }
            if let offset = (0..<count).first(where: { hosts.groupHost(group, at: $0)?.id == host }) {
                return Stop(key: focus.key, offset: offset, part: focus.part, host: host)
            }
            let owners: [SidebarLine.Key] = [.heading(group)] + (group.map { [.group($0)] } ?? [])
            return lines.first { owners.contains($0.key) }.map { Stop(key: $0.key, part: .main) }
        }

        func cell(_ row: Int) -> SidebarCell? {
            guard row >= 0, row < numberOfRows(in: table) else { return nil }
            return table.view(atColumn: 0, row: row, makeIfNecessary: false) as? SidebarCell
        }

        func target(at point: NSPoint) -> (row: Int, stop: Stop)? {
            let row = table.row(at: point)
            guard let cell = cell(row), let part = cell.part(at: cell.convert(point, from: table)) else { return nil }
            let (index, offset) = slot(row)
            return (row, stamped(Stop(key: lines[index].key, offset: offset, part: part)))
        }

        func press(_ row: Int, _ stop: Stop) {
            if focus != nil {
                focus = stop
                if stop.part == .chevron { focus?.part = .main }
                announceFocus()
            }
            cell(row)?.onPress?(stop.part)
        }

        @objc private func scrolled() {
            table.selectionLayer.removeAllAnimations()
            hover(at: table.window?.mouseLocationOutsideOfEventStream)
            table.noteFocusRingMaskChanged()
            whenIdle()
        }

        private static let idle = Notification.Name("SidebarTableIdle")

        private func whenIdle() {
            NotificationQueue.default.enqueue(Notification(name: Self.idle, object: self), postingStyle: .whenIdle, coalesceMask: [.onName, .onSender], forModes: nil)
        }

        @objc private func warm() {
            guard let window = table.window else { return }
            followTime()
            if warmed?.theme != theme || warmed?.scale != window.backingScaleFactor {
                warmed = (theme, window.backingScaleFactor)
                SidebarDraw.warm(theme: theme, scale: window.backingScaleFactor)
                return whenIdle()
            }
            let spare = Int(table.visibleRect.height / CGFloat(theme.metrics.h32)) + 1
            let (cells, rows) = (max(spare - spareCells.count, 0), max(spare - spareRows.count, 0))
            if cells + rows > 0 {
                spareCells += (0..<cells).map { _ in ItemCell() }
                spareRows += (0..<rows).map { _ in SidebarRowView() }
                for view in spareCells as [NSView] + spareRows { view.updateConstraintsForSubtreeIfNeeded() }
                return whenIdle()
            }
            let hosts = sidebar.hosts
            let shown = table.rows(in: table.visibleRect)
            for row in shown.lowerBound..<shown.upperBound {
                let group: String?? = switch line(row) {
                case .group(let group, _, false, _) where group.members > 0: .some(group.id)
                case .heading(let group, _, _, false): .some(group)
                default: nil
                }
                guard let group else { continue }
                let calls = hosts.groupHostsCalls
                _ = hosts.groupHost(group, at: 0)
                if hosts.groupHostsCalls != calls { return whenIdle() }
            }
        }

        func hover(at location: NSPoint?) {
            var next: (row: Int, part: SidebarPart?)?
            if let location, let window = table.window, window.isKeyWindow || NSApp.isActive {
                let point = table.convert(location, from: nil)
                let row = table.row(at: point)
                if table.visibleRect.contains(point), let cell = cell(row) {
                    next = (row, cell.hoverPart(at: cell.convert(point, from: table)))
                }
            }
            guard next?.row != hovered?.row || next?.part != hovered?.part else { return }
            let animated = motion.enabled
            if let hovered, hovered.row != next?.row { cell(hovered.row)?.hover(nil, animated: animated) }
            hovered = next
            guard let next, let cell = cell(next.row) else { return }
            cell.hover(next.part, animated: animated)
        }

        func menu(row: Int) -> NSMenu? {
            guard row >= 0, row < numberOfRows(in: table) else { return nil }
            let (index, offset) = slot(row)
            let sidebar = sidebar
            switch lines[index] {
            case .group(let group, _, _, _): return menu(group)
            case .hosts(let group, _, _):
                guard let member = sidebar.hosts.groupHost(group, at: offset),
                      let host = sidebar.hosts.hosts.row(id: member.id) else { return nil }
                let actions = HostActions(
                    model: sidebar.model, pins: sidebar.model.pins, hosts: sidebar.hosts, editor: sidebar.editor,
                    keys: parent.keys, settings: sidebar.settings, window: sidebar.window, status: sidebar.window.sidebarStatus,
                    confirmer: sidebar.confirmer, pasteboard: parent.pasteboard
                )
                let selected = parent.page == .overview ? sidebar.window.hostTable.selection : []
                let menu = NSMenu(title: L("ui-panel-hosts"))
                actions.fill(menu, rows: selected.contains { $0.id == host.id } ? selected : [host])
                return menu
            case .forward(let row):
                let actions = ForwardActions(
                    store: parent.forwards, window: sidebar.window, status: sidebar.window.sidebarStatus, confirmer: sidebar.confirmer,
                    pasteboard: parent.pasteboard, opener: parent.opener, listing: .all
                )
                let menu = NSMenu(title: L("ui-nav-forwards"))
                actions.fill(menu, id: row.id) { actions.perform($0, $1) }
                return menu
            case .session(let session):
                let menu = NSMenu(title: L("ui-sidebar-sessions"))
                menu.autoenablesItems = false
                menu.addItem(ActionItem(L("ui-session-switch"), icon: .terminalWindow, identifier: "session-action-switch") {
                    sidebar.focus(session: session.id)
                })
                menu.addItem(ActionItem(L("ui-close"), icon: .x, identifier: "session-action-close") {
                    let sessions = sidebar.sessions
                    if let tab = sessions.snapshot.tabs.first(where: { $0.layout == .leaf(session: session.id) }) {
                        sessions.closeTab(tab: tab.id)
                    } else {
                        sessions.closeSession(session: session.id)
                    }
                })
                return menu
            default: return nil
            }
        }

        private func menu(_ group: GroupNode) -> NSMenu {
            menuGroup = group
            let menu = NSMenu(title: L("ui-sidebar-groups"))
            menu.autoenablesItems = false
            for (title, identifier, icon, action) in [
                (L("ui-group-rename"), "sidebar-group-rename", Icon.pencilSimple, #selector(renameGroup)),
                (L("ui-group-delete"), "sidebar-group-delete", Icon.trash, #selector(deleteGroup)),
            ] {
                let item = ActionItem(title, icon: icon, action: action)
                item.danger = action == #selector(deleteGroup)
                item.target = self
                item.identifier = NSUserInterfaceItemIdentifier(identifier)
                menu.addItem(item)
            }
            return menu
        }

        @objc private func renameGroup() {
            guard let group = menuGroup else { return }
            parent.naming.start(.rename(group.id), draft: group.name)
        }

        @objc private func deleteGroup() {
            guard let group = menuGroup else { return }
            let (sidebar, naming) = (sidebar, parent.naming)
            Task { naming.show(await sidebar.deleteGroup(group)) }
        }

        var stops: [Stop] {
            lines.flatMap { line -> [Stop] in
                switch line {
                case .scope, .group, .heading, .session, .forward, .nameField: [Stop(key: line.key, part: .main)]
                case .hosts(_, let count, _): (0..<count).map { Stop(key: line.key, offset: $0, part: .main) }
                case .title(_, let add): add == nil ? [] : [Stop(key: line.key, part: .add)]
                case .tags(let tags, _): tags.map { Stop(key: line.key, part: .chip($0.name)) }
                case .groupError: []
                }
            }
        }

        func enter(forward: Bool) {
            let stops = stops
            guard let stop = forward ? stops.first : stops.last else {
                table.window?.makeFirstResponder(table)
                leave(forward)
                return
            }
            move(to: stop)
        }

        func step(_ forward: Bool) {
            let stops = stops
            guard let focus, let index = stops.firstIndex(of: Stop(key: focus.key, offset: focus.offset, part: focus.part)) else {
                return enter(forward: forward)
            }
            let next = index + (forward ? 1 : -1)
            guard stops.indices.contains(next) else { return leave(forward) }
            move(to: stops[next])
        }

        private func move(to stop: Stop) {
            focus = stamped(stop)
            guard let row = row(stop) else { return }
            table.scrollRowToVisible(row)
            if case .nameField = line(row) {
                (table.view(atColumn: 0, row: row, makeIfNecessary: true) as? HostedCell)?.focusField()
            } else if table.window?.firstResponder !== table {
                table.window?.makeFirstResponder(table)
            }
            table.noteFocusRingMaskChanged()
            announceFocus()
        }

        var focusRow: Int? {
            focus.flatMap(row)
        }

        var focusElement: Any? {
            guard table.window?.firstResponder === table, let focus, let row = row(focus),
                let cell = table.view(atColumn: 0, row: row, makeIfNecessary: true) as? SidebarCell
            else { return nil }
            return cell.element(focus.part)
        }

        private func announceFocus() {
            guard let element = focusElement else { return }
            NSAccessibility.post(element: element, notification: .focusedUIElementChanged)
        }

        private func leave(_ forward: Bool) {
            focus = nil
            table.noteFocusRingMaskChanged()
            if forward { table.window?.selectKeyView(following: table) } else { table.window?.selectKeyView(preceding: table) }
        }

        private func leaveField(_ forward: Bool) {
            focus = stops.first { if case .nameField = $0.key { true } else { false } }
            table.window?.makeFirstResponder(table)
            step(forward)
        }

        var focusRect: NSRect? {
            guard table.showsFocusRing, let focus, let row = row(focus), let cell = cell(row),
                let rect = cell.focusRect(focus.part)
            else { return nil }
            return table.convert(rect, from: cell)
        }

        func key(_ event: NSEvent) -> Bool {
            if event.specialKey == .tab || event.specialKey == .backTab {
                step(event.specialKey == .tab && !event.modifierFlags.contains(.shift))
                return true
            }
            if event.specialKey == .upArrow || event.specialKey == .downArrow,
               event.modifierFlags.isDisjoint(with: [.command, .control, .option, .shift]),
               case .scope(let index) = focus?.key {
                let next = index + (event.specialKey == .upArrow ? -1 : 1)
                if SidebarModel.scopes.indices.contains(next) {
                    move(to: Stop(key: .scope(next), part: .main))
                    sidebar.select(SidebarModel.scopes[next].scope)
                }
                return true
            }
            guard let focus, let row = row(focus) else { return false }
            let space = event.charactersIgnoringModifiers == " "
            switch line(row) {
            case .group(let group, _, _, _):
                let key: KeyEquivalent? = switch event.specialKey {
                case .leftArrow?: .leftArrow
                case .rightArrow?: .rightArrow
                case .carriageReturn?, .enter?: event.modifierFlags.isDisjoint(with: [.command, .control, .option, .shift]) ? .return : nil
                case .delete?: .delete
                case .deleteForward?: .deleteForward
                default: space ? .space : nil
                }
                guard let key else { return false }
                return sidebar.key(key, group: group, naming: parent.naming)
            default:
                guard space else { return false }
                table.scrollRowToVisible(row)
                (table.view(atColumn: 0, row: row, makeIfNecessary: true) as? SidebarCell)?.onPress?(focus.part)
                return true
            }
        }
    }
}

extension SidebarLine {
    fileprivate var expanded: Bool? {
        switch self {
        case .group(_, _, let open, _), .heading(_, _, _, let open): open
        default: nil
        }
    }

    var rowID: String {
        switch self {
        case .heading(let group, _, _, _): "sidebar-heading-\(group ?? "none")"
        default: ""
        }
    }
}

final class SidebarTableView: MenuTableView, @MainActor NSViewContentSelectionInfo {
    weak var coordinator: SidebarTable.Coordinator?
    let selectionLayer = RaisedLayer()
    private var pressed: SidebarTable.Stop?
    private var tracking: NSTrackingArea?

    override func layout() {
        super.layout()
        coordinator?.placeSelection()
    }

    override var acceptsFirstResponder: Bool {
        guard let type = NSApp?.currentEvent?.type else { return true }
        return ![.leftMouseDown, .rightMouseDown, .otherMouseDown].contains(type)
    }

    override var canBecomeKeyView: Bool {
        NSApp.isFullKeyboardAccessEnabled && super.canBecomeKeyView
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        coordinator?.followTime()
    }

    override func becomeFirstResponder() -> Bool {
        guard super.becomeFirstResponder() else { return false }
        if coordinator?.focus == nil, let direction = window?.keyViewSelectionDirection, direction != .directSelection {
            coordinator?.enter(forward: direction == .selectingNext)
        }
        noteFocusRingMaskChanged()
        return true
    }

    override func resignFirstResponder() -> Bool {
        noteFocusRingMaskChanged()
        return super.resignFirstResponder()
    }

    override var focusRingMaskBounds: NSRect {
        coordinator?.focusRect ?? .zero
    }

    override func drawFocusRingMask() {
        guard let rect = coordinator?.focusRect else { return }
        NSBezierPath(roundedRect: rect, xRadius: 4, yRadius: 4).fill()
    }

    override func keyDown(with event: NSEvent) {
        if coordinator?.key(event) != true { super.keyDown(with: event) }
    }

    override func mouseDown(with event: NSEvent) {
        pressed = coordinator?.target(at: convert(event.locationInWindow, from: nil))?.stop
    }

    override func mouseDragged(with event: NSEvent) {}

    override func mouseUp(with event: NSEvent) {
        guard let pressed else { return }
        self.pressed = nil
        guard let up = coordinator?.target(at: convert(event.locationInWindow, from: nil)), up.stop == pressed else { return }
        coordinator?.press(up.row, up.stop)
    }

    override var contextRow: Int { coordinator?.focusRow ?? -1 }

    override func contextItems(for event: NSEvent) -> NSMenu? {
        coordinator?.menu(row: row(at: convert(event.locationInWindow, from: nil)))
    }

    var selectionAnchorRect: NSRect {
        guard window?.firstResponder === self, let row = coordinator?.focusRow else { return .null }
        return rect(ofRow: row)
    }

    override var accessibilityFocusedUIElement: Any? {
        nonisolated(unsafe) var element: Any?
        MainActor.assumeIsolated { element = coordinator?.focusElement }
        return element ?? super.accessibilityFocusedUIElement
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if tracking == nil {
            let area = NSTrackingArea(rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect], owner: self)
            addTrackingArea(area)
            tracking = area
        }
    }

    override func mouseMoved(with event: NSEvent) {
        coordinator?.hover(at: event.locationInWindow)
    }

    override func mouseEntered(with event: NSEvent) {
        coordinator?.hover(at: event.locationInWindow)
    }

    override func mouseExited(with event: NSEvent) {
        coordinator?.hover(at: nil)
    }
}

final class SidebarRowView: NSTableRowView {
    static let reuse = NSUserInterfaceItemIdentifier("sidebar-row")

    override init(frame: NSRect) {
        super.init(frame: frame)
        identifier = Self.reuse
        wantsLayer = true
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var needsUpdateConstraints: Bool {
        get { false }
        set {}
    }

}

final class HostedCell: NSView {
    static let name = NSUserInterfaceItemIdentifier("sidebar-name")
    static let error = NSUserInterfaceItemIdentifier("sidebar-error")
    private var hosting: NSHostingView<AnyView>?

    init(identifier: NSUserInterfaceItemIdentifier) {
        super.init(frame: .zero)
        self.identifier = identifier
    }

    required init?(coder: NSCoder) {
        nil
    }

    func show(_ view: AnyView, settings: SettingsStore) {
        let root = AnyView(view.focusRings().environment(settings))
        if let hosting {
            hosting.rootView = root
            return
        }
        let hosting = NSHostingView(rootView: root)
        hosting.sizingOptions = []
        hosting.frame = bounds
        hosting.autoresizingMask = [.width, .height]
        addSubview(hosting)
        self.hosting = hosting
    }

    func focusField() {
        var stack: [NSView] = [self]
        while let view = stack.popLast() {
            if let field = view as? NSTextField, field.isEditable || field.isSelectable {
                window?.makeFirstResponder(field)
                return
            }
            stack += view.subviews
        }
    }

    static func height(error: String, width: CGFloat, settings: SettingsStore) -> CGFloat {
        let controller = NSHostingController(rootView: AnyView(SidebarNameField.error(error, theme: settings.theme).environment(settings)))
        return ceil(controller.sizeThatFits(in: CGSize(width: width, height: .greatestFiniteMagnitude)).height)
    }
}

struct SidebarNameField: View {
    let sidebar: SidebarModel
    let naming: GroupNaming
    let depth: Int
    let leave: @MainActor (Bool) -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        CommandField(
            text: naming.draft, placeholder: L("ui-group-new"), identifier: "sidebar-group-name", request: naming.field, focusOnAppear: true,
            locked: naming.locked
        ) {
            naming.edit($0)
        } command: { selector in
            switch selector {
            case #selector(NSResponder.insertNewline(_:)): Task { await naming.submit(sidebar) }
            case #selector(NSResponder.cancelOperation(_:)): naming.cancel()
            case #selector(NSResponder.insertTab(_:)) where NSApp.isFullKeyboardAccessEnabled: leave(true)
            case #selector(NSResponder.insertBacktab(_:)) where NSApp.isFullKeyboardAccessEnabled: leave(false)
            default: return false
            }
            return true
        }
        .padding(.leading, CGFloat(depth) * theme.spacing(3))
        .padding(.vertical, theme.spacing(0))
    }

    static func error(_ text: String, theme: Theme) -> some View {
        ErrorText(text: text, role: .small)
            .padding(.horizontal, theme.spacing(1))
            .accessibilityIdentifier("sidebar-group-error")
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}
